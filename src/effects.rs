//! CapCut's own catalogue of transitions, effects and filters, read from the copy it keeps on this machine.

use crate::{draft::user_data, os};
use anyhow::{Context, Result, anyhow, bail, ensure};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

#[derive(Debug, Clone)]
pub struct Effect {
    pub id: String,
    pub name: String,
    pub pro: bool,
    /// Where CapCut keeps it.
    pub path: String,
    /// CapCut has downloaded it.
    pub ready: bool,
    /// CapCut's own length for it.
    pub duration_us: Option<u64>,
    /// Sliders and their starting values, 0 to 1.
    pub settings: Vec<(String, f64)>,
    /// What CapCut calls its record.
    pub record: &'static str,
}

pub const KINDS: [&str; 13] =
    ["transition", "filter", "effect", "sticker", "text_effect", "font", "clip_in", "clip_out", "clip_combo", "text_in", "text_out", "text_loop", "text_caption"];

/// CapCut's type numbers for a kind, and the animation slot where one number covers several.
fn codes(kind: &str) -> Result<(&'static [u64], &'static str)> {
    Ok(match kind {
        "transition" => (&[19], ""),
        "filter" => (&[12], ""),
        "effect" => (&[7, 8], ""),
        "sticker" => (&[2], ""),
        "text_effect" => (&[1], ""),
        "font" => (&[10], ""),
        "clip_in" => (&[13], "video_in"),
        "clip_out" => (&[13], "video_out"),
        "clip_combo" => (&[13], "video_group"),
        "text_in" => (&[18], "in"),
        "text_out" => (&[18], "out"),
        "text_loop" => (&[18], "loop"),
        "text_caption" => (&[18], "caption"),
        _ => bail!("there is no kind \"{kind}\"; use {}", KINDS.join(", ")),
    })
}

/// What CapCut's own server told it about these kinds, newest first. CapCut keeps one database per app setup and starts another now and then,
/// with the older ones still holding most of the list.
fn catalogue(types: &[u64]) -> Result<Vec<Value>> {
    let base = user_data().join("Cache/ressdk_db");
    let mut all: Vec<(SystemTime, PathBuf)> =
        std::fs::read_dir(&base).into_iter().flatten().flatten().map(|e| e.path().join("rp.db")).filter_map(|p| Some((p.metadata().ok()?.modified().ok()?, p))).collect();
    ensure!(!all.is_empty(), "CapCut's effect list isn't on this {} yet; open CapCut once", os::COMPUTER);
    all.sort_by(|a, b| b.cmp(a));
    // The numbers are our own constants.
    let test: Vec<String> = types.iter().map(|t| format!("instr(response_body, '\"effect_type\":{t},') > 0")).collect();
    let sql = format!("select response_body from http_cache where {}", test.join(" or "));
    let mut pages = vec![];
    for (_, db) in all {
        pages.extend(read(&db, &sql).context("could not read CapCut's effect list")?);
    }
    Ok(pages)
}

fn read(db: &Path, sql: &str) -> rusqlite::Result<Vec<Value>> {
    // CapCut may be writing to it, so wait for a turn. Without its -wal file, SQLite can only read it when told nothing will change.
    let still = !db.with_extension("db-wal").exists();
    let path = os::text(db).replace('%', "%25").replace('?', "%3f").replace('#', "%23").replace(' ', "%20");
    let file = format!("file:{}{path}{}", if path.starts_with('/') { "" } else { "///" }, if still { "?immutable=1" } else { "" });
    let list = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
    list.busy_timeout(Duration::from_secs(5))?;
    let mut question = list.prepare(sql)?;
    let mut rows = question.query([])?;
    let mut out = vec![];
    while let Some(row) = rows.next()? {
        // Some answers CapCut keeps aren't JSON. They hold no effects.
        out.extend(row.get_ref(0)?.as_bytes().ok().and_then(|b| serde_json::from_slice(b).ok()));
    }
    Ok(out)
}

fn inner(v: &Value) -> Value {
    v.as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default()
}

fn walk(v: &Value, types: &[u64], slot: &str, out: &mut BTreeMap<String, Effect>) {
    match v {
        Value::Object(m) => {
            if let Some(a) = m.get("common_attr") {
                let (id, ty) = (a["effect_id"].as_str().unwrap_or("").to_owned(), a["effect_type"].as_u64().unwrap_or(0));
                let mine = |k: &str| m.get(k).is_some_and(|x| x["animation_type"] == slot);
                if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) && types.contains(&ty) && (slot.is_empty() || mine("animation") || mine("text_animation")) {
                    let sdk = inner(&a["sdk_extra"]);
                    let md5 = a["md5"].as_str().filter(|m| m.len() == 32 && m.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or("");
                    let dir = user_data().join(if ty == 2 { "Cache/artistEffect" } else { "Cache/effect" }).join(&id).join(md5);
                    let settings = sdk["setting"]["effect_adjust_params"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| Some((p["effect_key"].as_str()?.to_owned(), p["default"].as_f64().unwrap_or(0.0))))
                        .collect();
                    out.entry(id.clone()).or_insert(Effect {
                        id,
                        name: a["title"].as_str().unwrap_or("").trim().to_owned(),
                        pro: inner(&a["business_info"]["json_str"])["is_vip"] == true,
                        ready: !md5.is_empty() && dir.is_dir(),
                        path: os::text(&dir),
                        duration_us: sdk["setting"]["animation_duration"].as_f64().filter(|d| (0.1..=60.0).contains(d)).map(|d| (d * 1e6) as u64),
                        settings,
                        record: if ty == 8 { "face_effect" } else { "video_effect" },
                    });
                }
            }
            m.values().for_each(|x| walk(x, types, slot, out));
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, types, slot, out)),
        _ => {}
    }
}

pub fn all(kind: &str) -> Result<Vec<Effect>> {
    let (types, slot) = codes(kind)?;
    let mut out = BTreeMap::new();
    for page in catalogue(types)? {
        walk(&page, types, slot, &mut out);
    }
    ensure!(!out.is_empty(), "CapCut hasn't loaded its list for \"{kind}\" on this {} yet. Open that panel in CapCut once, then try again", os::COMPUTER);
    let mut v: Vec<Effect> = out.into_values().collect();
    v.sort_by(|a, b| (!a.ready, a.pro, &a.name).cmp(&(!b.ready, b.pro, &b.name)));
    Ok(v)
}

/// By id, or by name. Names repeat in CapCut, so prefer one that is downloaded, then one that is free.
pub fn find(kind: &str, name: &str) -> Result<Effect> {
    all(kind)?
        .into_iter()
        .find(|e| e.id == name || e.name.eq_ignore_ascii_case(name.trim()))
        .ok_or_else(|| anyhow!("CapCut's list has no {kind} called \"{name}\"; see list_effects"))
}
