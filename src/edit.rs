//! Timeline edits. Every list of edits is applied to a copy in memory; the project is only written if all of them work.

use crate::{
    color::{self, Color},
    draft::{self, uid},
    media::{self, Kind, Media},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

mod fx;
pub use fx::{BLURS, blend_name};
use fx::{Backdrop, ChromaKey, Crop, Layer, Mask, When};

/// CapCut treats a photo as a three-hour clip you can trim freely.
const PHOTO_US: u64 = 10_800_000_000;
const MIN_US: u64 = 33_000;

/// One change to the timeline. Times are in seconds. Clip ids come from read_timeline; a new item can be given an
/// `alias` so later edits in the same list can refer to it. Wherever an edit takes `ids`, "track:<name>" means everything on
/// that track.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    /// Change the frame size (for example 1080 x 1920 for vertical).
    SetCanvas { width: u32, height: u32 },
    /// Add a video or photo. On the main track clips sit end to end, so `at` picks the slot; leave it out to add at the end.
    AddClip {
        path: String,
        /// "main" (default) or the name of an overlay track, created if new.
        track: Option<String>,
        at: Option<f64>,
        /// Start and end inside the source file.
        source_in: Option<f64>,
        source_out: Option<f64>,
        /// Length on the timeline, for photos (default 3).
        duration: Option<f64>,
        #[serde(default)]
        props: Props,
        alias: Option<String>,
    },
    /// Add music, voice or a sound effect.
    AddAudio {
        path: String,
        track: Option<String>,
        at: f64,
        source_in: Option<f64>,
        source_out: Option<f64>,
        #[serde(default)]
        props: Props,
        alias: Option<String>,
    },
    /// Add one piece of text.
    AddText {
        text: String,
        at: f64,
        duration: f64,
        track: Option<String>,
        #[serde(default)]
        style: TextStyle,
        #[serde(default)]
        props: Props,
        alias: Option<String>,
    },
    /// Add many captions at once, all in the same style, on one track.
    AddCaptions {
        cues: Vec<Cue>,
        track: Option<String>,
        #[serde(default)]
        style: TextStyle,
        #[serde(default)]
        props: Props,
    },
    /// Take items off the timeline. On the main track, later clips move up to close the gap.
    Delete { ids: Vec<String> },
    /// Move an item to a new start time, or to another track of the same kind.
    Move { id: String, at: f64, track: Option<String> },
    /// Change which part of the source is used. Text and photos take `duration`.
    Trim { id: String, source_in: Option<f64>, source_out: Option<f64>, duration: Option<f64> },
    /// Cut an item in two at a timeline time. `alias` names the right-hand piece.
    Split { id: String, at: f64, alias: Option<String> },
    /// Swap the file under a clip and keep its place, length, moves and colour.
    ReplaceMedia { id: String, path: String, source_in: Option<f64> },
    /// Change place, size, rotation, opacity, volume, fades or speed.
    Set { ids: Vec<String>, props: Props },
    /// Change the words or the look of a text.
    SetText { id: String, text: Option<String>, style: Option<TextStyle> },
    /// Animate one property. Replaces that property's keyframes; an empty list removes them.
    Keyframes {
        id: String,
        /// x, y, scale, scale_x, scale_y, rotation, opacity, volume_db, any colour slider name, wheels_intensity, log_wheels_intensity, or
        /// hsl.<band>.<hue|saturation|brightness>, or mask_x, mask_y, mask_width, mask_height, mask_rotation, mask_feather, mask_round_corner.
        property: String,
        points: Vec<Point>,
    },
    /// Grade clips.
    Color { ids: Vec<String>, color: Color },
    /// Put a transition on the cut after this main-track clip. See list_effects for names.
    Transition { after: String, name: String, duration: f64 },
    /// Take off the transition after this clip.
    RemoveTransition { after: String },
    /// Put a CapCut animation on clips or text. Leave `name` out to take it off. Names come from list_effects: clip_in, clip_out,
    /// clip_combo, text_in, text_out, text_loop, text_caption.
    Animate { ids: Vec<String>, when: When, name: Option<String>, duration: Option<f64> },
    /// Show only part of a clip. Leave `mask` out to remove it.
    Mask { ids: Vec<String>, mask: Option<Mask> },
    /// Remove a green screen or other flat colour. Leave `key` out to undo it.
    ChromaKey { ids: Vec<String>, key: Option<ChromaKey> },
    /// Steady shaky footage: 1 least cropping, 2 recommended, 3 steadiest, 0 off.
    Stabilize { ids: Vec<String>, level: u8 },
    /// Cut the sides off the picture itself.
    Crop { ids: Vec<String>, crop: Crop },
    /// How an overlay mixes with what is under it: normal, screen, darken, lighten, overlay, hard_light, soft_light, linear_burn,
    /// color_burn, color_dodge or multiply.
    Blend { ids: Vec<String>, mode: String },
    /// Fill the empty part of the frame behind main-track clips.
    Background { ids: Vec<String>, background: Backdrop },
    /// Speed that changes through a clip. Points are [position, speed]: position 0 to 1 through the source, speed 0.1 to 10.
    SpeedCurve { id: String, points: Vec<[f64; 2]> },
    /// Put a filter, effect or sticker from CapCut's library on its own track. A filter or effect changes everything under it.
    AddLayer {
        kind: Layer,
        name: String,
        at: f64,
        duration: f64,
        track: Option<String>,
        /// 0 to 100 (default 100). Not for stickers.
        strength: Option<f64>,
        /// An effect's own sliders, 0 to 100. list_effects shows which it has.
        #[serde(default)]
        settings: BTreeMap<String, f64>,
        /// Place, size, rotation and opacity of a sticker.
        #[serde(default)]
        props: Props,
        alias: Option<String>,
    },
    /// A colour layer that grades everything under it for a stretch of time.
    AddAdjustment { at: f64, duration: f64, track: Option<String>, color: Color, alias: Option<String> },
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cue {
    pub text: String,
    pub start: f64,
    pub end: f64,
    /// Words in this caption to colour or resize.
    #[serde(default)]
    pub highlights: Vec<Highlight>,
    /// Every word as [word, start, end], on the same clock as `start`. Caption animations follow these times; without them the words
    /// are spread evenly.
    #[serde(default)]
    pub words: Vec<(String, f64, f64)>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Point {
    /// Seconds from the start of the clip on the timeline.
    pub at: f64,
    /// In the same units as the property has in `props` or `color`. It takes the place of the clip's own value.
    pub value: f64,
    /// How the move into this point runs: linear (default), ease (soft start and end), ease_in (soft start) or ease_out (soft end).
    #[serde(default)]
    pub ease: Ease,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    #[default]
    Linear,
    #[serde(rename = "ease")]
    Both,
    #[serde(rename = "ease_in")]
    In,
    #[serde(rename = "ease_out")]
    Out,
}

/// Only what you give changes.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct Props {
    /// Centre position: 0 is the middle, -1 the left edge, 1 the right edge.
    pub x: Option<f64>,
    /// Centre position: 0 is the middle, 1 the top edge, -1 the bottom edge.
    pub y: Option<f64>,
    /// 1 fits the picture inside the frame.
    pub scale: Option<f64>,
    /// Scale the picture so it covers the whole frame. Not with `scale`, and scale keyframes take its place.
    pub fill: bool,
    pub rotation: Option<f64>,
    /// 0 to 1.
    pub opacity: Option<f64>,
    pub flip_horizontal: Option<bool>,
    pub flip_vertical: Option<bool>,
    /// 0 is unchanged; -60 or lower is silent; at most 20.
    pub volume_db: Option<f64>,
    /// Seconds.
    pub fade_in: Option<f64>,
    pub fade_out: Option<f64>,
    /// 0.1 to 100. The same source plays in less or more time.
    pub speed: Option<f64>,
}

/// Only what you give changes. Colours are "#RRGGBB".
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct TextStyle {
    /// Full path to a .ttf or .otf file, or the name of a CapCut font. Leave out for CapCut's default.
    pub font: Option<String>,
    /// CapCut's size number (default 15; captions usually 6 to 10).
    pub size: Option<f64>,
    pub color: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    /// left, center or right.
    pub align: Option<String>,
    /// CapCut's "Character" number; 0 is normal.
    pub letter_spacing: Option<f64>,
    /// CapCut's "Line" number; 0 is normal.
    pub line_spacing: Option<f64>,
    /// How much of the frame's width a line may use, 0.1 to 1.
    pub max_width: Option<f64>,
    pub stroke: Option<Stroke>,
    pub background: Option<Background>,
    pub shadow: Option<Shadow>,
    /// A ready-made look from list_effects "text_effect". It replaces colour, stroke and shadow. "" takes it off.
    pub effect: Option<String>,
    /// Colour or resize some words. Every match in the text is changed.
    pub highlights: Vec<Highlight>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Stroke {
    pub color: String,
    /// 0 to 100, as in CapCut.
    pub width: f64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub color: String,
    /// 0 to 1.
    pub opacity: f64,
    /// Corner roundness, 0 to 1.
    #[serde(default)]
    pub radius: f64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Shadow {
    pub color: String,
    /// 0 to 1.
    pub opacity: f64,
    /// 0 to 1.
    pub blur: f64,
    /// CapCut's own number for it.
    pub distance: f64,
    /// Degrees.
    pub angle: f64,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Highlight {
    pub text: String,
    pub color: Option<String>,
    /// CapCut's size number, as in the text's own style.
    pub size: Option<f64>,
}

/// What an edit list did, for the reply.
#[derive(Default)]
pub struct Outcome {
    pub aliases: BTreeMap<String, String>,
    pub warnings: Vec<String>,
}

struct Ctx<'a> {
    doc: &'a mut Value,
    out: Outcome,
    probed: HashMap<String, Media>,
}

pub fn apply(doc: &mut Value, edits: &[Edit]) -> Result<Outcome> {
    ensure!(!edits.is_empty(), "no edits were given");
    let mut work = doc.clone();
    let mut cx = Ctx { doc: &mut work, out: Outcome::default(), probed: HashMap::new() };
    for (i, e) in edits.iter().enumerate() {
        cx.one(e).with_context(|| format!("edit {} of {} failed, so nothing was changed", i + 1, edits.len()))?;
        cx.settle()?;
    }
    let out = cx.out;
    validate(&work).context("the result would not be a valid project, so nothing was changed")?;
    *doc = work;
    Ok(out)
}

fn us(sec: f64) -> Result<u64> {
    ensure!(sec.is_finite() && (0.0..=86_400.0).contains(&sec), "{sec} is not a valid time in seconds");
    Ok((sec * 1e6).round() as u64)
}

pub fn str_of(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn start(s: &Value) -> u64 {
    s["target_timerange"]["start"].as_u64().unwrap_or(0)
}

fn dur(s: &Value) -> u64 {
    s["target_timerange"]["duration"].as_u64().unwrap_or(0)
}

fn speed(s: &Value) -> f64 {
    s["speed"].as_f64().filter(|v| *v > 0.0).unwrap_or(1.0)
}

pub fn refs_of(s: &Value) -> Vec<String> {
    s["extra_material_refs"].as_array().into_iter().flatten().filter_map(|r| r.as_str().map(str::to_owned)).collect()
}

/// Material list and record for an id.
pub fn material<'a>(doc: &'a Value, id: &str) -> Option<(&'a str, &'a Value)> {
    doc["materials"].as_object()?.iter().find_map(|(k, l)| l.as_array()?.iter().find(|m| m["id"] == id).map(|m| (k.as_str(), m)))
}

fn rgb(hex: &str) -> Result<[f64; 3]> {
    let h = hex.strip_prefix('#').filter(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(|| anyhow!("\"{hex}\" is not a colour like #FFCC00"))?;
    let part = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).map(|v| f64::from(v) / 255.0).map_err(|_| anyhow!("\"{hex}\" is not a colour like #FFCC00"));
    Ok([part(0)?, part(2)?, part(4)?])
}

fn linear(db: f64) -> Result<f64> {
    ensure!(db.is_finite() && db <= 20.0, "volume_db must be 20 or lower");
    Ok(if db <= -60.0 { 0.0 } else { 10f64.powf(db / 20.0) })
}

impl Ctx<'_> {
    fn fps(&self) -> f64 {
        self.doc["fps"].as_f64().filter(|f| *f > 0.0).unwrap_or(30.0)
    }

    /// CapCut's timeline sits on whole frames.
    fn snap(&self, t: u64) -> u64 {
        let f = self.fps();
        ((t as f64 * f / 1e6).round() * 1e6 / f).round() as u64
    }

    fn tracks(&self) -> &Vec<Value> {
        static EMPTY: Vec<Value> = Vec::new();
        self.doc["tracks"].as_array().unwrap_or(&EMPTY)
    }

    fn probe(&mut self, path: &str) -> Result<Media> {
        if let Some(m) = self.probed.get(path) {
            return Ok(m.clone());
        }
        let m = media::probe(path)?;
        self.probed.insert(path.to_owned(), m.clone());
        Ok(m)
    }

    /// Accepts an alias, a full id, or the short id read_timeline shows.
    fn find(&self, id: &str) -> Result<(usize, usize)> {
        let id = self.out.aliases.get(id).map_or(id, String::as_str);
        ensure!(id.len() >= 6, "\"{id}\" is not a clip id or alias");
        let want = id.to_ascii_uppercase();
        let mut hit = None;
        for (t, tr) in self.tracks().iter().enumerate() {
            for (s, seg) in tr["segments"].as_array().into_iter().flatten().enumerate() {
                if str_of(&seg["id"]).to_ascii_uppercase().starts_with(&want) {
                    ensure!(hit.is_none(), "\"{id}\" matches more than one clip; use the full id");
                    hit = Some((t, s));
                }
            }
        }
        hit.ok_or_else(|| anyhow!("there is no clip \"{id}\" on this timeline"))
    }

    /// Full ids for a list that may hold aliases, short ids and "track:<name>".
    fn many(&self, ids: &[String]) -> Result<Vec<String>> {
        ensure!(!ids.is_empty(), "no ids were given");
        let mut out = vec![];
        for id in ids {
            if let Some(name) = id.strip_prefix("track:") {
                ensure!(!name.is_empty(), "that track has no name; list its clips' ids instead");
                let t = if name == "main" { self.tracks().iter().find(|t| t["type"] == "video") } else { self.tracks().iter().find(|t| t["name"] == name) };
                let t = t.ok_or_else(|| anyhow!("there is no track \"{name}\""))?;
                out.extend(t["segments"].as_array().into_iter().flatten().map(|s| str_of(&s["id"]).to_owned()));
            } else {
                let (t, s) = self.find(id)?;
                out.push(str_of(&self.tracks()[t]["segments"][s]["id"]).to_owned());
            }
        }
        Ok(out)
    }

    fn seg(&mut self, at: (usize, usize)) -> &mut Value {
        &mut self.doc["tracks"][at.0]["segments"][at.1]
    }

    fn is_main(&self, t: usize) -> bool {
        self.tracks().iter().position(|x| x["type"] == "video") == Some(t)
    }

    /// Finds a track by name or makes it. "main" is the first video track.
    fn track(&mut self, kind: &str, name: &str) -> Result<usize> {
        ensure!(!name.trim().is_empty(), "a track needs a name");
        if kind == "video" && name == "main" {
            if let Some(t) = self.tracks().iter().position(|x| x["type"] == "video") {
                return Ok(t);
            }
        } else if let Some(t) = self.tracks().iter().position(|x| x["name"] == name) {
            ensure!(self.tracks()[t]["type"] == kind, "track \"{name}\" holds {}, not {kind}", str_of(&self.tracks()[t]["type"]));
            return Ok(t);
        }
        ensure!(kind == "video" || name != "main", "the main track only holds video and photos; give this track another name");
        let overlay = kind == "video" && name != "main";
        ensure!(!overlay || self.tracks().iter().any(|x| x["type"] == "video"), "add a clip to the main track before using an overlay track");
        let new = json!({"id": uid(), "type": kind, "segments": [], "flag": if overlay { 2 } else { 0 }, "attribute": 0,
            "name": if name == "main" { "" } else { name }, "is_default_name": name == "main"});
        // Drawing order: videos from the bottom up, then everything else in the order it was added.
        let at = if kind == "video" { self.tracks().iter().rposition(|x| x["type"] == "video").map_or(0, |i| i + 1) } else { self.tracks().len() };
        self.doc["tracks"].as_array_mut().ok_or_else(|| anyhow!("the project has no track list"))?.insert(at, new);
        Ok(at)
    }

    fn add_material(&mut self, list: &str, m: Value) -> Result<String> {
        let id = str_of(&m["id"]).to_owned();
        if self.doc["materials"][list].is_null() {
            self.doc["materials"][list] = json!([]);
        }
        self.doc["materials"][list].as_array_mut().ok_or_else(|| anyhow!("the project's {list} list is damaged"))?.push(m);
        Ok(id)
    }

    /// The small records CapCut attaches to every clip.
    fn companions(&mut self, audio: bool) -> Result<Vec<String>> {
        let mut out = vec![
            self.add_material("speeds", json!({"id": uid(), "type": "speed", "mode": 0, "speed": 1.0, "curve_speed": null}))?,
            self.add_material("placeholder_infos", json!({"id": uid(), "type": "placeholder_info", "meta_type": "none"}))?,
        ];
        if !audio {
            out.push(self.add_material("canvases", json!({"id": uid(), "type": "canvas_color", "color": "", "blur": 0.0}))?);
        }
        out.push(self.add_material("sound_channel_mappings", json!({"id": uid(), "type": "none", "audio_channel_mapping": 0, "is_config_open": false}))?);
        if !audio {
            out.push(self.add_material("material_colors", json!({"id": uid(), "is_color_clip": false, "is_gradient": false}))?);
        }
        out.push(self.add_material("vocal_separations", json!({"id": uid(), "type": "vocal_separation", "choice": 0}))?);
        Ok(out)
    }

    fn add_media(&mut self, m: &Media) -> Result<String> {
        if m.kind == Kind::Audio {
            return self.add_material(
                "audios",
                json!({"id": uid(), "type": "extract_music", "path": m.path, "name": m.name, "duration": m.duration_us, "category_name": "local", "check_flag": 1, "source_platform": 0}),
            );
        }
        let (kind, length) = if m.kind == Kind::Photo { ("photo", PHOTO_US) } else { ("video", m.duration_us) };
        self.add_material(
            "videos",
            json!({"id": uid(), "type": kind, "path": m.path, "material_name": m.name, "width": m.width, "height": m.height, "duration": length,
                "has_audio": m.has_audio, "category_name": "local", "crop_ratio": "free", "crop_scale": 1.0,
                "crop": {"upper_left_x": 0.0, "upper_left_y": 0.0, "upper_right_x": 1.0, "upper_right_y": 0.0, "lower_left_x": 0.0, "lower_left_y": 1.0, "lower_right_x": 1.0, "lower_right_y": 1.0},
                "check_flag": 62_978_047, "source": 0, "source_platform": 0}),
        )
    }

    fn insert(&mut self, t: usize, mut seg: Value, alias: Option<&String>, props: &Props) -> Result<String> {
        let id = uid();
        seg["id"] = json!(id);
        if let Some(a) = alias {
            ensure!(self.out.aliases.insert(a.clone(), id.clone()).is_none(), "the alias \"{a}\" is used twice");
        }
        let segs = self.doc["tracks"][t]["segments"].as_array_mut().ok_or_else(|| anyhow!("that track is damaged"))?;
        // On the main track a clip dropped at another clip's start goes in front of it.
        let i = segs.iter().position(|s| start(s) >= start(&seg)).unwrap_or(segs.len());
        segs.insert(i, seg);
        self.props(&id, props)?;
        Ok(id)
    }

    fn one(&mut self, e: &Edit) -> Result<()> {
        match e {
            Edit::SetCanvas { width, height } => {
                ensure!((16..=8192).contains(width) && (16..=8192).contains(height), "width and height must be 16 to 8192");
                self.doc["canvas_config"]["width"] = json!(width);
                self.doc["canvas_config"]["height"] = json!(height);
                self.doc["canvas_config"]["ratio"] = json!(draft::ratio(*width, *height));
            }
            Edit::AddClip { path, track, at, source_in, source_out, duration, props, alias } => {
                let m = self.probe(path)?;
                ensure!(m.kind != Kind::Audio, "{path} has no picture; use add_audio");
                let t = self.track("video", track.as_deref().unwrap_or("main"))?;
                let end = self.doc["tracks"][t]["segments"].as_array().into_iter().flatten().map(|s| start(s) + dur(s)).max().unwrap_or(0);
                ensure!(at.is_some() || self.is_main(t), "say where an overlay clip goes with `at`");
                let at = at.map_or(Ok(end), us)?;
                let (from, len) = self.source_range(&m, *source_in, *source_out, *duration)?;
                let mat = self.add_media(&m)?;
                let refs = self.companions(false)?;
                let seg = json!({"id": "", "material_id": mat, "extra_material_refs": refs,
                    "target_timerange": {"start": self.snap(at), "duration": len}, "source_timerange": {"start": from, "duration": len},
                    "render_timerange": {"start": 0, "duration": 0}, "speed": 1.0, "volume": 1.0, "last_nonzero_volume": 1.0, "visible": true, "reverse": false,
                    "clip": clip(), "uniform_scale": {"on": true, "value": 1.0}, "common_keyframes": [], "keyframe_refs": [],
                    "enable_adjust": true, "enable_lut": true, "enable_hsl": true, "enable_color_curves": true, "enable_hsl_curves": true, "enable_color_wheels": true,
                    "group_id": "", "template_id": "", "template_scene": "default"});
                self.insert(t, seg, alias.as_ref(), props)?;
            }
            Edit::AddAudio { path, track, at, source_in, source_out, props, alias } => {
                let mut m = self.probe(path)?;
                ensure!(m.has_audio, "{path} has no sound");
                m.kind = Kind::Audio;
                m.duration_us = m.audio_us;
                let t = self.track("audio", track.as_deref().unwrap_or("Audio"))?;
                let (from, len) = self.source_range(&m, *source_in, *source_out, None)?;
                let mat = self.add_media(&m)?;
                let refs = self.companions(true)?;
                let seg = json!({"id": "", "material_id": mat, "extra_material_refs": refs,
                    "target_timerange": {"start": self.snap(us(*at)?), "duration": len}, "source_timerange": {"start": from, "duration": len},
                    "render_timerange": {"start": 0, "duration": 0}, "speed": 1.0, "volume": 1.0, "last_nonzero_volume": 1.0, "visible": true, "reverse": false,
                    "clip": null, "uniform_scale": null, "common_keyframes": [], "keyframe_refs": [], "group_id": "", "template_id": "", "template_scene": "default"});
                self.insert(t, seg, alias.as_ref(), props)?;
            }
            Edit::AddText { text, at, duration, track, style, props, alias } => {
                let t = self.track("text", track.as_deref().unwrap_or("Text"))?;
                self.add_text(t, text, (us(*at)?, us(*at + *duration)?), style, props, alias.as_ref())?;
            }
            Edit::AddCaptions { cues, track, style, props } => {
                ensure!(!cues.is_empty(), "no captions were given");
                ensure!(style.highlights.is_empty(), "put highlights on each caption, not in the shared style");
                let t = self.track("text", track.as_deref().unwrap_or("Captions"))?;
                for c in cues {
                    ensure!(c.end > c.start, "caption \"{}\" ends before it starts", c.text);
                    let style = TextStyle { highlights: c.highlights.clone(), ..style.clone() };
                    let id = self.add_text(t, &c.text, (us(c.start)?, us(c.end)?), &style, props, None)?;
                    if !c.words.is_empty() {
                        let at = self.find(&id)?;
                        let begin = start(self.seg(at)) as f64 / 1e6;
                        let words: Vec<_> = c.words.iter().map(|(w, a, z)| (w.as_str(), a - begin, z - begin)).collect();
                        self.word_times(at, &words)?;
                    }
                }
            }
            Edit::Delete { ids } => {
                for id in &self.many(ids)? {
                    let (t, s) = self.find(id)?;
                    self.doc["tracks"][t]["segments"].as_array_mut().ok_or_else(|| anyhow!("that track is damaged"))?.remove(s);
                }
            }
            Edit::Move { id, at, track } => {
                let (t, s) = self.find(id)?;
                let at = self.snap(us(*at)?);
                let to = match track {
                    Some(name) => {
                        let kind = str_of(&self.tracks()[t]["type"]).to_owned();
                        let id = str_of(&self.seg((t, s))["id"]).to_owned();
                        let to = self.track(&kind, name)?;
                        // Making a track can shift the others along.
                        let (t, s) = self.find(&id)?;
                        (t, s, to)
                    }
                    None => (t, s, t),
                };
                let mut seg = self.doc["tracks"][to.0]["segments"].as_array_mut().ok_or_else(|| anyhow!("that track is damaged"))?.remove(to.1);
                seg["target_timerange"]["start"] = json!(at);
                let segs = self.doc["tracks"][to.2]["segments"].as_array_mut().ok_or_else(|| anyhow!("that track is damaged"))?;
                let i = segs.iter().position(|x| start(x) >= at).unwrap_or(segs.len());
                segs.insert(i, seg);
            }
            Edit::Trim { id, source_in, source_out, duration } => self.trim(id, *source_in, *source_out, *duration)?,
            Edit::Split { id, at, alias } => self.split(id, *at, alias.as_ref())?,
            Edit::ReplaceMedia { id, path, source_in } => {
                let at = self.find(id)?;
                let mut m = self.probe(path)?;
                let kind = str_of(&self.tracks()[at.0]["type"]).to_owned();
                ensure!((kind == "video" && m.kind != Kind::Audio) || (kind == "audio" && m.has_audio), "{path} can't go on a {kind} track");
                if kind == "audio" {
                    m.kind = Kind::Audio;
                    m.duration_us = m.audio_us;
                }
                let photo = m.kind == Kind::Photo;
                ensure!(!photo || source_in.is_none(), "a photo has no source times");
                let old = self.seg(at).clone();
                // A photo has no speed, so it needs only the time it is on screen.
                let need = if photo { dur(&old) } else { old["source_timerange"]["duration"].as_u64().unwrap_or(0) };
                let from = source_in.map_or(Ok(0), us)?;
                let have = if m.kind == Kind::Photo { PHOTO_US } else { m.duration_us };
                ensure!(from + need <= have + MIN_US, "{} is too short: this clip needs {:.2}s from {:.2}s", m.name, need as f64 / 1e6, from as f64 / 1e6);
                let old_from = old["source_timerange"]["start"].as_u64().unwrap_or(0);
                let slower = if photo { speed(&old) } else { 1.0 };
                if photo {
                    self.constant_speed(at, 1.0);
                    self.seg(at)["source_timerange"]["duration"] = json!(need);
                }
                let old_id = str_of(&self.seg(at)["material_id"]).to_owned();
                let old = material(self.doc, &old_id).map(|m| m.1.clone()).unwrap_or_default();
                let mat = self.add_media(&m)?;
                if let Some(new) = self.doc["materials"]["videos"].as_array_mut().and_then(|v| v.last_mut()).filter(|_| kind == "video") {
                    for k in ["crop", "crop_ratio", "crop_scale"].into_iter().filter(|k| !old[*k].is_null()) {
                        new[k] = old[k].clone();
                    }
                    if old["stable"]["stable_level"].as_u64().unwrap_or(0) > 0 && m.kind == Kind::Video {
                        new["stable"] = json!({"stable_level": old["stable"]["stable_level"], "matrix_path": "", "time_range": {"start": 0, "duration": 0}});
                    }
                }
                let from = from.min(have.saturating_sub(need));
                let seg = self.seg(at);
                seg["material_id"] = json!(mat);
                seg["source_timerange"]["start"] = json!(from);
                // Keyframes are timed against the source file, so carry them along.
                for p in seg["common_keyframes"].as_array_mut().into_iter().flatten().flat_map(|g| g["keyframe_list"].as_array_mut().into_iter().flatten()) {
                    let t = (p["time_offset"].as_i64().unwrap_or(0) - old_from as i64) as f64 / slower;
                    p["time_offset"] = json!(t.round() as i64 + from as i64);
                }
            }
            Edit::Set { ids, props } => {
                for id in &self.many(ids)? {
                    self.props(id, props)?;
                }
            }
            Edit::SetText { id, text, style } => {
                let at = self.find(id)?;
                ensure!(self.tracks()[at.0]["type"] == "text", "that item is not text");
                let mat = str_of(&self.seg(at)["material_id"]).to_owned();
                let old = material(self.doc, &mat).ok_or_else(|| anyhow!("the text's record is missing"))?.1.clone();
                let style = style.as_ref().map(|s| self.font(s)).transpose()?;
                let said: Value = serde_json::from_str(str_of(&old["content"])).unwrap_or_default();
                let reworded = text.as_deref().is_some_and(|t| t != str_of(&said["text"]));
                let new = restyle(old, text.as_deref(), style.as_ref())?;
                let slot = self.doc["materials"]["texts"].as_array_mut().into_iter().flatten().find(|m| m["id"] == mat.as_str());
                *slot.ok_or_else(|| anyhow!("the text's record is missing"))? = new;
                if reworded && self.has_word_times(at) {
                    self.word_times(at, &[])?;
                    self.warn("The words changed, so their times are now spread evenly. Add the caption again with `words` to match the voice.");
                }
                if let Some(e) = style.and_then(|s| s.effect) {
                    self.text_effect(at, &e)?;
                }
            }
            Edit::Keyframes { id, property, points } => self.keyframes(id, property, points)?,
            Edit::Color { ids, color } => {
                for id in &self.many(ids)? {
                    let at = self.find(id)?;
                    ensure!(self.tracks()[at.0]["type"] == "video" || self.tracks()[at.0]["type"] == "adjust", "colour goes on video, photos and adjustment layers");
                    let refs = refs_of(self.seg(at));
                    let refs = color::apply(self.doc, &refs, color)?;
                    let seg = self.seg(at);
                    if let Some(g) = seg["common_keyframes"].as_array_mut().filter(|_| color.reset) {
                        g.retain(|g| !color::is_color_keyframe(str_of(&g["property_type"])));
                    }
                    seg["extra_material_refs"] = json!(refs);
                    for k in ["enable_adjust", "enable_hsl", "enable_color_curves", "enable_color_wheels"] {
                        seg[k] = json!(true);
                    }
                }
                check_wheels(color)?;
            }
            Edit::Transition { after, name, duration } => self.transition(after, name, *duration)?,
            Edit::RemoveTransition { after } => {
                let at = self.find(after)?;
                ensure!(self.drop_transition(at), "there is no transition after that clip");
            }
            Edit::Animate { ids, when, name, duration } => self.each(ids, |c, id| c.animate(id, *when, name.as_deref(), *duration))?,
            Edit::Mask { ids, mask } => self.each(ids, |c, id| c.mask(id, mask.as_ref()))?,
            Edit::ChromaKey { ids, key } => self.each(ids, |c, id| c.chroma_key(id, key.as_ref()))?,
            Edit::Stabilize { ids, level } => self.each(ids, |c, id| c.stabilize(id, *level))?,
            Edit::Crop { ids, crop } => self.each(ids, |c, id| c.crop(id, *crop))?,
            Edit::Blend { ids, mode } => self.each(ids, |c, id| c.blend(id, mode))?,
            Edit::Background { ids, background } => self.each(ids, |c, id| c.backdrop(id, background))?,
            Edit::SpeedCurve { id, points } => self.speed_curve(id, points)?,
            Edit::AddLayer { kind, name, at, duration, track, strength, settings, props, alias } => {
                self.add_layer(*kind, name, *at, *duration, track.as_deref(), *strength, settings, props, alias.as_ref())?;
            }
            Edit::AddAdjustment { at, duration, track, color, alias } => {
                self.add_adjustment(*at, *duration, track.as_deref(), color, alias.as_ref())?;
                check_wheels(color)?;
            }
        }
        Ok(())
    }

    fn each(&mut self, ids: &[String], mut f: impl FnMut(&mut Self, &str) -> Result<()>) -> Result<()> {
        for id in &self.many(ids)? {
            f(self, id)?;
        }
        Ok(())
    }

    /// Turns a CapCut font name into its file.
    fn font(&mut self, st: &TextStyle) -> Result<TextStyle> {
        let mut st = st.clone();
        if let Some(name) = st.font.as_deref().filter(|f| !std::path::Path::new(f).is_absolute()) {
            let e = crate::effects::find("font", name)?;
            ensure!(e.ready, "the font \"{}\" isn't downloaded yet. In CapCut, pick it once in a text's font list, then try again", e.name);
            if e.pro {
                crate::plan::need_pro(&format!("The font \"{}\"", e.name))?;
            }
            let file = std::fs::read_dir(&e.path)?.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf") || x.eq_ignore_ascii_case("otf")));
            st.font = Some(file.ok_or_else(|| anyhow!("CapCut's font \"{}\" has no font file", e.name))?.to_string_lossy().into_owned());
        }
        Ok(st)
    }

    fn warn(&mut self, w: &str) {
        if !self.out.warnings.iter().any(|x| x == w) {
            self.out.warnings.push(w.to_owned());
        }
    }

    fn source_range(&self, m: &Media, a: Option<f64>, b: Option<f64>, duration: Option<f64>) -> Result<(u64, u64)> {
        let from = a.map_or(Ok(0), us)?;
        if m.kind == Kind::Photo {
            ensure!(a.is_none() && b.is_none(), "a photo has no source times; use duration");
            let len = self.snap(us(duration.unwrap_or(3.0))?);
            ensure!(len >= MIN_US, "that is shorter than one frame");
            return Ok((0, len));
        }
        ensure!(duration.is_none(), "use source_in and source_out for {}; duration is for photos", m.name);
        let to = b.map_or(Ok(m.duration_us), us)?;
        // Allow a rounding error of one frame past the end.
        ensure!(to <= m.duration_us + MIN_US, "{} is only {:.2}s long", m.name, m.duration_us as f64 / 1e6);
        let to = to.min(m.duration_us);
        ensure!(to > from + MIN_US, "source_out must be after source_in");
        let mut len = self.snap(to - from);
        while from + len > m.duration_us {
            len = self.snap(len.saturating_sub((1e6 / self.fps()) as u64));
        }
        ensure!(len >= MIN_US, "that piece of {} is shorter than one frame", m.name);
        Ok((from, len))
    }

    fn add_text(&mut self, t: usize, text: &str, (from, to): (u64, u64), style: &TextStyle, props: &Props, alias: Option<&String>) -> Result<String> {
        ensure!(!text.trim().is_empty(), "text can't be empty");
        let (from, to) = (self.snap(from), self.snap(to));
        ensure!(to >= from + MIN_US, "\"{text}\" is on screen for less than a frame");
        let base = json!({"id": uid(), "type": "text", "content": "", "alignment": 1, "font_size": 15.0, "text_color": "#FFFFFF", "text_alpha": 1.0,
            "line_max_width": 0.82, "force_apply_line_max_width": true, "check_flag": 7, "line_spacing": 0.02, "letter_spacing": 0.0});
        let style = self.font(style)?;
        let mat = restyle(base, Some(text), Some(&style))?;
        let mat = self.add_material("texts", mat)?;
        let seg = json!({"id": "", "material_id": mat, "extra_material_refs": [], "target_timerange": {"start": from, "duration": to - from}, "source_timerange": null,
            "render_timerange": {"start": 0, "duration": 0}, "speed": 1.0, "volume": 1.0, "visible": true, "clip": clip(), "uniform_scale": {"on": true, "value": 1.0},
            "common_keyframes": [], "keyframe_refs": [], "group_id": "", "template_id": "", "template_scene": "default"});
        let id = self.insert(t, seg, alias, props)?;
        if let Some(e) = &style.effect {
            let at = self.find(&id)?;
            self.text_effect(at, e)?;
        }
        Ok(id)
    }

    fn trim(&mut self, id: &str, a: Option<f64>, b: Option<f64>, duration: Option<f64>) -> Result<()> {
        let at = self.find(id)?;
        let seg = self.seg(at).clone();
        let mat = material(self.doc, str_of(&seg["material_id"])).map(|m| m.1.clone()).unwrap_or_default();
        if seg["source_timerange"].is_null() || mat["type"] == "photo" {
            ensure!(a.is_none() && b.is_none(), "this item has no source times; use duration");
            let len = self.snap(us(duration.ok_or_else(|| anyhow!("give the new duration"))?)?);
            ensure!(len >= MIN_US, "that is shorter than one frame");
            self.stretch_combo(at, len);
            let seg = self.seg(at);
            seg["target_timerange"]["duration"] = json!(len);
            if !seg["source_timerange"].is_null() {
                seg["source_timerange"]["duration"] = json!(len);
            }
            return Ok(());
        }
        ensure!(duration.is_none(), "use source_in and source_out to trim this clip");
        ensure!(a.is_some() || b.is_some(), "give source_in, source_out or both");
        let old = (seg["source_timerange"]["start"].as_u64().unwrap_or(0), seg["source_timerange"]["duration"].as_u64().unwrap_or(0));
        let from = a.map_or(Ok(old.0), us)?;
        let to = b.map_or(Ok(old.0 + old.1), us)?;
        let have = mat["duration"].as_u64().unwrap_or(0);
        ensure!(to <= have + MIN_US, "the source is only {:.2}s long", have as f64 / 1e6);
        let to = to.min(have);
        ensure!(to > from + MIN_US, "source_out must be after source_in");
        self.set_length(at, from, to - from, speed(&seg))
    }

    fn constant_speed(&mut self, at: (usize, usize), sp: f64) {
        let seg = self.seg(at);
        seg["speed"] = json!(sp);
        let refs = refs_of(seg);
        for m in self.doc["materials"]["speeds"].as_array_mut().into_iter().flatten().filter(|m| refs.iter().any(|r| m["id"] == r.as_str())) {
            m["mode"] = json!(0);
            m["speed"] = json!(sp);
            m["curve_speed"] = Value::Null;
        }
    }

    /// Sets the source piece and speed; the timeline length follows, on whole frames.
    fn set_length(&mut self, at: (usize, usize), from: u64, source: u64, sp: f64) -> Result<()> {
        ensure!(source as f64 / sp >= MIN_US as f64, "at {sp}x that clip would be shorter than one frame");
        let mut len = self.snap((source as f64 / sp) as u64);
        if len as f64 * sp > source as f64 + 1.0 {
            len = self.snap(len.saturating_sub((1e6 / self.fps()) as u64));
        }
        ensure!(len > 0, "at {sp}x that clip would be shorter than one frame");
        self.stretch_combo(at, len);
        let seg = self.seg(at);
        seg["target_timerange"]["duration"] = json!(len);
        seg["source_timerange"] = json!({"start": from, "duration": (len as f64 * sp).round() as u64});
        Ok(())
    }

    fn split(&mut self, id: &str, at: f64, alias: Option<&String>) -> Result<()> {
        let pos = self.find(id)?;
        let cut = self.snap(us(at)?);
        let left = self.seg(pos).clone();
        ensure!(!self.curved(&left), "that clip has a speed curve, so it can't be split here; set a constant speed first");
        ensure!(cut >= start(&left) + MIN_US && cut + MIN_US <= start(&left) + dur(&left), "{at}s is not inside that clip");
        let first = cut - start(&left);
        let keyed = left["common_keyframes"].as_array().is_some_and(|k| !k.is_empty());
        ensure!(!keyed || !left["source_timerange"].is_null(), "that item has keyframes and no source file, so splitting it would change its animation; remove them first");
        let mut right = left.clone();
        // Each half needs its own copy of its records, or changing one would change both.
        right["extra_material_refs"] = json!(self.copy_refs(&refs_of(&left), true)?);
        if left["source_timerange"].is_null() {
            right["material_id"] = json!(self.copy_refs(&[str_of(&left["material_id"]).to_owned()], true)?.pop().ok_or_else(|| anyhow!("that item's record is missing"))?);
        }
        let id = uid();
        right["id"] = json!(id);
        right["target_timerange"] = json!({"start": cut, "duration": dur(&left) - first});
        let used = (first as f64 * speed(&left)).round() as u64;
        for g in right["common_keyframes"].as_array_mut().into_iter().flatten() {
            g["id"] = json!(uid());
            for p in g["keyframe_list"].as_array_mut().into_iter().flatten() {
                p["id"] = json!(uid());
            }
        }
        if !left["source_timerange"].is_null() {
            let (from, len) = (left["source_timerange"]["start"].as_u64().unwrap_or(0), left["source_timerange"]["duration"].as_u64().unwrap_or(0));
            right["source_timerange"] = json!({"start": from + used, "duration": len.saturating_sub(used)});
        }
        // The transition and the fade-out belong to the end of the clip, so the left half gives them up.
        self.drop_transition(pos);
        let seg = self.seg(pos);
        seg["target_timerange"]["duration"] = json!(first);
        if !left["source_timerange"].is_null() {
            seg["source_timerange"]["duration"] = json!(used);
        }
        let (left_id, right_id) = (str_of(&left["id"]).to_owned(), id.clone());
        self.doc["tracks"][pos.0]["segments"].as_array_mut().ok_or_else(|| anyhow!("that track is damaged"))?.insert(pos.1 + 1, right);
        for (id, key, lost) in [(left_id, "fade_out_duration", "out"), (right_id, "fade_in_duration", "in")] {
            let at = self.find(&id)?;
            // Both halves show the whole caption, so the old times fit neither.
            if self.has_word_times(at) {
                self.word_times(at, &[])?;
            }
            self.split_animations(at, lost);
            let refs = refs_of(self.seg(at));
            for f in self.doc["materials"]["audio_fades"].as_array_mut().into_iter().flatten().filter(|m| refs.iter().any(|r| m["id"] == r.as_str())) {
                f[key] = json!(0);
            }
        }
        if let Some(a) = alias {
            ensure!(self.out.aliases.insert(a.clone(), id).is_none(), "the alias \"{a}\" is used twice");
        }
        Ok(())
    }

    fn curved(&self, seg: &Value) -> bool {
        refs_of(seg).iter().filter_map(|r| material(self.doc, r)).any(|m| m.0 == "speeds" && m.1["mode"] == 1)
    }

    fn copy_refs(&mut self, refs: &[String], transitions: bool) -> Result<Vec<String>> {
        let mut out = vec![];
        for r in refs {
            let Some((list, m)) = material(self.doc, r).map(|(l, m)| (l.to_owned(), m.clone())) else { continue };
            if list == "transitions" && !transitions {
                continue;
            }
            let mut m = m;
            m["id"] = json!(uid());
            out.push(self.add_material(&list, m)?);
        }
        Ok(out)
    }

    fn props(&mut self, id: &str, p: &Props) -> Result<()> {
        let at = self.find(id)?;
        let kind = str_of(&self.tracks()[at.0]["type"]).to_owned();
        let picture = [p.x, p.y, p.scale, p.rotation, p.opacity].iter().any(Option::is_some) || p.fill || p.flip_horizontal.is_some() || p.flip_vertical.is_some();
        let timed = matches!(kind.as_str(), "video" | "audio");
        ensure!(!picture || matches!(kind.as_str(), "video" | "text" | "sticker"), "position, scale, rotation, opacity and flip don't apply to {kind}");
        ensure!(timed || (p.volume_db.is_none() && p.speed.is_none() && p.fade_in.is_none() && p.fade_out.is_none() && !p.fill), "volume, speed, fades and fill don't apply to {kind}");
        ensure!(!(p.fill && p.scale.is_some()), "use fill or scale, not both");
        for v in [p.x, p.y].into_iter().flatten() {
            ensure!((-10.0..=10.0).contains(&v), "x and y must be -10 to 10");
        }
        let mut scale = p.scale;
        if p.fill {
            let m = material(self.doc, str_of(&self.doc["tracks"][at.0]["segments"][at.1]["material_id"])).map(|m| m.1.clone()).unwrap_or_default();
            let f = |v: &Value| v.as_f64().filter(|x| *x > 0.0).ok_or_else(|| anyhow!("that clip's size is unknown"));
            // What is left of the picture after cropping.
            let side = |a: &str, b: &str| m["crop"][a].as_f64().zip(m["crop"][b].as_f64()).map_or(1.0, |(a, b)| b - a);
            let (pw, ph) = (f(&m["width"])? * side("upper_left_x", "upper_right_x"), f(&m["height"])? * side("upper_left_y", "lower_left_y"));
            let (w, h) = (f(&self.doc["canvas_config"]["width"])? / pw, f(&self.doc["canvas_config"]["height"])? / ph);
            scale = Some(w.max(h) / w.min(h));
        }
        let mut ignored = vec![];
        let seg = self.seg(at);
        if let Some(v) = p.x {
            seg["clip"]["transform"]["x"] = json!(v);
        }
        if let Some(v) = p.y {
            seg["clip"]["transform"]["y"] = json!(v);
        }
        if let Some(v) = scale {
            ensure!((0.01..=100.0).contains(&v), "scale must be 0.01 to 100");
            seg["clip"]["scale"] = json!({"x": v, "y": v});
            // Height that has keyframes of its own only plays while this is off.
            let own_height = seg["common_keyframes"].as_array().into_iter().flatten().any(|g| g["property_type"] == "KFTypeScaleY");
            seg["uniform_scale"] = json!({"on": !own_height, "value": 1.0});
        }
        if let Some(v) = p.rotation {
            ensure!(v.is_finite(), "rotation must be a number");
            seg["clip"]["rotation"] = json!(v);
        }
        if let Some(v) = p.opacity {
            ensure!((0.0..=1.0).contains(&v), "opacity must be 0 to 1");
            seg["clip"]["alpha"] = json!(v);
        }
        if let Some(v) = p.flip_horizontal {
            seg["clip"]["flip"]["horizontal"] = json!(v);
        }
        if let Some(v) = p.flip_vertical {
            seg["clip"]["flip"]["vertical"] = json!(v);
        }
        for (name, ty, v) in [("x", "KFTypePositionX", p.x), ("y", "KFTypePositionY", p.y), ("scale", "KFTypeScaleX", scale), ("scale", "KFTypeScaleY", scale), ("rotation", "KFTypeRotation", p.rotation),
            ("opacity", "KFTypeAlpha", p.opacity), ("volume_db", "KFTypeVolume", p.volume_db.map(linear).transpose()?)] {
            let Some(v) = v else { continue };
            for g in seg["common_keyframes"].as_array_mut().into_iter().flatten().filter(|g| g["property_type"] == ty) {
                if is_flat(g) {
                    // A held value, not a move, so change what is held.
                    g["keyframe_list"].as_array_mut().into_iter().flatten().for_each(|p| p["values"] = json!([v]));
                } else if !ignored.contains(&name) {
                    ignored.push(name);
                }
            }
        }
        if let Some(db) = p.volume_db {
            let v = linear(db)?;
            seg["volume"] = json!(v);
            if v > 0.0 {
                seg["last_nonzero_volume"] = json!(v);
            }
        }
        if let Some(sp) = p.speed {
            let photo = material(self.doc, str_of(&self.doc["tracks"][at.0]["segments"][at.1]["material_id"])).is_some_and(|m| m.1["type"] == "photo");
            ensure!(!photo, "a photo has no speed; use trim to change how long it shows");
            let seg = self.seg(at);
            ensure!((0.1..=100.0).contains(&sp), "speed must be 0.1 to 100");
            let (from, len) = (seg["source_timerange"]["start"].as_u64().unwrap_or(0), seg["source_timerange"]["duration"].as_u64().unwrap_or(0));
            self.constant_speed(at, sp);
            self.set_length(at, from, len, sp)?;
        }
        if p.fade_in.is_some() || p.fade_out.is_some() {
            let refs = refs_of(self.seg(at));
            let old = self.doc["materials"]["audio_fades"].as_array().into_iter().flatten().find(|m| refs.iter().any(|r| m["id"] == r.as_str())).cloned();
            let fid = match old {
                Some(m) => str_of(&m["id"]).to_owned(),
                None => {
                    let id = self.add_material("audio_fades", json!({"id": uid(), "type": "audio_fade", "fade_type": 0, "fade_in_duration": 0, "fade_out_duration": 0}))?;
                    let mut refs = refs;
                    refs.push(id.clone());
                    self.seg(at)["extra_material_refs"] = json!(refs);
                    id
                }
            };
            let len = dur(self.seg(at));
            for (key, v) in [("fade_in_duration", p.fade_in), ("fade_out_duration", p.fade_out)] {
                let Some(v) = v else { continue };
                let v = us(v)?;
                ensure!(v <= len, "a fade can't be longer than its clip");
                for m in self.doc["materials"]["audio_fades"].as_array_mut().into_iter().flatten().filter(|m| m["id"] == fid.as_str()) {
                    m[key] = json!(v);
                }
            }
        }
        for name in ignored {
            self.warn(&format!("A clip's {name} is animated, so its keyframes win over the {name} you set. Remove or change the keyframes."));
        }
        Ok(())
    }

    fn keyframes(&mut self, id: &str, property: &str, points: &[Point]) -> Result<()> {
        let at = self.find(id)?;
        let kind = str_of(&self.tracks()[at.0]["type"]).to_owned();
        let seg = self.seg(at).clone();
        let mut owner = String::new();
        let plain = |v: f64| Ok(v);
        let unit = |v: f64| {
            ensure!((0.0..=1.0).contains(&v), "opacity must be 0 to 1");
            Ok(v)
        };
        type Convert<'c> = Box<dyn Fn(f64) -> Result<f64> + 'c>;
        let within = |name: &'static str, lo: f64, hi: f64| -> Convert {
            Box::new(move |v| {
                ensure!((lo..=hi).contains(&v), "{name} must be {lo} to {hi}");
                Ok(v)
            })
        };
        let (types, convert): (Vec<&str>, Convert) = match property {
            "x" => (vec!["KFTypePositionX"], within("x", -10.0, 10.0)),
            "y" => (vec!["KFTypePositionY"], within("y", -10.0, 10.0)),
            "scale" | "scale_x" => (vec!["KFTypeScaleX"], within("scale", 0.01, 100.0)),
            "scale_y" => (vec!["KFTypeScaleY"], within("scale", 0.01, 100.0)),
            "rotation" => (vec!["KFTypeRotation"], Box::new(plain)),
            "opacity" => (vec!["KFTypeAlpha"], Box::new(unit)),
            "volume_db" => (vec!["KFTypeVolume"], Box::new(linear)),
            "mask_x" => (vec!["KFTypeCommonMaskPositionX"], within("mask x", -10.0, 10.0)),
            "mask_y" => (vec!["KFTypeCommonMaskPositionY"], within("mask y", -10.0, 10.0)),
            "mask_width" => (vec!["KFTypeCommonMaskSizeWidth"], within("mask width", 0.01, 10.0)),
            "mask_height" => (vec!["KFTypeCommonMaskSizeHeight"], within("mask height", 0.01, 10.0)),
            "mask_rotation" => (vec!["KFTypeCommonMaskRotation"], Box::new(plain)),
            "mask_feather" | "mask_round_corner" => {
                let ty = if property == "mask_feather" { "KFTypeCommonMaskFeather" } else { "KFTypeCommonMaskRoundCorner" };
                (vec![ty], Box::new(|v| {
                    ensure!((0.0..=100.0).contains(&v), "that mask value must be 0 to 100");
                    Ok(v / 100.0)
                }))
            }
            "wheels_intensity" | "log_wheels_intensity" => {
                let ty = if property == "wheels_intensity" { "KFTypePrimaryColorWheelIntensity" } else { "KFTypeLogColorWheelIntensity" };
                (vec![ty], Box::new(|v| {
                    ensure!((0.0..=100.0).contains(&v), "wheel intensity must be 0 to 100");
                    Ok(v / 100.0)
                }))
            }
            p if p.starts_with("hsl.") => {
                let mut it = p.splitn(3, '.').skip(1);
                let (band, what) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
                let n = color::BANDS.iter().position(|b| b.0 == band).ok_or_else(|| anyhow!("there is no HSL colour \"{band}\""))?;
                let ty = match what {
                    "hue" => "KFTypeHslHueIntensity",
                    "saturation" => "KFTypeHslSaturationIntensity",
                    "brightness" => "KFTypeHslLightnessIntensity",
                    _ => bail!("use hsl.{band}.hue, .saturation or .brightness"),
                };
                let refs = refs_of(&seg);
                owner = self.doc["materials"]["hsl"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|m| m["hsl_color_type"] == n + 1 && refs.iter().any(|r| m["id"] == r.as_str()))
                    .map(|m| str_of(&m["constant_material_id"]).to_owned())
                    .ok_or_else(|| anyhow!("set hsl.{band} with a color edit before animating it"))?;
                (vec![ty], within("HSL values", -100.0, 100.0))
            }
            p => {
                let sl = color::slider(p).map_err(|_| anyhow!("\"{p}\" can't be keyframed; see the property list in apply_edits"))?;
                (vec![slider_keyframe(sl.kind).ok_or_else(|| anyhow!("keyframes for {p} haven't been confirmed in CapCut yet"))?], Box::new(|v| sl.stored(v)))
            }
        };
        let masked = property.starts_with("mask_");
        let is_color = !masked && !matches!(property, "x" | "y" | "scale" | "scale_x" | "scale_y" | "rotation" | "opacity" | "volume_db");
        if property == "volume_db" {
            ensure!(kind == "video" || kind == "audio", "{kind} has no volume");
        } else if is_color {
            ensure!(kind == "video" || kind == "adjust", "colour can only be animated on video, photos and adjustment layers");
        } else {
            ensure!(kind == "video" || (!masked && (kind == "text" || kind == "sticker")), "{property} can't be animated on {kind}");
        }
        ensure!(!self.curved(&seg), "that clip has a speed curve, so keyframes would land at the wrong times");
        if masked {
            owner = refs_of(&seg).iter().filter_map(|r| material(self.doc, r)).find(|m| m.0 == "common_mask").map(|m| str_of(&m.1["constant_material_id"]).to_owned()).ok_or_else(|| anyhow!("add a mask before animating it"))?;
        }
        if is_color && !points.is_empty() && !property.starts_with("hsl.") {
            // CapCut needs the control itself on the clip before it can animate it.
            let mut c = Color::default();
            if property == "wheels_intensity" {
                c.wheels = Some(color::Wheels { intensity: Some(points[0].value), ..Default::default() });
            } else if property == "log_wheels_intensity" {
                c.log_wheels = Some(color::Wheels { intensity: Some(points[0].value), ..Default::default() });
            } else {
                c.basic.insert(property.to_owned(), points[0].value);
            }
            let refs = color::apply(self.doc, &refs_of(&seg), &c)?;
            self.seg(at)["extra_material_refs"] = json!(refs);
        }

        let from = seg["source_timerange"]["start"].as_u64().unwrap_or(0);
        let mut list: Vec<Value> = vec![];
        let mut last = None;
        for p in points {
            let t = us(p.at)?;
            ensure!(t <= dur(&seg) + MIN_US, "{}s is past the end of that clip ({:.2}s long)", p.at, dur(&seg) as f64 / 1e6);
            let t = self.snap(t.min(dur(&seg)));
            ensure!(last.is_none_or(|l| t > l), "keyframes must be in order and at least one frame apart");
            last = Some(t);
            ensure!(p.value.is_finite(), "keyframe values must be numbers");
            // CapCut 10.2 times these from the start of the source file, not the start of the clip.
            let offset = from + (t as f64 * speed(&seg)).round() as u64;
            let mut left = 0.0;
            if let Some(prev) = list.last_mut().filter(|_| p.ease != Ease::Linear) {
                // Flat handles, 42% of the way across: CapCut's own ease shape.
                let reach = 0.42 * (offset - prev["time_offset"].as_u64().unwrap_or(offset)) as f64;
                if p.ease != Ease::In {
                    left = -reach;
                }
                if p.ease != Ease::Out {
                    prev["right_control"]["x"] = json!(reach);
                }
                prev["curveType"] = json!("FreeCurveInOut");
            }
            list.push(json!({"id": uid(), "curveType": if p.ease == Ease::Linear { "Line" } else { "FreeCurveInOut" }, "time_offset": offset, "values": [convert(p.value)?], "graphID": "", "string_value": "",
                "left_control": {"x": left, "y": 0.0}, "right_control": {"x": 0.0, "y": 0.0}}));
        }
        let still = if property == "x" { Some(("KFTypePositionY", seg["clip"]["transform"]["y"].as_f64().unwrap_or(0.0))) } else { None };
        let seg = self.seg(at);
        if !seg["common_keyframes"].is_array() {
            seg["common_keyframes"] = json!([]);
        }
        let groups = seg["common_keyframes"].as_array_mut().ok_or_else(|| anyhow!("that clip's keyframes are damaged"))?;
        let times = |g: &Value| g["keyframe_list"].as_array().into_iter().flatten().map(|p| p["time_offset"].clone()).collect::<Vec<_>>();
        let gone = groups.iter().find(|g| types.iter().any(|t| g["property_type"] == *t)).map(times);
        groups.retain(|g| !(types.iter().any(|t| g["property_type"] == *t) && str_of(&g["material_id"]) == owner));
        if property == "scale" {
            // Plain scale moves both, so height's own keyframes go.
            groups.retain(|g| g["property_type"] != "KFTypeScaleY");
        }
        if list.is_empty() {
            // Take away the held Y that went with it (see below), but not one the user set at other times.
            groups.retain(|g| !(property == "x" && g["property_type"] == "KFTypePositionY" && is_flat(g) && Some(times(g)) == gone));
            return Ok(());
        }
        if property.starts_with("scale") {
            // Width and height move together only for plain `scale`.
            seg["uniform_scale"] = json!({"on": property == "scale", "value": 1.0});
        }
        let groups = seg["common_keyframes"].as_array_mut().ok_or_else(|| anyhow!("that clip's keyframes are damaged"))?;
        for t in types {
            groups.push(json!({"id": uid(), "material_id": owner, "property_type": t, "keyframe_list": list}));
        }
        // Moving sideways with no vertical track is reported to flicker in CapCut 10, so hold Y still explicitly.
        if let Some((t, y)) = still.filter(|(t, _)| !groups.iter().any(|g| g["property_type"] == *t)) {
            let flat: Vec<Value> = list
                .iter()
                .map(|p| {
                    let mut p = p.clone();
                    p["id"] = json!(uid());
                    p["values"] = json!([y]);
                    p
                })
                .collect();
            groups.push(json!({"id": uid(), "material_id": "", "property_type": t, "keyframe_list": flat}));
        }
        Ok(())
    }

    fn drop_transition(&mut self, at: (usize, usize)) -> bool {
        let refs = refs_of(self.seg(at));
        let kept: Vec<_> = refs.iter().filter(|r| material(self.doc, r).is_none_or(|m| m.0 != "transitions")).cloned().collect();
        let had = kept.len() != refs.len();
        self.seg(at)["extra_material_refs"] = json!(kept);
        had
    }

    fn transition(&mut self, after: &str, name: &str, duration: f64) -> Result<()> {
        let at = self.find(after)?;
        ensure!(self.is_main(at.0), "transitions go between clips on the main track");
        let next = self.doc["tracks"][at.0]["segments"].get(at.1 + 1).cloned().ok_or_else(|| anyhow!("there is no clip after that one"))?;
        let left = self.seg(at).clone();
        let d = self.snap(us(duration)?);
        ensure!(d >= 100_000, "a transition must be at least 0.1s");
        ensure!(d <= dur(&left).min(dur(&next)), "that transition is longer than one of its clips");
        ensure!(start(&next) <= start(&left) + dur(&left) + 2, "there is a gap after that clip, so there is no cut to put a transition on");
        let e = self.pick("transition", name)?;
        // The two clips overlap by the transition's length, borrowing half from each side of the cut.
        let spare = |s: &Value, end: bool| {
            let m = material(self.doc, str_of(&s["material_id"])).map(|m| m.1["duration"].as_u64().unwrap_or(0)).unwrap_or(0);
            let (a, l) = (s["source_timerange"]["start"].as_u64().unwrap_or(0), s["source_timerange"]["duration"].as_u64().unwrap_or(0));
            ((if end { m.saturating_sub(a + l) } else { a }) as f64 / speed(s)) as u64
        };
        if spare(&left, true) + 1000 < d / 2 || spare(&next, false) + 1000 < d / 2 {
            self.warn(&format!("There isn't enough spare footage at the cut for \"{}\", so CapCut will freeze frames to cover it. Trim the clips to leave {:.2}s free on each side.", e.name, d as f64 / 2e6));
        }
        self.drop_transition(at);
        let id = self.add_material(
            "transitions",
            json!({"id": uid(), "type": "transition", "name": e.name, "effect_id": e.id, "resource_id": e.id, "third_resource_id": e.id, "source_platform": 1,
                "path": e.path, "duration": d, "is_overlap": true, "platform": "all", "category_id": "", "category_name": ""}),
        )?;
        let mut refs = refs_of(self.seg(at));
        refs.push(id);
        self.seg(at)["extra_material_refs"] = json!(refs);
        Ok(())
    }

    /// After every edit: main-track clips sit end to end, layers are numbered, unused records and empty tracks go, length is right.
    fn settle(&mut self) -> Result<()> {
        let main = self.tracks().iter().position(|x| x["type"] == "video");
        // CapCut's main-track magnet. With it off, the user's gaps are there on purpose.
        let packed = self.doc["config"]["maintrack_adsorb"] != false;
        let mut end = 0;
        let mut text_layer = 0;
        for (t, tr) in self.doc["tracks"].as_array_mut().into_iter().flatten().enumerate() {
            let kind = str_of(&tr["type"]).to_owned();
            let segs = tr["segments"].as_array_mut().ok_or_else(|| anyhow!("a track is damaged"))?;
            if Some(t) == main && packed {
                let mut at = 0;
                for s in segs.iter_mut() {
                    s["target_timerange"]["start"] = json!(at);
                    at += dur(s);
                }
            } else {
                segs.sort_by_key(start);
                // Start and length are rounded apart, so neighbours can overlap by a millionth of a second or two.
                for i in 1..segs.len() {
                    let next = start(&segs[i]);
                    let over = (start(&segs[i - 1]) + dur(&segs[i - 1])).saturating_sub(next);
                    if (1..=2).contains(&over) {
                        segs[i - 1]["target_timerange"]["duration"] = json!(dur(&segs[i - 1]) - over);
                    }
                }
            }
            for s in segs.iter_mut() {
                s["track_render_index"] = json!(t);
                if kind == "video" {
                    s["render_index"] = json!(if Some(t) == main { 0 } else { t });
                } else if let Some(base) = match kind.as_str() {
                    "text" | "sticker" => Some(14_000 + text_layer),
                    "filter" => Some(10_000 + t),
                    "effect" => Some(11_000 + t),
                    _ => None,
                } {
                    s["render_index"] = json!(base);
                }
                end = end.max(start(s) + dur(s));
            }
            text_layer += usize::from(kind == "text" || kind == "sticker");
        }
        if let Some(a) = self.doc["tracks"].as_array_mut() {
            let mut i = 0;
            a.retain(|t| {
                i += 1;
                Some(i - 1) == main || t["segments"].as_array().is_none_or(|s| !s.is_empty())
            });
        }
        // A transition needs a clip after it.
        if let Some(t) = main {
            let n = self.doc["tracks"][t]["segments"].as_array().map_or(0, Vec::len);
            if n > 0 && self.drop_transition((t, n - 1)) {
                self.warn("A transition was removed because there is no longer a clip after it.");
            }
        }
        self.settle_transitions();
        self.doc["duration"] = json!(end);
        self.settle_animations();
        self.sweep();
        Ok(())
    }

    /// Drops records no clip uses, but only in the lists this program writes.
    fn sweep(&mut self) {
        let mut used = std::collections::HashSet::new();
        mentions(&self.doc["tracks"], &mut used);
        // Records can also point at each other, as a text template does at its texts.
        for m in self.doc["materials"].as_object().into_iter().flat_map(|m| m.values()).filter_map(Value::as_array).flatten() {
            m.as_object().into_iter().flatten().filter(|(k, _)| *k != "id").for_each(|(_, v)| mentions(v, &mut used));
        }
        for list in ["videos", "audios", "texts", "speeds", "placeholder_infos", "canvases", "sound_channel_mappings", "material_colors", "vocal_separations", "audio_fades", "transitions", "effects", "hsl", "color_curves", "primary_color_wheels", "log_color_wheels", "common_mask", "chromas", "material_animations", "video_effects", "placeholders", "stickers"] {
            if let Some(a) = self.doc["materials"][list].as_array_mut() {
                a.retain(|m| used.contains(str_of(&m["id"])));
            }
        }
        // Looking for a list the project never had leaves an empty entry behind.
        if let Some(m) = self.doc["materials"].as_object_mut() {
            m.retain(|_, v| !v.is_null());
        }
    }

    /// Transitions and fades can't outlast their clips, and transitions exist only on the main track.
    fn settle_transitions(&mut self) {
        let mut most = HashMap::new();
        let main = self.tracks().iter().position(|x| x["type"] == "video");
        for (t, tr) in self.tracks().iter().enumerate() {
            let segs = tr["segments"].as_array().map_or(&[][..], Vec::as_slice);
            for (i, s) in segs.iter().enumerate() {
                let next = segs.get(i + 1).filter(|n| Some(t) == main && start(n) <= start(s) + dur(s) + 2).map_or(0, dur);
                for r in refs_of(s) {
                    most.insert(r, (dur(s), dur(s).min(next)));
                }
            }
        }
        let mut gone = vec![];
        for m in self.doc["materials"]["transitions"].as_array_mut().into_iter().flatten() {
            let Some(&(_, room)) = most.get(str_of(&m["id"])) else { continue };
            if room < 100_000 {
                gone.push(str_of(&m["id"]).to_owned());
            } else if m["duration"].as_u64().unwrap_or(0) > room {
                m["duration"] = json!(room);
            }
        }
        for m in self.doc["materials"]["audio_fades"].as_array_mut().into_iter().flatten() {
            let Some(&(len, _)) = most.get(str_of(&m["id"])) else { continue };
            for k in ["fade_in_duration", "fade_out_duration"] {
                m[k] = json!(m[k].as_u64().unwrap_or(0).min(len));
            }
        }
        if !gone.is_empty() {
            for s in self.doc["tracks"].as_array_mut().into_iter().flatten().flat_map(|t| t["segments"].as_array_mut().into_iter().flatten()) {
                let kept: Vec<_> = refs_of(s).into_iter().filter(|r| !gone.contains(r)).collect();
                s["extra_material_refs"] = json!(kept);
            }
            self.warn("A transition was removed because its clip no longer meets another one on the main track.");
        }
    }
}

/// Every string inside `v`, any of which may be a record's id.
fn mentions(v: &Value, out: &mut std::collections::HashSet<String>) {
    match v {
        Value::String(s) => drop(out.insert(s.clone())),
        Value::Array(a) => a.iter().for_each(|v| mentions(v, out)),
        Value::Object(o) => o.values().for_each(|v| mentions(v, out)),
        _ => {}
    }
}

/// Whether a keyframe group holds one value all the way through.
fn is_flat(g: &Value) -> bool {
    let mut l = g["keyframe_list"].as_array().into_iter().flatten().map(|p| &p["values"]);
    l.next().is_some_and(|a| l.all(|b| a == b))
}

fn clip() -> Value {
    json!({"scale": {"x": 1.0, "y": 1.0}, "rotation": 0.0, "transform": {"x": 0.0, "y": 0.0}, "flip": {"vertical": false, "horizontal": false}, "alpha": 1.0})
}

/// Keyframe names as CapCut spells them, typos included. All seen in a project CapCut saved.
pub fn slider_keyframe(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "temperature" => "KFTypeTemperature",
        "tone" => "KFTypeHue",
        "fade" => "KFTypeFade",
        "saturation" => "KFTypeSaturation",
        "brightness" => "KFTypeBrightness",
        "contrast" => "KFTypeContrast",
        "sharpen" => "KFTypeSharpen",
        "highlight" => "KFTypeHightLight",
        "shadow" => "KFTypeShadow",
        "white" => "KFTypeWhite",
        "black" => "KFTypeBlack",
        "clear" => "KFTypeClear",
        "light_sensation" => "KFTypeLightSensatione",
        "vignetting" => "KFTypeVignetting",
        "particle" => "KFTypeParticle",
        _ => return None,
    })
}

fn close(stored: &Value, c: &[f64; 3]) -> bool {
    stored.as_array().is_some_and(|a| a.len() == 3 && a.iter().zip(c).all(|(a, b)| a.as_f64().is_some_and(|a| (a - b).abs() < 0.003)))
}

/// Rebuilds a text record with new words and/or style, keeping everything not mentioned.
fn restyle(mut m: Value, text: Option<&str>, style: Option<&TextStyle>) -> Result<Value> {
    let old: Value = serde_json::from_str(str_of(&m["content"])).unwrap_or_default();
    let words = text.map_or_else(|| str_of(&old["text"]).to_owned(), str::to_owned);
    ensure!(!words.trim().is_empty(), "text can't be empty");
    let ranges = old["styles"].as_array().cloned().unwrap_or_default();
    // The text's own look, as opposed to a highlight's: the one its record describes, or else the longest stretch.
    let same_size = |s: &Value| (s["size"].as_f64().unwrap_or(0.0) - m["font_size"].as_f64().unwrap_or(0.0)).abs() < 0.01;
    let own = |s: &&Value| same_size(s) && rgb(str_of(&m["text_color"])).is_ok_and(|c| close(&s["fill"]["content"]["solid"]["color"], &c));
    let span = |s: &&Value| s["range"][1].as_u64().unwrap_or(0).saturating_sub(s["range"][0].as_u64().unwrap_or(0));
    let mut base = ranges.iter().find(own).or_else(|| ranges.iter().max_by_key(span)).cloned().unwrap_or_else(
        || json!({"size": 15.0, "useLetterColor": true, "fill": {"content": {"render_type": "solid", "solid": {"color": [1.0, 1.0, 1.0], "alpha": 1.0}}}, "font": {"id": "", "path": ""}}),
    );
    let was = base.clone();
    if !ranges.is_empty() && m["font_size"].is_number() {
        // A highlight over the whole text leaves no plain stretch to copy, but the record still has the size.
        base["size"] = m["font_size"].clone();
    }
    let none = TextStyle::default();
    let st = style.unwrap_or(&none);
    let mut flag = m["check_flag"].as_u64().unwrap_or(7);
    if let Some(f) = &st.font {
        let p = std::path::Path::new(f);
        ensure!(p.is_absolute() && p.is_file(), "there is no font file at {f}");
        base["font"] = json!({"id": "", "path": crate::os::text(f)});
        m["font_path"] = json!(f);
        m["font_name"] = json!(p.file_stem().and_then(|s| s.to_str()).unwrap_or(""));
    }
    if let Some(v) = st.size {
        ensure!((1.0..=300.0).contains(&v), "text size must be 1 to 300");
        base["size"] = json!(v);
        m["font_size"] = json!(v);
    }
    if let Some(c) = &st.color {
        base["fill"] = json!({"content": {"render_type": "solid", "solid": {"color": rgb(c)?, "alpha": 1.0}}});
        m["text_color"] = json!(c);
    }
    if let Some(v) = st.bold {
        base["bold"] = json!(v);
        m["bold_width"] = json!(if v { 0.008 } else { 0.0 });
    }
    if let Some(v) = st.italic {
        base["italic"] = json!(v);
        m["italic_degree"] = json!(if v { 10 } else { 0 });
    }
    if let Some(v) = st.underline {
        base["underline"] = json!(v);
        m["underline"] = json!(v);
    }
    if let Some(a) = &st.align {
        m["alignment"] = json!(["left", "center", "right"].iter().position(|x| x == a).ok_or_else(|| anyhow!("align must be left, center or right"))?);
    }
    if let Some(v) = st.letter_spacing {
        ensure!((-20.0..=100.0).contains(&v), "letter_spacing must be -20 to 100");
        m["letter_spacing"] = json!(v * 0.05);
    }
    if let Some(v) = st.line_spacing {
        ensure!((-20.0..=100.0).contains(&v), "line_spacing must be -20 to 100");
        m["line_spacing"] = json!(0.02 + v * 0.05);
    }
    if let Some(v) = st.max_width {
        ensure!((0.1..=1.0).contains(&v), "max_width must be 0.1 to 1");
        m["line_max_width"] = json!(v);
    }
    if let Some(s) = &st.stroke {
        ensure!((0.0..=100.0).contains(&s.width), "stroke width must be 0 to 100");
        // CapCut's 0 to 100 slider is stored as 0 to 0.2.
        let w = s.width / 500.0;
        base["strokes"] = if w > 0.0 { json!([{"width": w, "content": {"render_type": "solid", "solid": {"color": rgb(&s.color)?, "alpha": 1.0}}}]) } else { json!([]) };
        m["border_color"] = json!(s.color);
        m["border_width"] = json!(w);
        m["border_alpha"] = json!(1.0);
        flag = if w > 0.0 { flag | 8 } else { flag & !8 };
    }
    if let Some(b) = &st.background {
        ensure!((0.0..=1.0).contains(&b.opacity) && (0.0..=1.0).contains(&b.radius), "background opacity and radius must be 0 to 1");
        rgb(&b.color)?;
        m["background_style"] = json!(1);
        m["background_color"] = json!(b.color);
        m["background_alpha"] = json!(b.opacity);
        m["background_round_radius"] = json!(b.radius);
        m["background_width"] = json!(0.14);
        m["background_height"] = json!(0.14);
        flag |= 16;
    }
    if let Some(s) = &st.shadow {
        ensure!((0.0..=1.0).contains(&s.opacity) && (0.0..=1.0).contains(&s.blur), "shadow opacity and blur must be 0 to 1");
        base["shadows"] = json!([{"diffuse": s.blur / 6.0, "distance": s.distance, "angle": s.angle, "content": {"render_type": "solid", "solid": {"color": rgb(&s.color)?, "alpha": s.opacity}}}]);
        m["has_shadow"] = json!(true);
        m["shadow_color"] = json!(s.color);
        m["shadow_alpha"] = json!(s.opacity);
        m["shadow_smoothing"] = json!(s.blur);
        m["shadow_distance"] = json!(s.distance);
        m["shadow_angle"] = json!(s.angle);
        flag |= 32;
    }
    m["check_flag"] = json!(flag);

    // Style ranges count UTF-16 units.
    let len16 = |s: &str| s.encode_utf16().count();
    let total = len16(&words);
    let mut marks: Vec<(usize, usize, &Highlight)> = vec![];
    for h in &st.highlights {
        ensure!(!h.text.is_empty(), "a highlight needs some text");
        let before = marks.len();
        for (i, hit) in words.match_indices(h.text.as_str()) {
            let a = len16(&words[..i]);
            marks.push((a, a + len16(hit), h));
        }
        ensure!(marks.len() > before, "\"{}\" isn't in the text \"{words}\"", h.text);
    }
    marks.sort_by_key(|x| x.0);
    ensure!(marks.windows(2).all(|w| w[0].1 <= w[1].0), "highlights overlap");
    let mut styles = vec![];
    let mut push = |a: usize, b: usize, h: Option<&Highlight>| -> Result<()> {
        if a < b {
            let mut s = base.clone();
            s["range"] = json!([a, b]);
            if let Some(h) = h {
                if let Some(c) = &h.color {
                    s["fill"] = json!({"content": {"render_type": "solid", "solid": {"color": rgb(c)?, "alpha": 1.0}}});
                }
                if let Some(v) = h.size {
                    ensure!((1.0..=300.0).contains(&v), "text size must be 1 to 300");
                    s["size"] = json!(v);
                }
            }
            styles.push(s);
        }
        Ok(())
    };
    let mut at = 0;
    for (a, b, h) in marks {
        push(at, a, None)?;
        push(a, b, Some(h))?;
        at = b;
    }
    push(at, total, None)?;
    if st.highlights.is_empty() && text.is_none_or(|t| t == str_of(&old["text"])) && ranges.len() > 1 {
        // Same words, so earlier highlights stay: each stretch takes only what this edit changed, and keeps a colour or size of its own.
        styles = ranges
            .into_iter()
            .map(|mut s| {
                for (k, v) in base.as_object().into_iter().flatten().filter(|(k, v)| was[k.as_str()] != **v) {
                    if !matches!(k.as_str(), "fill" | "size") || s[k] == was[k] {
                        s[k] = v.clone();
                    }
                }
                s
            })
            .collect();
    }
    m["is_rich_text"] = json!(styles.len() > 1);
    m["content"] = json!(json!({"text": words, "styles": styles}).to_string());
    Ok(m)
}

/// Checks that hold for every project we write.
pub fn validate(doc: &Value) -> Result<()> {
    let mut ids: HashMap<String, &Value> = HashMap::new();
    for l in doc["materials"].as_object().into_iter().flat_map(|m| m.values()).filter_map(Value::as_array) {
        for m in l {
            let id = str_of(&m["id"]);
            // CapCut itself saves a text effect's record twice, so an exact copy is fine.
            ensure!(id.is_empty() || ids.insert(id.to_owned(), m).is_none_or(|old| old == m), "two records share the id {id}");
        }
    }
    let mut seen = std::collections::HashSet::new();
    for (t, tr) in doc["tracks"].as_array().into_iter().flatten().enumerate() {
        let name = if str_of(&tr["name"]).is_empty() { format!("{} track {}", str_of(&tr["type"]), t + 1) } else { format!("track \"{}\"", str_of(&tr["name"])) };
        let mut end = 0;
        for s in tr["segments"].as_array().into_iter().flatten() {
            ensure!(seen.insert(str_of(&s["id"]).to_owned()), "two clips share an id");
            ensure!(ids.contains_key(str_of(&s["material_id"])), "a clip on {name} points at a record that doesn't exist");
            ensure!(dur(s) > 0, "a clip on {name} has no length");
            ensure!(start(s) >= end, "two items on {name} overlap at {:.2}s; use another track", start(s) as f64 / 1e6);
            end = start(s) + dur(s);
            if let (Some(a), Some(l)) = (s["source_timerange"]["start"].as_u64(), s["source_timerange"]["duration"].as_u64()) {
                let have = material(doc, str_of(&s["material_id"])).and_then(|m| m.1["duration"].as_u64()).unwrap_or(u64::MAX);
                ensure!(a.saturating_add(l) <= have.saturating_add(MIN_US), "a clip on {name} runs past the end of its source");
            }
        }
    }
    Ok(())
}

fn check_wheels(color: &Color) -> Result<()> {
    if color.wheels.is_some() || color.log_wheels.is_some() { crate::plan::need_pro("Colour wheels") } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> Value {
        let mut d: Value = serde_json::from_str::<Value>(include_str!("../assets/blank_10_2.json")).unwrap()["draft"].take();
        edit(&mut d, json!([{"op": "add_text", "text": "BIG sale now", "at": 0, "duration": 2, "style": {"size": 10, "highlights": [{"text": "BIG", "size": 20}]}}])).unwrap();
        d
    }

    fn edit(d: &mut Value, edits: Value) -> Result<Outcome> {
        apply(d, &serde_json::from_value::<Vec<Edit>>(edits)?)
    }

    fn styles(d: &Value) -> Vec<Value> {
        serde_json::from_str::<Value>(str_of(&d["materials"]["texts"][0]["content"])).unwrap()["styles"].as_array().unwrap().clone()
    }

    #[test]
    fn template_text_is_not_swept() {
        let mut d = project();
        d["materials"]["texts"].as_array_mut().unwrap().push(json!({"id": "inside"}));
        d["materials"]["text_templates"] = json!([{"id": "t", "text_info_resources": [{"text_material_id": "inside"}]}]);
        edit(&mut d, json!([{"op": "add_text", "text": "more", "at": 3, "duration": 1}])).unwrap();
        assert!(d["materials"]["texts"].as_array().unwrap().iter().any(|t| t["id"] == "inside"));
    }

    #[test]
    fn restyling_keeps_highlights() {
        let mut d = project();
        let id = d["tracks"].as_array().unwrap().iter().find_map(|t| t["segments"][0]["id"].as_str()).unwrap().to_owned();
        edit(&mut d, json!([{"op": "set_text", "id": id, "style": {"bold": true, "size": 12}}])).unwrap();
        let s = styles(&d);
        assert_eq!([&s[0]["size"], &s[1]["size"], &s[0]["bold"], &s[1]["bold"]], [&json!(20.0), &json!(12.0), &json!(true), &json!(true)]);
    }

    #[test]
    fn removing_a_move_removes_the_held_height() {
        let mut d = project();
        let id = d["tracks"].as_array().unwrap().iter().find_map(|t| t["segments"][0]["id"].as_str()).unwrap().to_owned();
        let count = |d: &Value| d["tracks"].as_array().unwrap().iter().filter_map(|t| t["segments"][0]["common_keyframes"].as_array()).map(Vec::len).sum::<usize>();
        edit(&mut d, json!([{"op": "keyframes", "id": id, "property": "x", "points": [{"at": 0, "value": 0}, {"at": 1, "value": 0.5}]}])).unwrap();
        assert_eq!(count(&d), 2);
        edit(&mut d, json!([{"op": "keyframes", "id": id, "property": "x", "points": []}])).unwrap();
        assert_eq!(count(&d), 0);
    }
}
