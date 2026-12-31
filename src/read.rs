//! A plain summary of a timeline: what an agent needs to edit it, in seconds and in the numbers CapCut shows.

use crate::{
    color,
    edit::{material, refs_of, str_of},
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

fn sec(v: f64) -> Value {
    json!((v / 1e3).round() / 1e3)
}

fn round(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn db(v: f64) -> f64 {
    if v <= 0.0 { -60.0 } else { (200.0 * v.log10()).round() / 10.0 }
}

/// The switches at the start of a track in CapCut.
const SWITCHES: [(u64, &str); 3] = [(1, "muted"), (2, "hidden"), (4, "locked")];

pub fn timeline(doc: &Value) -> Value {
    let mut first_video = true;
    let tracks: Vec<Value> = doc["tracks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let kind = str_of(&t["type"]);
            let main = kind == "video" && std::mem::take(&mut first_video);
            let items: Vec<Value> = t["segments"].as_array().into_iter().flatten().map(|s| item(doc, kind, s)).collect();
            let mut track = json!({"track": if main { "main" } else { str_of(&t["name"]) }, "kind": kind, "items": items});
            for (bit, name) in SWITCHES {
                if t["attribute"].as_u64().unwrap_or(0) & bit != 0 {
                    track[name] = json!(true);
                }
            }
            track
        })
        .collect();
    json!({
        "canvas": [doc["canvas_config"]["width"], doc["canvas_config"]["height"]],
        "fps": doc["fps"],
        "seconds": sec(doc["duration"].as_f64().unwrap_or(0.0)),
        "tracks": tracks,
    })
}

fn item(doc: &Value, kind: &str, s: &Value) -> Value {
    let refs = refs_of(s);
    let mat = material(doc, str_of(&s["material_id"])).map(|m| m.1).unwrap_or(&Value::Null);
    let mut o = Map::new();
    let mut put = |k: &str, v: Value| {
        o.insert(k.to_owned(), v);
    };
    let num = |v: &Value, or: f64| v.as_f64().unwrap_or(or);
    let sp = num(&s["speed"], 1.0);
    put("id", json!(str_of(&s["id"]).get(..8).unwrap_or(str_of(&s["id"]))));
    put("at", sec(num(&s["target_timerange"]["start"], 0.0)));
    put("duration", sec(num(&s["target_timerange"]["duration"], 0.0)));
    if matches!(kind, "filter" | "effect" | "sticker" | "adjust") {
        put("name", mat["name"].clone());
        if num(&mat["value"], 1.0) != 1.0 {
            put("strength", json!(round(num(&mat["value"], 1.0) * 100.0)));
        }
        let set: Map<String, Value> = mat["adjust_params"].as_array().into_iter().flatten().map(|p| (str_of(&p["name"]).to_owned(), json!(round(num(&p["value"], 0.0) * 100.0)))).collect();
        if !set.is_empty() {
            put("settings", json!(set));
        }
    } else if kind == "text" {
        let c: Value = serde_json::from_str(str_of(&mat["content"])).unwrap_or_default();
        put("text", c["text"].clone());
        put("size", mat["font_size"].as_f64().map_or_else(|| c["styles"][0]["size"].clone(), |v| json!(round(v))));
        put("color", mat["text_color"].clone());
        let styles = c["styles"].as_array().map_or(&[][..], Vec::as_slice);
        for k in ["bold", "italic", "underline"] {
            if styles.iter().any(|s| s[k] == true) {
                put(k, json!(true));
            }
        }
        let hex = |f: &Value| f["content"]["solid"]["color"].as_array().map(|c| c.iter().fold("#".to_owned(), |h, v| h + &format!("{:02X}", (num(v, 0.0) * 255.0).round() as u8)));
        // CapCut doesn't always keep the text's own colour in step with its only stretch.
        let plain = |s: &Value| hex(&s["fill"]).is_none_or(|c| str_of(&mat["text_color"]).get(..7).is_some_and(|t| c.eq_ignore_ascii_case(t)));
        if styles.len() > 1 || styles.first().is_some_and(|s| !plain(s)) {
            let words: Vec<u16> = str_of(&c["text"]).encode_utf16().collect();
            let part = |s: &Value| Some(String::from_utf16_lossy(words.get(s["range"][0].as_u64()? as usize..s["range"][1].as_u64()? as usize)?));
            put("parts", styles.iter().map(|s| json!({"text": part(s), "size": s["size"], "color": hex(&s["fill"])})).collect());
        }
        if let Some(a) = mat["alignment"].as_u64().filter(|a| *a != 1) {
            put("align", json!(["left", "center", "right"].get(a as usize)));
        }
        for (k, v, unit, off) in [("letter_spacing", &mat["letter_spacing"], 0.05, 0.0), ("line_spacing", &mat["line_spacing"], 0.05, 0.02)] {
            let v = round((num(v, off) - off) / unit);
            if v != 0.0 {
                put(k, json!(v));
            }
        }
        if let Some(s) = styles.first().and_then(|s| s["strokes"].get(0)) {
            put("stroke", json!({"color": hex(s), "width": round(num(&s["width"], 0.0) * 500.0)}));
        }
        if mat["has_shadow"] == true {
            put("shadow", json!({"color": mat["shadow_color"], "opacity": mat["shadow_alpha"], "blur": mat["shadow_smoothing"], "distance": mat["shadow_distance"], "angle": mat["shadow_angle"]}));
        }
        if num(&mat["background_style"], 0.0) > 0.0 {
            put("background", json!({"color": mat["background_color"], "opacity": mat["background_alpha"], "radius": mat["background_round_radius"]}));
        }
        if let Some(f) = mat["font_path"].as_str().filter(|f| !f.is_empty() && !f.contains("/Resources/Font/SystemFont/")) {
            put("font", json!(f));
        }
    } else {
        put("file", mat["path"].clone());
        if !s["source_timerange"].is_null() && mat["type"] != "photo" {
            let from = num(&s["source_timerange"]["start"], 0.0);
            put("source_in", sec(from));
            put("source_out", sec(from + num(&s["source_timerange"]["duration"], 0.0)));
            put("source_length", sec(num(&mat["duration"], 0.0)));
        }
        let level = num(&mat["stable"]["stable_level"], 0.0);
        if level > 0.0 {
            put("stabilize", json!(level));
        }
        let c = &mat["crop"];
        let crop = [num(&c["upper_left_x"], 0.0), num(&c["upper_left_y"], 0.0), 1.0 - num(&c["lower_right_x"], 1.0), 1.0 - num(&c["lower_right_y"], 1.0)];
        if crop.iter().any(|v| *v > 0.0005) {
            put("crop", json!({"left": round(crop[0]), "top": round(crop[1]), "right": round(crop[2]), "bottom": round(crop[3])}));
        }
        if sp != 1.0 {
            put("speed", json!(round(sp)));
        }
        let v = num(&s["volume"], 1.0);
        if v != 1.0 {
            put("volume_db", json!(db(v)));
        }
    }
    if s["visible"] == false {
        put("hidden", json!(true));
    }
    if s["reverse"] == true {
        put("reversed", json!(true));
    }
    let c = &s["clip"];
    let height = num(&c["scale"]["y"], 1.0);
    if height != num(&c["scale"]["x"], 1.0) {
        put("scale_y", json!(round(height)));
    }
    for (k, v, usual) in [
        ("x", &c["transform"]["x"], 0.0),
        ("y", &c["transform"]["y"], 0.0),
        ("scale", &c["scale"]["x"], 1.0),
        ("rotation", &c["rotation"], 0.0),
        ("opacity", &c["alpha"], 1.0),
    ] {
        if num(v, usual) != usual {
            put(k, json!(round(num(v, usual))));
        }
    }
    for (k, v) in [("flip_horizontal", &c["flip"]["horizontal"]), ("flip_vertical", &c["flip"]["vertical"])] {
        if *v == true {
            put(k, json!(true));
        }
    }
    let grade = color::describe(doc, &refs);
    if grade.as_object().is_some_and(|g| !g.is_empty()) {
        put("grade", grade);
    }
    for r in &refs {
        match material(doc, r) {
            Some(("transitions", m)) => put("transition_after", json!({"name": m["name"], "duration": sec(num(&m["duration"], 0.0))})),
            Some(("audio_fades", m)) => {
                for (k, f) in [("fade_in", "fade_in_duration"), ("fade_out", "fade_out_duration")] {
                    if num(&m[f], 0.0) > 0.0 {
                        put(k, sec(num(&m[f], 0.0)));
                    }
                }
            }
            Some(("speeds", m)) if m["mode"] == 1 => {
                put("speed_curve", m["curve_speed"]["speed_points"].as_array().into_iter().flatten().map(|p| json!([p["x"], p["y"]])).collect());
            }
            Some(("material_animations", m)) => {
                let all: Vec<Value> = m["animations"].as_array().into_iter().flatten().map(|a| {
                    let when = match str_of(&a["type"]) { "group" => "combo", t => t };
                    json!({"when": when, "name": a["name"], "duration": sec(num(&a["duration"], 0.0))})
                }).collect();
                if !all.is_empty() {
                    put("animations", json!(all));
                }
            }
            Some(("common_mask", m)) => {
                let c = &m["config"];
                put("mask", json!({"shape": str_of(&m["name"]).to_lowercase(), "x": c["centerX"], "y": c["centerY"], "width": c["width"], "height": c["height"], "rotation": c["rotation"],
                    "feather": round(num(&c["feather"], 0.0) * 100.0), "round_corner": round(num(&c["roundCorner"], 0.0) * 100.0), "invert": c["invert"]}));
            }
            Some(("chromas", m)) => put("chroma_key", json!({"color": str_of(&m["color"]).get(..7), "strength": round(num(&m["intensity_value"], 0.0) * 100.0), "shadow": round(num(&m["shadow_value"], 0.0) * 100.0),
                "edge_smooth": round(num(&m["edge_smooth_value"], 0.0) * 100.0), "spill": round(num(&m["spill_value"], 0.0) * 100.0)})),
            Some(("effects", m)) if m["type"] == "mix_mode" => put("blend", json!(crate::edit::blend_name(str_of(&m["resource_id"])).unwrap_or(str_of(&m["name"])))),
            Some(("effects", m)) if m["type"] == "text_effect" => put("text_effect", m["name"].clone()),
            Some(("effects", m)) if m["type"] == "filter" => put("filter", m["name"].clone()),
            Some(("canvases", m)) if m["type"] == "canvas_blur" => {
                let b = num(&m["blur"], 0.0);
                put("background", json!({"blur": crate::edit::BLURS.iter().position(|x| (x - b).abs() < 0.03).map_or(json!(b), |i| json!(i + 1))}));
            }
            Some(("canvases", m)) if !str_of(&m["color"]).is_empty() => put("background", json!({"color": m["color"]})),
            _ => {}
        }
    }
    let from = num(&s["source_timerange"]["start"], 0.0);
    let keys: BTreeMap<String, Vec<Value>> = s["common_keyframes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|g| {
            let (name, show) = property(doc, g);
            let pts = g["keyframe_list"].as_array().into_iter().flatten();
            let before = std::iter::once(&Value::Null).chain(pts.clone());
            (name, pts.zip(before).map(|(p, prev)| {
                let mut v = vec![sec((num(&p["time_offset"], 0.0) - from) / sp), json!(round(show(num(&p["values"][0], 0.0))))];
                if let Some(ease) = ease_into(prev, p) {
                    v.push(json!(ease));
                }
                json!(v)
            }).collect())
        })
        .collect();
    if !keys.is_empty() {
        put("keyframes", json!(keys));
    }
    Value::Object(o)
}

/// How the move into a keyframe runs, in the words apply_edits takes. None is linear. "custom" is a curve the user drew, which apply_edits can't make.
fn ease_into(prev: &Value, p: &Value) -> Option<&'static str> {
    let (start, end) = (&prev["right_control"], &p["left_control"]);
    let is_set = |v: &Value| v.as_f64().unwrap_or(0.0) != 0.0;
    if is_set(&start["y"]) || is_set(&end["y"]) {
        return Some("custom");
    }
    match (is_set(&start["x"]), is_set(&end["x"])) {
        (true, true) => Some("ease"),
        (true, false) => Some("ease_in"),
        (false, true) => Some("ease_out"),
        (false, false) => None,
    }
}

/// Our name for a keyframed property, and how to turn CapCut's stored value into the shown one.
fn property(doc: &Value, g: &Value) -> (String, Box<dyn Fn(f64) -> f64>) {
    let ty = str_of(&g["property_type"]);
    let same: Box<dyn Fn(f64) -> f64> = Box::new(|v| v);
    if let Some(sl) = color::SLIDERS.iter().find(|x| crate::edit::slider_keyframe(x.kind) == Some(ty)) {
        let max = sl.max;
        return (sl.name.to_owned(), Box::new(move |v| v * max));
    }
    if let Some(what) = ty.strip_prefix("KFTypeHsl").and_then(|t| t.strip_suffix("Intensity")) {
        let owner = doc["materials"]["hsl"].as_array().into_iter().flatten().find(|m| m["constant_material_id"] == g["material_id"]);
        let band = owner.and_then(|m| m["hsl_color_type"].as_u64()).and_then(|n| color::BANDS.get(n.wrapping_sub(1) as usize)).map_or("custom", |b| b.0);
        return (format!("hsl.{band}.{}", if what == "Lightness" { "brightness".to_owned() } else { what.to_lowercase() }), same);
    }
    match ty {
        "KFTypePositionX" => ("x".into(), same),
        "KFTypePositionY" => ("y".into(), same),
        "KFTypeScaleX" => ("scale".into(), same),
        "KFTypeScaleY" => ("scale_y".into(), same),
        "KFTypeRotation" => ("rotation".into(), same),
        "KFTypeAlpha" => ("opacity".into(), same),
        "KFTypeCommonMaskPositionX" => ("mask_x".into(), same),
        "KFTypeCommonMaskPositionY" => ("mask_y".into(), same),
        "KFTypeCommonMaskSizeWidth" => ("mask_width".into(), same),
        "KFTypeCommonMaskSizeHeight" => ("mask_height".into(), same),
        "KFTypeCommonMaskRotation" => ("mask_rotation".into(), same),
        "KFTypeCommonMaskFeather" => ("mask_feather".into(), Box::new(|v| v * 100.0)),
        "KFTypeCommonMaskRoundCorner" => ("mask_round_corner".into(), Box::new(|v| v * 100.0)),
        "KFTypeVolume" => ("volume_db".into(), Box::new(db)),
        "KFTypePrimaryColorWheelIntensity" => ("wheels_intensity".into(), Box::new(|v| v * 100.0)),
        "KFTypeLogColorWheelIntensity" => ("log_wheels_intensity".into(), Box::new(|v| v * 100.0)),
        other => (other.to_owned(), same),
    }
}

/// What differs between two summaries, item by item.
pub fn changes(before: &Value, after: &Value) -> Value {
    let items = |v: &Value| -> BTreeMap<String, Value> {
        v["tracks"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|t| t["items"].as_array().into_iter().flatten().map(|i| (str_of(&i["id"]).to_owned(), {
                let mut i = i.clone();
                i["track"] = t["track"].clone();
                for (_, name) in SWITCHES.iter().filter(|s| t[s.1] == true) {
                    i[format!("track_{name}")] = json!(true);
                }
                i
            })))
            .collect()
    };
    let (a, b) = (items(before), items(after));
    let mut changed = vec![];
    for (id, new) in &b {
        let Some(old) = a.get(id) else { continue };
        let keys: std::collections::BTreeSet<&String> = old.as_object().into_iter().chain(new.as_object()).flat_map(|m| m.keys()).collect();
        let diff: Map<String, Value> = keys.into_iter().filter(|k| old[k.as_str()] != new[k.as_str()]).map(|k| (k.clone(), json!({"was": old[k.as_str()], "now": new[k.as_str()]}))).collect();
        if !diff.is_empty() {
            changed.push(json!({"id": id, "changes": diff}));
        }
    }
    let project: Map<String, Value> = ["canvas", "fps"].into_iter().filter(|k| before[*k] != after[*k]).map(|k| (k.to_owned(), json!({"was": before[k], "now": after[k]}))).collect();
    json!({
        "project": project,
        "added": b.iter().filter(|(k, _)| !a.contains_key(*k)).map(|x| x.1).collect::<Vec<_>>(),
        "removed": a.iter().filter(|(k, _)| !b.contains_key(*k)).map(|x| x.1).collect::<Vec<_>>(),
        "changed": changed,
    })
}

#[cfg(test)]
mod tests {
    use super::ease_into;
    use serde_json::json;

    #[test]
    fn easing_reads_back_as_it_was_written() {
        let point = |left: f64, right: f64, y: f64| json!({"left_control": {"x": left, "y": 0.0}, "right_control": {"x": right, "y": y}});
        let (flat, out) = (point(0.0, 0.0, 0.0), point(0.0, 4.0, 0.0));
        assert_eq!(ease_into(&flat, &flat), None);
        assert_eq!(ease_into(&out, &flat), Some("ease_in"));
        assert_eq!(ease_into(&flat, &point(-4.0, 0.0, 0.0)), Some("ease_out"));
        assert_eq!(ease_into(&out, &point(-4.0, 0.0, 0.0)), Some("ease"));
        assert_eq!(ease_into(&point(0.0, 4.0, 1.0), &flat), Some("custom"));
        // The first keyframe has nothing before it.
        assert_eq!(ease_into(&json!(null), &flat), None);
    }
}
