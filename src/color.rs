//! Every colour control in CapCut 10.2's Adjust panel. Values are the numbers CapCut shows.
//! Confirmed by moving each control in CapCut and reading what it saved (see FORMAT.md).

use crate::{
    draft::{uid, user_data},
    os::{LUT_ENGINE, text},
};
use anyhow::{Result, anyhow, bail, ensure};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::PathBuf};

/// CapCut's combined colour engine, the resource every colour control names.
const ENGINE: &str = "7501974767453474064";

pub struct Slider {
    pub name: &'static str,
    /// CapCut's internal name.
    pub kind: &'static str,
    version: &'static str,
    pub min: f64,
    /// What CapCut divides the shown number by before saving.
    pub max: f64,
}

const fn s(name: &'static str, kind: &'static str, version: &'static str, min: f64, max: f64) -> Slider {
    Slider { name, kind, version, min, max }
}

/// In the order CapCut applies them.
pub const SLIDERS: [Slider; 15] = [
    s("temperature", "temperature", "v3", -50.0, 50.0),
    s("tint", "tone", "v3", -50.0, 50.0),
    s("saturation", "saturation", "v1", -50.0, 50.0),
    s("exposure", "brightness", "v2", -50.0, 50.0),
    s("contrast", "contrast", "v3", -50.0, 50.0),
    s("sharpen", "sharpen", "v1", 0.0, 100.0),
    s("highlights", "highlight", "v3", -50.0, 50.0),
    s("shadows", "shadow", "v3", -50.0, 50.0),
    s("whites", "white", "", -50.0, 50.0),
    s("blacks", "black", "", -50.0, 50.0),
    s("clarity", "clear", "", 0.0, 100.0),
    s("fade", "fade", "", 0.0, 100.0),
    s("brilliance", "light_sensation", "", -50.0, 50.0),
    s("vignette", "vignetting", "v1", -50.0, 50.0),
    s("particles", "particle", "v2", 0.0, 100.0),
];

pub const BANDS: [(&str, &str); 8] = [
    ("red", "#FFE64444"),
    ("orange", "#FFE69444"),
    ("yellow", "#FFF2F224"),
    ("green", "#FF45E644"),
    ("cyan", "#FF45E6E6"),
    ("blue", "#FF4595E6"),
    ("purple", "#FF9545E6"),
    ("magenta", "#FFE644E6"),
];

pub fn slider(name: &str) -> Result<&'static Slider> {
    SLIDERS.iter().find(|x| x.name == name).ok_or_else(|| {
        anyhow!("there is no colour slider called \"{name}\"; the sliders are: {}", SLIDERS.iter().map(|x| x.name).collect::<Vec<_>>().join(", "))
    })
}

impl Slider {
    pub fn stored(&self, shown: f64) -> Result<f64> {
        ensure!((self.min..=self.max).contains(&shown), "{} must be {} to {}, not {shown}", self.name, self.min, self.max);
        Ok(shown / self.max)
    }
}

/// Colour settings for a clip. Only what you give changes; everything else on the clip stays.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Color {
    /// Remove all existing colour work from the clip first.
    pub reset: bool,
    /// Sliders as shown in CapCut. -50 to 50: temperature, tint, saturation, exposure, contrast, highlights, shadows,
    /// whites, blacks, brilliance, vignette. 0 to 100: sharpen, clarity, particles, fade.
    pub basic: BTreeMap<String, f64>,
    /// Per colour band: red, orange, yellow, green, cyan, blue, purple, magenta.
    pub hsl: BTreeMap<String, Hsl>,
    pub curves: Option<Curves>,
    /// Primary colour wheels. CapCut marks wheels as a Pro feature.
    pub wheels: Option<Wheels>,
    /// Log colour wheels (each wheel affects a narrower brightness range). Also Pro.
    pub log_wheels: Option<Wheels>,
    pub lut: Option<Lut>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Lut {
    /// Full path to a .cube file. Empty removes the clip's LUT.
    pub path: String,
    /// 0 to 100 (default 100).
    pub intensity: Option<f64>,
}

/// Each from -100 to 100.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Hsl {
    pub hue: Option<i32>,
    pub saturation: Option<i32>,
    pub brightness: Option<i32>,
}

/// Points as [input, output], each 0 to 1, left to right, starting at input 0 and ending at input 1.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Curves {
    pub luma: Option<Vec<[f64; 2]>>,
    pub red: Option<Vec<[f64; 2]>>,
    pub green: Option<Vec<[f64; 2]>>,
    pub blue: Option<Vec<[f64; 2]>>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Wheels {
    /// Lift, or Shadow in the Log wheels.
    pub shadows: Option<Wheel>,
    /// Gamma ("Middle grey" in CapCut).
    pub midtones: Option<Wheel>,
    /// Gain (CapCut labels this wheel "Tint").
    pub highlights: Option<Wheel>,
    pub offset: Option<Wheel>,
    /// 0 to 100.
    pub intensity: Option<f64>,
}

/// red, green and blue from -1 to 1, as CapCut shows them under the wheel.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Wheel {
    pub red: f64,
    pub green: f64,
    pub blue: f64,
}

/// Where CapCut keeps its colour engine on this machine.
fn engine() -> Result<PathBuf> {
    let base = user_data().join("Cache/effect").join(ENGINE);
    fs::read_dir(&base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .find(|p| p.join("config.json").is_file())
        .ok_or_else(|| anyhow!("CapCut hasn't downloaded its colour engine yet. Open any clip's Adjust panel in CapCut once and move a slider, then try again"))
}

fn is_slider(m: &Value) -> bool {
    SLIDERS.iter().any(|x| m["type"] == x.kind)
}

/// The colour pieces a clip uses, by material list.
pub const LISTS: [&str; 5] = ["effects", "hsl", "color_curves", "primary_color_wheels", "log_color_wheels"];

fn find_mut<'a>(doc: &'a mut Value, refs: &[String], list: &str, pick: impl Fn(&Value) -> bool) -> Option<&'a mut Value> {
    doc["materials"][list].as_array_mut()?.iter_mut().find(|m| m["id"].as_str().is_some_and(|id| refs.iter().any(|r| r == id)) && pick(m))
}

/// Whether a keyframe group animates colour.
pub fn is_color_keyframe(ty: &str) -> bool {
    ty.starts_with("KFTypeHsl") || ty.ends_with("ColorWheelIntensity") || SLIDERS.iter().any(|s| crate::edit::slider_keyframe(s.kind) == Some(ty))
}

/// Applies `c` to the clip whose material refs are given, and returns its new refs.
pub fn apply(doc: &mut Value, refs: &[String], c: &Color) -> Result<Vec<String>> {
    let mut refs = refs.to_vec();
    if c.reset {
        let mut gone = vec![];
        for list in LISTS {
            for m in doc["materials"][list].as_array_mut().into_iter().flatten() {
                let id = m["id"].as_str().unwrap_or("").to_owned();
                if refs.contains(&id) && (list != "effects" || is_slider(m) || m["type"] == "lut") {
                    gone.push(id);
                }
            }
        }
        refs.retain(|r| !gone.contains(r));
        for list in LISTS {
            if let Some(a) = doc["materials"][list].as_array_mut() {
                a.retain(|m| !m["id"].as_str().is_some_and(|id| gone.iter().any(|g| g == id)));
            }
        }
    }
    if c.basic.is_empty() && c.hsl.is_empty() && c.curves.is_none() && c.wheels.is_none() && c.log_wheels.is_none() && c.lut.is_none() {
        ensure!(c.reset, "no colour settings were given");
        return Ok(refs);
    }
    let path = engine()?;
    let (path, lumi) = (text(&path), text(path.join("lumi_hub_path")));
    let add = |doc: &mut Value, refs: &mut Vec<String>, list: &str, m: Value| -> Result<()> {
        refs.push(m["id"].as_str().unwrap_or_default().to_owned());
        if doc["materials"][list].is_null() {
            doc["materials"][list] = json!([]);
        }
        doc["materials"][list].as_array_mut().ok_or_else(|| anyhow!("the project's {list} list is damaged"))?.push(m);
        Ok(())
    };

    for (name, shown) in &c.basic {
        let sl = slider(name)?;
        let v = sl.stored(*shown)?;
        if let Some(m) = find_mut(doc, &refs, "effects", |m| m["type"] == sl.kind && is_slider(m)) {
            m["value"] = json!(v);
        } else {
            let m = json!({"id": uid(), "effect_id": ENGINE, "resource_id": ENGINE, "name": "", "type": sl.kind, "sub_type": "none",
                "path": path, "lumi_hub_path": lumi, "value": v, "visible": true, "platform": "all", "source_platform": 1, "version": sl.version});
            add(doc, &mut refs, "effects", m)?;
        }
    }
    for (band, h) in &c.hsl {
        let i = BANDS
            .iter()
            .position(|b| b.0 == band)
            .ok_or_else(|| anyhow!("there is no HSL colour \"{band}\"; use {}", BANDS.map(|b| b.0).join(", ")))?;
        for v in [h.hue, h.saturation, h.brightness].into_iter().flatten() {
            ensure!((-100..=100).contains(&v), "HSL values must be -100 to 100, not {v}");
        }
        if find_mut(doc, &refs, "hsl", |m| m["hsl_color_type"] == i + 1).is_none() {
            let m = json!({"id": uid(), "constant_material_id": uid(), "hsl_color_type": i + 1, "hue": 0, "saturation": 0, "lightness": 0,
                "interacting": false, "version": "1", "path": path, "type": "hsl", "lumi_hub_path": lumi, "custom_color": BANDS[i].1,
                "resource_id": ENGINE, "source_platform": 1});
            add(doc, &mut refs, "hsl", m)?;
        }
        let m = find_mut(doc, &refs, "hsl", |m| m["hsl_color_type"] == i + 1).ok_or_else(|| anyhow!("HSL entry was lost"))?;
        for (key, v) in [("hue", h.hue), ("saturation", h.saturation), ("lightness", h.brightness)] {
            if let Some(v) = v {
                m[key] = json!(v);
            }
        }
    }
    if let Some(cv) = &c.curves {
        if find_mut(doc, &refs, "color_curves", |_| true).is_none() {
            let m = json!({"id": uid(), "type": "color_curves", "panel": "adjust_collection", "resource_id": ENGINE, "source_platform": 1, "path": path,
                "luma": [], "red": [], "green": [], "blue": [], "lumi_hub_path": lumi, "link_status": false, "select_channel": 0});
            add(doc, &mut refs, "color_curves", m)?;
        }
        let m = find_mut(doc, &refs, "color_curves", |_| true).ok_or_else(|| anyhow!("curves entry was lost"))?;
        for (key, pts) in [("luma", &cv.luma), ("red", &cv.red), ("green", &cv.green), ("blue", &cv.blue)] {
            if let Some(pts) = pts {
                m[key] = curve(pts)?;
            }
        }
    }
    for (list, names, w) in [
        ("primary_color_wheels", ["lift", "gamma", "gain", "offset"], &c.wheels),
        ("log_color_wheels", ["shadow", "midtone", "highlight", "offset"], &c.log_wheels),
    ] {
        let Some(w) = w else { continue };
        if find_mut(doc, &refs, list, |_| true).is_none() {
            let mut m = json!({"id": uid(), "type": list, "panel": "adjust_collection", "resource_id": ENGINE, "path": path,
                "intensity": 1.0, "lumi_hub_path": lumi, "source_platform": 1});
            for n in names {
                m[n] = json!({"red": 0.0, "green": 0.0, "blue": 0.0, "luma": 0.0, "saturation": 0.0});
            }
            add(doc, &mut refs, list, m)?;
        }
        let m = find_mut(doc, &refs, list, |_| true).ok_or_else(|| anyhow!("wheels entry was lost"))?;
        for (key, wheel) in names.into_iter().zip([&w.shadows, &w.midtones, &w.highlights, &w.offset]) {
            let Some(x) = wheel else { continue };
            for v in [x.red, x.green, x.blue] {
                ensure!((-1.0..=1.0).contains(&v), "wheel values must be -1 to 1, not {v}");
            }
            // CapCut's brightness ring moves all three together and records the shared part as luma.
            let luma = if x.red == x.green && x.green == x.blue { x.red } else { 0.0 };
            m[key] = json!({"red": x.red, "green": x.green, "blue": x.blue, "luma": luma, "saturation": 0.0});
        }
        if let Some(i) = w.intensity {
            ensure!((0.0..=100.0).contains(&i), "wheel intensity must be 0 to 100");
            m["intensity"] = json!(i / 100.0);
        }
    }
    if let Some(l) = &c.lut {
        let old = find_mut(doc, &refs, "effects", |m| m["type"] == "lut").and_then(|m| m["id"].as_str().map(str::to_owned));
        refs.retain(|r| Some(r) != old.as_ref());
        if !l.path.is_empty() {
            let v = l.intensity.unwrap_or(100.0);
            ensure!((0.0..=100.0).contains(&v), "LUT intensity must be 0 to 100");
            let (engine, lumi) = match LUT_ENGINE {
                Some(e) => (e.to_owned(), String::new()),
                None => engine().map(|e| (text(&e), text(e.join("lumi_hub_path"))))?,
            };
            let (file, name) = install_lut(&l.path)?;
            let mut m = json!({"id": uid(), "effect_id": "", "resource_id": "", "name": name, "type": "lut", "sub_type": "none",
                "path": format!("{file};{engine}"), "value": v / 100.0, "visible": true, "platform": "all", "source_platform": 1, "version": ""});
            if !lumi.is_empty() {
                m["lumi_hub_path"] = json!(lumi);
            }
            add(doc, &mut refs, "effects", m)?;
        }
    }
    Ok(refs)
}

/// Copies a .cube into CapCut's LUT folder, so the project keeps working if the original moves.
fn install_lut(path: &str) -> Result<(String, String)> {
    let p = std::path::Path::new(path);
    let is_cube = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("cube"));
    ensure!(p.is_absolute() && p.is_file() && is_cube, "there is no .cube file at {path}");
    let (Some(stem), Some(name)) = (p.file_stem().and_then(|s| s.to_str()), p.file_name().and_then(|s| s.to_str())) else {
        bail!("{path} has an unreadable name");
    };
    let bytes = fs::read(p)?;
    ensure!(String::from_utf8_lossy(&bytes).contains("LUT_3D_SIZE"), "{path} is not a 3D LUT");
    let dir = user_data().join("Resources/Lut").join(stem);
    let dest = dir.join(name);
    if dest.exists() {
        ensure!(fs::read(&dest)? == bytes, "CapCut already has a different LUT called \"{stem}\"; rename yours");
    } else {
        fs::create_dir_all(&dir)?;
        fs::write(&dest, bytes)?;
    }
    register_lut(&dir, &dest, path, name, stem)?;
    Ok((text(&dest), name.to_owned()))
}

/// Adds the LUT to CapCut's own menu, so its name shows on the clip and the user can pick it elsewhere.
/// CapCut reads the list when it starts and may rewrite it while running, so this waits for a closed CapCut;
/// the grade itself works either way.
fn register_lut(dir: &std::path::Path, dest: &std::path::Path, origin: &str, name: &str, stem: &str) -> Result<()> {
    let list = user_data().join("Resources/Lut/LutImportCfg.json");
    let mut v: Value = if list.exists() { serde_json::from_slice(&fs::read(&list)?).map_err(|_| anyhow!("CapCut's LUT list is damaged"))? } else { json!([]) };
    let rows = v.as_array_mut().ok_or_else(|| anyhow!("CapCut's LUT list is damaged"))?;
    let file = text(dest);
    if rows.iter().any(|r| r["path"] == file) || crate::draft::capcut_running()? {
        return Ok(());
    }
    let image = dir.join(format!("{stem}.jpeg"));
    // Only a thumbnail, so a failure here doesn't matter.
    let _ = std::process::Command::new(crate::os::tool("ffmpeg"))
        .current_dir(dir)
        .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", "testsrc2=size=200x200:rate=1", "-frames:v", "1", "-vf"])
        .arg(format!("lut3d='{}'", name.replace('\\', "\\\\").replace(':', "\\:").replace('\'', "'\\\\\\''")))
        .arg(&image)
        .status();
    rows.push(json!({"imagePath": text(&image), "originPath": text(origin), "path": file, "title": name}));
    crate::draft::write_atomic(&list, &serde_json::to_vec_pretty(&v)?)
}

/// Handles the way CapCut draws them: each inner point leans along its neighbours, end points aim halfway at the next handle.
fn curve(p: &[[f64; 2]]) -> Result<Value> {
    if p.is_empty() {
        return Ok(json!([]));
    }
    ensure!(p.len() >= 2 && p[0][0] == 0.0 && p[p.len() - 1][0] == 1.0, "a curve needs a first point at input 0 and a last point at input 1");
    ensure!(p.iter().flatten().all(|v| (0.0..=1.0).contains(v)), "curve points must be 0 to 1");
    if p.windows(2).any(|w| w[1][0] - w[0][0] < 0.01) {
        bail!("curve points must go left to right, at least 0.01 apart");
    }
    let n = p.len();
    let mut left = p.to_vec();
    let mut right = p.to_vec();
    for i in 1..n - 1 {
        let slope = (p[i + 1][1] - p[i - 1][1]) / (p[i + 1][0] - p[i - 1][0]);
        let (dl, dr) = ((p[i][0] - p[i - 1][0]) / 3.0, (p[i + 1][0] - p[i][0]) / 3.0);
        left[i] = [p[i][0] - dl, (p[i][1] - slope * dl).clamp(0.0, 1.0)];
        right[i] = [p[i][0] + dr, (p[i][1] + slope * dr).clamp(0.0, 1.0)];
    }
    let mid = |a: [f64; 2], b: [f64; 2]| [f64::midpoint(a[0], b[0]), f64::midpoint(a[1], b[1])];
    if n == 2 {
        right[0] = [1.0 / 3.0, p[0][1] + (p[1][1] - p[0][1]) / 3.0];
        left[1] = [2.0 / 3.0, p[0][1] + (p[1][1] - p[0][1]) * 2.0 / 3.0];
    } else {
        right[0] = mid(p[0], left[1]);
        left[n - 1] = mid(right[n - 2], p[n - 1]);
    }
    let xy = |a: [f64; 2]| json!({"x": a[0], "y": a[1]});
    Ok((0..n).map(|i| json!({"sync_direction_control": true, "anchor": xy(p[i]), "left_control": xy(left[i]), "right_control": xy(right[i])})).collect())
}

/// What colour work a clip has, in the numbers CapCut shows.
pub fn describe(doc: &Value, refs: &[String]) -> Value {
    let mine = |list: &str| -> Vec<&Value> {
        doc["materials"][list].as_array().into_iter().flatten().filter(|m| m["id"].as_str().is_some_and(|id| refs.iter().any(|r| r == id))).collect()
    };
    let mut out = serde_json::Map::new();
    let basic: serde_json::Map<String, Value> = mine("effects")
        .into_iter()
        .filter(|m| is_slider(m))
        .filter_map(|m| {
            let sl = SLIDERS.iter().find(|x| m["type"] == x.kind)?;
            Some((sl.name.to_owned(), json!((m["value"].as_f64()? * sl.max * 10.0).round() / 10.0)))
        })
        .collect();
    if !basic.is_empty() {
        out.insert("basic".into(), basic.into());
    }
    let hsl: serde_json::Map<String, Value> = mine("hsl")
        .into_iter()
        // CapCut adds an empty red entry whenever a clip is clicked with the Adjust panel open.
        .filter(|m| ["hue", "saturation", "lightness"].iter().any(|k| m[*k].as_f64().unwrap_or(0.0) != 0.0))
        .map(|m| {
            let name = m["hsl_color_type"].as_u64().and_then(|t| BANDS.get(t.wrapping_sub(1) as usize)).map_or("custom", |b| b.0);
            (name.to_owned(), json!({"hue": m["hue"], "saturation": m["saturation"], "brightness": m["lightness"]}))
        })
        .collect();
    if !hsl.is_empty() {
        out.insert("hsl".into(), hsl.into());
    }
    if let Some(m) = mine("color_curves").first() {
        let pts = |k: &str| -> Vec<Value> { m[k].as_array().into_iter().flatten().map(|p| json!([p["anchor"]["x"], p["anchor"]["y"]])).collect() };
        out.insert("curves".into(), ["luma", "red", "green", "blue"].iter().filter(|k| !pts(k).is_empty()).map(|k| ((*k).to_owned(), json!(pts(k)))).collect());
    }
    for (list, out_name, names) in [
        ("primary_color_wheels", "wheels", ["lift", "gamma", "gain", "offset"]),
        ("log_color_wheels", "log_wheels", ["shadow", "midtone", "highlight", "offset"]),
    ] {
        if let Some(m) = mine(list).first() {
            let mut w: serde_json::Map<String, Value> =
                ["shadows", "midtones", "highlights", "offset"].iter().zip(names).map(|(ours, k)| ((*ours).to_owned(), json!({"red": m[k]["red"], "green": m[k]["green"], "blue": m[k]["blue"]}))).collect();
            w.insert("intensity".into(), json!(m["intensity"].as_f64().map(|v| (v * 100.0).round())));
            out.insert(out_name.into(), w.into());
        }
    }
    if let Some(m) = mine("effects").into_iter().find(|m| m["type"] == "lut") {
        let file = m["path"].as_str().and_then(|p| p.split(';').next()).unwrap_or("");
        out.insert("lut".into(), json!({"path": file, "intensity": m["value"].as_f64().map(|v| (v * 100.0).round())}));
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The points and handles CapCut itself saved for one dragged luma point.
    #[test]
    fn curve_handles_match_capcut() {
        let v = curve(&[[0.0, 0.0], [0.498_620_135_967_548_06, 0.646_326_555_524_553_6], [1.0, 1.0]]).unwrap();
        let near = |a: &Value, b: f64| assert!((a.as_f64().unwrap() - b).abs() < 0.002, "{a} vs {b}");
        near(&v[0]["right_control"]["x"], 0.165_976);
        near(&v[0]["right_control"]["y"], 0.239_829);
        near(&v[1]["left_control"]["y"], 0.479_659);
        near(&v[1]["right_control"]["y"], 0.812_993);
        near(&v[2]["left_control"]["y"], 0.906_496);
        assert!(curve(&[[0.0, 0.0], [0.5, 1.2], [1.0, 1.0]]).is_err());
        assert!(curve(&[[0.2, 0.0], [1.0, 1.0]]).is_err());
    }

    #[test]
    fn sliders_store_what_capcut_stores() {
        assert_eq!(slider("contrast").unwrap().stored(50.0).unwrap(), 1.0);
        assert_eq!(slider("shadows").unwrap().stored(1.0).unwrap(), 0.02);
        assert_eq!(slider("clarity").unwrap().stored(26.0).unwrap(), 0.26);
        assert!(slider("sharpen").unwrap().stored(-1.0).is_err());
        assert!(slider("hue").is_err());
    }
}
