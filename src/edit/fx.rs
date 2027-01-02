//! Everything a clip can wear: animations, masks, chroma key, stabilizing, blend modes, crop, backgrounds and speed curves,
//! plus the layers that sit on their own tracks: filters, effects, stickers and adjustment layers.
//! Each record copies one CapCut 10.2 saved itself (see FORMAT.md).

use super::*;
use crate::{
    effects::{self, Effect},
    os,
};
use std::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum When {
    /// Plays as the item appears.
    In,
    /// Plays as the item leaves.
    Out,
    /// Video and photos only: covers the whole clip.
    Combo,
    /// Text only: repeats while the text is up.
    Loop,
    /// Text only: CapCut's word-by-word caption styles. They follow the `words` given to add_captions.
    Caption,
}

/// Sizes and positions are fractions of the clip's own picture.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mask {
    /// circle, rectangle, split, filmstrip, heart or stars.
    pub shape: String,
    /// 0 is the middle, -1 the left edge, 1 the right edge.
    #[serde(default)]
    pub x: f64,
    /// 0 is the middle, 1 the top edge, -1 the bottom edge.
    #[serde(default)]
    pub y: f64,
    /// 1 is the clip's full width (default 0.5).
    pub width: Option<f64>,
    /// 1 is the clip's full height. Leave out to keep the shape even. For filmstrip, only the height counts.
    pub height: Option<f64>,
    /// Degrees.
    #[serde(default)]
    pub rotation: f64,
    /// Soft edge, 0 to 100.
    #[serde(default)]
    pub feather: f64,
    /// Rounded corners for rectangle, 0 to 100.
    #[serde(default)]
    pub round_corner: f64,
    /// Show what is outside the shape instead.
    #[serde(default)]
    pub invert: bool,
}

/// Removes a background colour such as a green screen.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChromaKey {
    /// The colour to remove, "#RRGGBB". Look at the footage for the exact shade.
    pub color: String,
    /// 0 to 100 (default 20).
    pub strength: Option<f64>,
    /// 0 to 100 (default 0).
    pub shadow: Option<f64>,
    /// 0 to 100 (default 0).
    pub edge_smooth: Option<f64>,
    /// Takes the screen's colour off the edges, 0 to 100 (default 0).
    pub spill: Option<f64>,
}

/// How much to cut off each side, 0 to 0.95 of the picture.
#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Crop {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

/// What shows where the picture doesn't fill the frame. Leave both out for black.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Backdrop {
    pub color: Option<String>,
    /// A blurred copy of the clip: 1 (light) to 4 (strong).
    pub blur: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    Filter,
    Effect,
    Sticker,
}

impl Layer {
    fn name(self) -> &'static str {
        match self {
            Self::Filter => "filter",
            Self::Effect => "effect",
            Self::Sticker => "sticker",
        }
    }
}

/// (our name, CapCut's name, its type, resource id, folder, width / height of an even shape)
type Shape = (&'static str, &'static str, &'static str, &'static str, &'static str, f64);
const SHAPES: [Shape; 6] = [
    ("circle", "Circle", "circle", "7374021188315517456", "1068046517/3ab1c47350d987c8ad415497e020a38b", 1.0),
    ("rectangle", "Rectangle", "rectangle", "7374021450748924432", "1068046516/02b8999168d121538a98ea59127483ef", 1.0),
    ("split", "Split", "line", "7374020197990011409", "1068046514/4c6a0ef5de6a844342d40330e00c59eb", 1.0),
    ("filmstrip", "Filmstrip", "mirror", "7374021024985125377", "1068046513/95ac211c99063c41b86b9b63742f4a6d", 1.0),
    ("heart", "Heart", "heart", "7350964630979613186", "1068046512/cfa1154e4873fda2c09716c8aa546236", 1.0),
    ("stars", "Stars", "pentagram", "7665298069453279761", "4711699390/d3eb0298b2b1c345c123470c9194c8ad", 1.047_101_449_3),
];

const BLENDS: [(&str, &str); 10] = [
    ("screen", "color_filter"),
    ("darken", "dark_en"),
    ("lighten", "bright_en"),
    ("overlay", "over_lay"),
    ("hard_light", "glare_pc"),
    ("soft_light", "soft_light"),
    ("linear_burn", "linear_deepening"),
    ("color_burn", "darken_color"),
    ("color_dodge", "color_dodge"),
    ("multiply", "multiply_blend_mode"),
];

/// CapCut's four blurred backgrounds.
pub const BLURS: [f64; 4] = [0.0625, 0.375, 0.75, 1.0];

pub fn blend_name(resource: &str) -> Option<&'static str> {
    let list = blends().ok()?;
    let key = str_of(&list.iter().find(|b| b["resourceId"] == resource)?["nameId"]).to_owned();
    BLENDS.iter().find(|b| b.1 == key).map(|b| b.0)
}

fn blends() -> Result<Vec<Value>> {
    let v: Value = serde_json::from_slice(&fs::read(os::resources()?.join("MixMode/MixMode.json")).context("CapCut's blend modes weren't found")?)?;
    Ok(v["resourceList"].as_array().cloned().unwrap_or_default())
}

fn percent(name: &str, v: f64) -> Result<f64> {
    ensure!((0.0..=100.0).contains(&v), "{name} must be 0 to 100");
    Ok(v / 100.0)
}

/// Total time a speed curve takes, as a share of the source's length. CapCut eases the speed over time between two points.
fn curve_time(points: &[[f64; 2]]) -> f64 {
    points.windows(2).map(|w| 2.0 * (w[1][0] - w[0][0]) / (w[0][1] + w[1][1])).sum()
}

impl Ctx<'_> {
    /// An effect from CapCut's catalogue, with the warnings its use deserves.
    pub(super) fn pick(&mut self, kind: &str, name: &str) -> Result<Effect> {
        let mut e = effects::find(kind, name)?;
        if !e.ready {
            // CapCut fetches these by id when the project opens, but not text effects or fonts.
            ensure!(!matches!(kind, "text_effect" | "font"), "\"{}\" isn't downloaded yet. In CapCut, click it once in its panel, then try again", e.name);
            e.path.clear();
            self.warn(&format!("CapCut will download \"{}\" when the project is opened, so this {} needs to be online then.", e.name, os::COMPUTER));
        }
        if e.pro {
            crate::plan::need_pro(&format!("\"{}\"", e.name))?;
        }
        Ok(e)
    }

    /// Replaces the clip's record in `list` that `old` picks. `None` just removes it.
    fn wear(&mut self, at: (usize, usize), list: &str, old: impl Fn(&Value) -> bool, new: Option<Value>) -> Result<()> {
        let mut refs = refs_of(self.seg(at));
        refs.retain(|r| !material(self.doc, r).is_some_and(|(l, m)| l == list && old(m)));
        if let Some(m) = new {
            refs.push(self.add_material(list, m)?);
        }
        self.seg(at)["extra_material_refs"] = json!(refs);
        Ok(())
    }

    fn kind(&self, at: (usize, usize)) -> String {
        str_of(&self.tracks()[at.0]["type"]).to_owned()
    }

    fn picture(&self, id: &str) -> Result<(usize, usize)> {
        let at = self.find(id)?;
        ensure!(self.kind(at) == "video", "that only works on video and photo clips");
        Ok(at)
    }

    /// The clip's own copy of its media record. Two halves of a split share one until something changes on only one of them.
    fn own_media(&mut self, at: (usize, usize)) -> Result<&mut Value> {
        let mut id = str_of(&self.seg(at)["material_id"]).to_owned();
        let users = self.tracks().iter().flat_map(|t| t["segments"].as_array().into_iter().flatten()).filter(|s| s["material_id"] == id.as_str()).count();
        if users > 1 {
            let mut m = material(self.doc, &id).ok_or_else(|| anyhow!("the clip's media record is missing"))?.1.clone();
            m["id"] = json!(uid());
            id = self.add_material("videos", m)?;
            self.seg(at)["material_id"] = json!(id);
        }
        self.doc["materials"]["videos"].as_array_mut().into_iter().flatten().find(|m| m["id"] == id.as_str()).ok_or_else(|| anyhow!("the clip's media record is missing"))
    }

    pub(super) fn has_word_times(&mut self, at: (usize, usize)) -> bool {
        let id = str_of(&self.seg(at)["material_id"]).to_owned();
        material(self.doc, &id).is_some_and(|m| m.0 == "texts" && m.1["words"]["text"].as_array().is_some_and(|w| !w.is_empty()))
    }

    /// Stores when each word is said, which caption animations follow. `given` is (word, start, end) in seconds from the start of the
    /// caption; empty spreads the words evenly.
    pub(super) fn word_times(&mut self, at: (usize, usize), given: &[(&str, f64, f64)]) -> Result<()> {
        let id = str_of(&self.seg(at)["material_id"]).to_owned();
        let len = dur(self.seg(at)) / 1000;
        let mat = self.doc["materials"]["texts"].as_array_mut().into_iter().flatten().find(|m| m["id"] == id.as_str()).ok_or_else(|| anyhow!("the text's record is missing"))?;
        let content: Value = serde_json::from_str(str_of(&mat["content"]))?;
        mat["words"] = timed(str_of(&content["text"]), len, given)?;
        Ok(())
    }

    pub(super) fn animate(&mut self, id: &str, when: When, name: Option<&str>, duration: Option<f64>) -> Result<()> {
        let at = self.find(id)?;
        let kind = self.kind(at);
        let text = kind == "text";
        ensure!(text || kind == "video", "animations go on video, photos and text");
        let (list, ty) = match (when, text) {
            (When::In, false) => ("clip_in", "in"),
            (When::Out, false) => ("clip_out", "out"),
            (When::Combo, false) => ("clip_combo", "group"),
            (When::In, true) => ("text_in", "in"),
            (When::Out, true) => ("text_out", "out"),
            (When::Loop, true) => ("text_loop", "loop"),
            (When::Caption, true) => ("text_caption", "caption"),
            (When::Combo, true) => bail!("text has no combo animations; use loop"),
            (_, false) => bail!("only text has loop and caption animations"),
        };
        let refs = refs_of(self.seg(at));
        let mut m = refs.iter().filter_map(|r| material(self.doc, r)).find(|m| m.0 == "material_animations").map_or_else(|| json!({"id": "", "type": "sticker_animation", "animations": [], "multi_language_current": "none"}), |m| m.1.clone());
        m["id"] = json!(uid());
        let mut all = m["animations"].as_array().cloned().unwrap_or_default();
        // A combo replaces in and out, and the other way round.
        all.retain(|a| a["type"] != ty && (name.is_none() || (ty == "group") == (a["type"] == "group")));
        if let Some(name) = name {
            let e = self.pick(list, name)?;
            let len = dur(self.seg(at));
            let d = duration.map_or_else(|| Ok(if ty == "group" { len } else { e.duration_us.unwrap_or(500_000) }), us)?;
            ensure!(d >= 100_000, "an animation must be at least 0.1s");
            if ty == "caption" && !self.has_word_times(at) {
                self.word_times(at, &[])?;
            }
            all.push(json!({"id": e.id, "type": ty, "start": 0, "duration": d, "path": e.path, "platform": "all", "resource_id": e.id,
                "third_resource_id": if text { "0" } else { e.id.as_str() }, "source_platform": 1, "name": e.name,
                "category_id": if text { match ty { "in" => "ruchang", "out" => "chuchang", "loop" => "xunhuan", _ => "caption" } } else { "" },
                "category_name": if text { ty } else { "" }, "panel": if text { "" } else { "video" },
                "material_type": if text { "sticker" } else { "video" }, "anim_adjust_params": null, "request_id": ""}));
        }
        let new = (!all.is_empty()).then(|| {
            m["animations"] = json!(all);
            m
        });
        self.wear(at, "material_animations", |_| true, new)
    }

    pub(super) fn mask(&mut self, id: &str, mask: Option<&Mask>) -> Result<()> {
        let at = self.picture(id)?;
        let new = match mask {
            None => None,
            Some(k) => {
                let (_, name, ty, res, dir, even) = *SHAPES
                    .iter()
                    .find(|s| s.0 == k.shape)
                    .ok_or_else(|| anyhow!("there is no mask \"{}\"; use {}", k.shape, SHAPES.map(|s| s.0).join(", ")))?;
                let path = draft::user_data().join("Cache/effect").join(dir);
                ensure!(path.is_dir(), "CapCut hasn't downloaded its masks yet. Open Video > Mask in CapCut once and click {name}");
                let seg = self.seg(at).clone(); let m = material(self.doc, str_of(&seg["material_id"])).map(|m| m.1.clone()).unwrap_or_default();
                let aspect = m["width"].as_f64().unwrap_or(1.0) / m["height"].as_f64().filter(|h| *h > 0.0).unwrap_or(1.0);
                let line = ty == "line";
                let w = k.width.unwrap_or(0.5);
                let h = if line { 0.0 } else { k.height.unwrap_or(w * aspect / even) };
                ensure!((0.01..=10.0).contains(&w) && (line || (0.01..=10.0).contains(&h)), "mask width and height must be 0.01 to 10");
                ensure!((-10.0..=10.0).contains(&k.x) && (-10.0..=10.0).contains(&k.y) && k.rotation.is_finite(), "mask x and y must be -10 to 10");
                let config = json!({"width": w, "height": h, "centerX": k.x, "centerY": k.y, "rotation": k.rotation, "feather": percent("feather", k.feather)?,
                    "expansion": 0.0, "roundCorner": percent("round_corner", k.round_corner)?, "invert": k.invert, "aspectRatio": even});
                Some(json!({"id": uid(), "type": "mask", "category": "video", "category_name": "", "category_id": "", "panel": "", "is_old_version": false,
                    "resource_id": res, "constant_material_id": uid(), "name": name, "resource_type": ty, "path": os::text(path), "position_info": "",
                    "config": config, "platform": "all", "loader_work_space": "", "track_segment": "", "contour_path": null, "source_platform": 0,
                    "text_config": {"content": "", "font_name": "", "font_path": "", "font_resource_id": "", "font_size": 15.0, "bold_width": 0.0, "italic_degree": 0,
                        "has_underline": false, "line_gap": 0.0, "char_spacing": 0.0, "align_type": 15, "scale": 1.0}}))
            }
        };
        self.seg(at)["enable_video_mask"] = json!(true);
        // Keyframes belong to the mask they were made for.
        if let Some(g) = self.seg(at)["common_keyframes"].as_array_mut() {
            g.retain(|g| !str_of(&g["property_type"]).starts_with("KFTypeCommonMask"));
        }
        self.wear(at, "common_mask", |_| true, new)
    }

    pub(super) fn chroma_key(&mut self, id: &str, key: Option<&ChromaKey>) -> Result<()> {
        let at = self.picture(id)?;
        let new = match key {
            None => None,
            Some(k) => {
                rgb(&k.color)?;
                Some(json!({"id": uid(), "type": "chroma", "color": format!("{}FF", k.color.to_uppercase()), "path": os::text(os::resources()?.join("Chroma2")), "resource_id": "",
                    "intensity_value": percent("strength", k.strength.unwrap_or(20.0))?, "shadow_value": percent("shadow", k.shadow.unwrap_or(0.0))?,
                    "edge_smooth_value": percent("edge_smooth", k.edge_smooth.unwrap_or(0.0))?, "spill_value": percent("spill", k.spill.unwrap_or(0.0))?,
                    "should_transfer_color": true, "version": "v2"}))
            }
        };
        self.wear(at, "chromas", |_| true, new)
    }

    pub(super) fn stabilize(&mut self, id: &str, level: u8) -> Result<()> {
        let at = self.picture(id)?;
        ensure!(level <= 3, "stabilize level must be 0 to 3");
        self.own_media(at)?["stable"] = json!({"stable_level": level, "matrix_path": "", "time_range": {"start": 0, "duration": 0}});
        if level > 0 {
            crate::plan::need_pro("Stabilize")?;
            self.warn("CapCut works out the stabilizing when the project is opened.");
        }
        Ok(())
    }

    pub(super) fn crop(&mut self, id: &str, c: Crop) -> Result<()> {
        let at = self.picture(id)?;
        ensure!([c.left, c.top, c.right, c.bottom].iter().all(|v| (0.0..=0.95).contains(v)), "crop sides must be 0 to 0.95");
        ensure!(c.left + c.right <= 0.95 && c.top + c.bottom <= 0.95, "that crop leaves nothing of the picture");
        let (l, t, r, b) = (c.left, c.top, 1.0 - c.right, 1.0 - c.bottom);
        let m = self.own_media(at)?;
        m["crop"] = json!({"upper_left_x": l, "upper_left_y": t, "upper_right_x": r, "upper_right_y": t, "lower_left_x": l, "lower_left_y": b, "lower_right_x": r, "lower_right_y": b});
        m["crop_ratio"] = json!("free");
        Ok(())
    }

    pub(super) fn blend(&mut self, id: &str, mode: &str) -> Result<()> {
        let at = self.picture(id)?;
        ensure!(!self.is_main(at.0), "blend modes mix a clip with what is under it, so use them on an overlay track");
        let new = if mode == "normal" {
            None
        } else {
            let key = BLENDS.iter().find(|b| b.0 == mode).ok_or_else(|| anyhow!("there is no blend mode \"{mode}\"; use normal, {}", BLENDS.map(|b| b.0).join(", ")))?.1;
            let b = blends()?.into_iter().find(|b| b["nameId"] == key).ok_or_else(|| anyhow!("this CapCut has no blend mode \"{mode}\""))?;
            Some(json!({"id": uid(), "type": "mix_mode", "sub_type": "none", "effect_id": b["effectId"], "resource_id": b["resourceId"], "name": key,
                "path": os::text(os::resources()?.join("MixMode").join(str_of(&b["path"]))), "value": 1.0, "visible": true, "platform": "all", "source_platform": 0, "apply_target_type": 0, "version": ""}))
        };
        self.wear(at, "effects", |m| m["type"] == "mix_mode", new)
    }

    pub(super) fn backdrop(&mut self, id: &str, b: &Backdrop) -> Result<()> {
        let at = self.picture(id)?;
        ensure!(self.is_main(at.0), "only clips on the main track have a background");
        ensure!(b.color.is_none() || b.blur.is_none(), "use color or blur, not both");
        let new = if let Some(l) = b.blur {
            let blur = BLURS.get(usize::from(l).wrapping_sub(1)).ok_or_else(|| anyhow!("background blur must be 1 to 4"))?;
            json!({"id": uid(), "type": "canvas_blur", "color": "", "blur": blur})
        } else {
            let color = b.color.as_deref().unwrap_or("");
            if !color.is_empty() {
                rgb(color)?;
            }
            json!({"id": uid(), "type": "canvas_color", "color": color, "blur": 0.0})
        };
        self.wear(at, "canvases", |_| true, Some(new))
    }

    pub(super) fn speed_curve(&mut self, id: &str, points: &[[f64; 2]]) -> Result<()> {
        let at = self.find(id)?;
        ensure!(matches!(self.kind(at).as_str(), "video" | "audio"), "speed curves go on video and sound");
        let seg = self.seg(at).clone();
        ensure!(material(self.doc, str_of(&seg["material_id"])).is_none_or(|m| m.1["type"] != "photo"), "a photo has no speed");
        ensure!(seg["common_keyframes"].as_array().is_none_or(Vec::is_empty), "set the speed curve before adding keyframes; its keyframes would land at the wrong times");
        ensure!(points.len() >= 2 && points[0][0] == 0.0 && points[points.len() - 1][0] == 1.0, "a speed curve needs a first point at 0 and a last point at 1");
        ensure!(points.windows(2).all(|w| w[1][0] > w[0][0]), "speed curve points must go left to right");
        ensure!(points.iter().all(|p| (0.1..=10.0).contains(&p[1])), "speeds in a curve must be 0.1 to 10");
        let average = 1.0 / curve_time(points);
        let refs = refs_of(&seg);
        let curve = json!({"id": uid(), "name": "Custom", "type": "curve_speed", "resource_id": "", "source_platform": 0, "speed_points": points.iter().map(|p| json!({"x": p[0], "y": p[1]})).collect::<Vec<_>>()});
        for m in self.doc["materials"]["speeds"].as_array_mut().into_iter().flatten().filter(|m| refs.iter().any(|r| m["id"] == r.as_str())) {
            m["mode"] = json!(1);
            m["speed"] = json!(average);
            m["curve_speed"] = curve.clone();
        }
        self.seg(at)["speed"] = json!(average);
        let (from, len) = (seg["source_timerange"]["start"].as_u64().unwrap_or(0), seg["source_timerange"]["duration"].as_u64().unwrap_or(0));
        self.set_length(at, from, len, average)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn add_layer(&mut self, kind: Layer, name: &str, at: f64, duration: f64, track: Option<&str>, strength: Option<f64>, settings: &BTreeMap<String, f64>, props: &Props, alias: Option<&String>) -> Result<()> {
        let e = self.pick(kind.name(), name)?;
        ensure!(kind != Layer::Sticker || (strength.is_none() && settings.is_empty()), "stickers have no strength or settings; use opacity");
        let value = strength.map_or(Ok(1.0), |v| percent("strength", v))?;
        for k in settings.keys() {
            ensure!(e.settings.iter().any(|s| s.0 == *k), "\"{}\" has no setting \"{k}\"; it has: {}", e.name, if e.settings.is_empty() { "none".into() } else { e.settings.iter().map(|s| s.0.clone()).collect::<Vec<_>>().join(", ") });
        }
        let (list, m) = match kind {
            Layer::Filter => ("effects", json!({"id": uid(), "effect_id": e.id, "resource_id": e.id, "third_resource_id": "0", "name": e.name, "type": "filter", "sub_type": "none", "path": e.path,
                "value": value, "visible": true, "platform": "all", "apply_target_type": 0, "source_platform": 1, "version": "", "adjust_params": []})),
            Layer::Effect => {
                let mut params = vec![];
                for (k, usual) in &e.settings {
                    let v = settings.get(k).map_or(Ok(*usual), |v| percent(k, *v))?;
                    params.push(json!({"name": k, "value": v, "default_value": usual, "left_value": 0.0, "right_value": 0.0, "is_linked": true, "element_id": "", "value_str": ""}));
                }
                ("video_effects", json!({"id": uid(), "effect_id": e.id, "resource_id": e.id, "name": e.name, "type": e.record, "sub_type": 0, "path": e.path, "value": value, "platform": "all",
                    "apply_target_type": 2, "source_platform": 1, "version": "", "item_effect_type": 0, "adjust_params": params, "time_range": null, "apply_time_range": null,
                    "render_index": 0, "track_render_index": 0, "common_keyframes": [], "enable_mask": true, "effect_mask": []}))
            }
            Layer::Sticker => ("stickers", json!({"id": uid(), "type": "sticker", "path": e.path, "sticker_id": e.id, "resource_id": e.id, "name": e.name, "platform": "all", "source_platform": 1,
                "check_flag": 1, "sub_type": 0, "global_alpha": 1.0, "cycle_setting": true, "sequence_type": false, "aigc_type": "none"})),
        };
        let seg = self.layer(list, m, at, duration, (kind == Layer::Sticker).then(clip))?;
        let usual = match kind {
            Layer::Filter => "Filters",
            Layer::Effect => "Effects",
            Layer::Sticker => "Stickers",
        };
        let t = self.track(kind.name(), track.unwrap_or(usual))?;
        self.insert(t, seg, alias, props).map(drop)
    }

    pub(super) fn add_adjustment(&mut self, at: f64, duration: f64, track: Option<&str>, color: &Color, alias: Option<&String>) -> Result<()> {
        let n = self.doc["config"]["adjust_max_index"].as_u64().unwrap_or(1);
        self.doc["config"]["adjust_max_index"] = json!(n + 1);
        let mut seg = self.layer("placeholders", json!({"id": uid(), "name": format!("Adjust{n}"), "type": "adjust", "material_resource_id": ""}), at, duration, None)?;
        seg["extra_material_refs"] = json!(color::apply(self.doc, &[], color)?);
        for k in ["enable_lut", "enable_adjust", "enable_hsl", "enable_color_curves", "enable_hsl_curves", "enable_color_wheels", "enable_adjust_mask"] {
            seg[k] = json!(true);
        }
        let t = self.track("adjust", track.unwrap_or("Adjustments"))?;
        self.insert(t, seg, alias, &Props::default()).map(drop)
    }

    fn layer(&mut self, list: &str, m: Value, at: f64, duration: f64, clip: Option<Value>) -> Result<Value> {
        let (from, to) = (self.snap(us(at)?), self.snap(us(at + duration)?));
        ensure!(to >= from + MIN_US, "that is on screen for less than a frame");
        let mat = self.add_material(list, m)?;
        Ok(json!({"id": "", "material_id": mat, "extra_material_refs": [], "target_timerange": {"start": from, "duration": to - from}, "source_timerange": null,
            "render_timerange": {"start": 0, "duration": 0}, "speed": 1.0, "volume": 1.0, "visible": true, "clip": clip, "uniform_scale": {"on": true, "value": 1.0},
            "common_keyframes": [], "keyframe_refs": [], "group_id": "", "template_id": "", "template_scene": "default"}))
    }

    /// Gives a text CapCut's ready-made look, or takes it off with "".
    pub(super) fn text_effect(&mut self, at: (usize, usize), name: &str) -> Result<()> {
        let e = if name.is_empty() { None } else { Some(self.pick("text_effect", name)?) };
        let mat = str_of(&self.seg(at)["material_id"]).to_owned();
        let m = self.doc["materials"]["texts"].as_array_mut().into_iter().flatten().find(|m| m["id"] == mat.as_str()).ok_or_else(|| anyhow!("the text's record is missing"))?;
        let mut c: Value = serde_json::from_str(str_of(&m["content"]))?;
        for s in c["styles"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
            match &e {
                Some(e) => s.insert("effectStyle".into(), json!({"id": e.id, "path": e.path})),
                None => s.remove("effectStyle"),
            };
        }
        m["content"] = json!(c.to_string());
        let new = e.map(|e| {
            json!({"id": uid(), "effect_id": e.id, "resource_id": e.id, "name": e.name, "type": "text_effect", "sub_type": "none", "path": e.path, "value": 1.0,
                "visible": true, "platform": "all", "apply_target_type": 0, "source_platform": 1, "version": "", "adjust_params": []})
        });
        self.wear(at, "effects", |m| m["type"] == "text_effect", new)
    }

    /// A combo animation that covers its whole clip keeps covering it when the clip becomes `len` long.
    pub(super) fn stretch_combo(&mut self, at: (usize, usize), len: u64) {
        let old = dur(self.seg(at));
        let refs = refs_of(self.seg(at));
        for m in self.doc["materials"]["material_animations"].as_array_mut().into_iter().flatten().filter(|m| refs.iter().any(|r| m["id"] == r.as_str())) {
            for a in m["animations"].as_array_mut().into_iter().flatten().filter(|a| a["type"] == "group" && a["duration"] == old) {
                a["duration"] = json!(len);
            }
        }
    }

    /// Keeps animations inside their clip: out-animations end with it, and none is longer than it.
    pub(super) fn settle_animations(&mut self) {
        let mut lens = HashMap::new();
        for s in self.tracks().iter().flat_map(|t| t["segments"].as_array().into_iter().flatten()) {
            for r in refs_of(s) {
                lens.insert(r, dur(s));
            }
        }
        for m in self.doc["materials"]["material_animations"].as_array_mut().into_iter().flatten() {
            let Some(&len) = lens.get(str_of(&m["id"])) else { continue };
            for a in m["animations"].as_array_mut().into_iter().flatten() {
                let d = a["duration"].as_u64().unwrap_or(0).min(len);
                a["duration"] = json!(d);
                if a["type"] == "out" {
                    a["start"] = json!(len - d);
                }
            }
        }
    }

    /// After a cut, the left piece keeps the in-animation and the right piece the out-animation.
    pub(super) fn split_animations(&mut self, at: (usize, usize), lost: &str) {
        let refs = refs_of(self.seg(at));
        for m in self.doc["materials"]["material_animations"].as_array_mut().into_iter().flatten().filter(|m| refs.iter().any(|r| m["id"] == r.as_str())) {
            if let Some(a) = m["animations"].as_array_mut() {
                a.retain(|a| a["type"] != lost);
            }
        }
    }
}

/// CapCut's word list: milliseconds from the start of the caption, with the gaps between words listed too.
fn timed(text: &str, len_ms: u64, given: &[(&str, f64, f64)]) -> Result<Value> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let times: Vec<(u64, u64)> = if given.is_empty() {
        let n = words.len() as u64;
        (0..n).map(|i| (len_ms * i / n, len_ms * (i + 1) / n)).collect()
    } else {
        ensure!(given.iter().map(|g| g.0.trim()).eq(words.iter().copied()), "`words` must be the same words as the caption \"{text}\", in order");
        let ms = |s: f64| ((s * 1000.0).round().max(0.0) as u64).min(len_ms);
        given.iter().map(|g| (ms(g.1), ms(g.2))).collect()
    };
    ensure!(times.iter().all(|t| t.0 <= t.1) && times.windows(2).all(|t| t[0].1 <= t[1].0), "the word times of \"{text}\" are out of order or overlap");
    let (mut a, mut z, mut t) = (vec![], vec![], vec![]);
    for (i, (word, (from, to))) in words.iter().zip(&times).enumerate() {
        if i > 0 {
            let gap = times[i - 1].1;
            a.push(gap);
            z.push(gap);
            t.push(" ");
        }
        a.push(*from);
        z.push(*to);
        t.push(word);
    }
    Ok(json!({"start_time": a, "end_time": z, "text": t}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn words_get_times() {
        use super::timed;
        let v = timed("two  words", 1000, &[]).unwrap();
        assert_eq!(v, serde_json::json!({"start_time": [0, 500, 500], "end_time": [500, 500, 1000], "text": ["two", " ", "words"]}));
        // Kept inside the caption, even if the voice runs past it.
        assert_eq!(timed("two words", 1000, &[("two", -0.01, 0.3), ("words", 0.4, 1.2)]).unwrap()["end_time"], serde_json::json!([300, 300, 1000]));
        assert!(timed("two words", 1000, &[("two", 0.0, 0.3)]).is_err());
        assert!(timed("two words", 1000, &[("two", 0.0, 0.5), ("words", 0.4, 0.9)]).is_err());
    }

    #[test]
    fn curve_time_matches_capcut() {
        // Measured by filming CapCut 10.2 playing a clip with numbered frames: the speed eases (smoothstep) over
        // time between two points, so playing for `curve_time` must use up exactly the whole clip.
        let p: [[f64; 2]; 4] = [[0.0, 1.0], [0.4, 5.0], [0.6, 0.5], [1.0, 0.5]];
        let mut used = 0.0;
        for w in p.windows(2) {
            let time = super::curve_time(w);
            let n = 10_000;
            for i in 0..n {
                let f = (f64::from(i) + 0.5) / f64::from(n);
                used += (w[0][1] + (w[1][1] - w[0][1]) * f * f * (3.0 - 2.0 * f)) * time / f64::from(n);
            }
        }
        assert!((used - 1.0).abs() < 1e-6);
    }
}
