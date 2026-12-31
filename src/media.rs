//! Facts about source files, read with ffprobe/ffmpeg.

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// Apps launched from the Dock don't get Homebrew on PATH, so look there too.
pub fn tool(name: &str) -> PathBuf {
    ["/opt/homebrew/bin", "/usr/local/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.is_file()).unwrap_or_else(|| name.into())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Media {
    pub path: String,
    pub name: String,
    pub kind: Kind,
    pub duration_us: u64,
    /// The sound in a video can be longer or shorter than its picture.
    pub audio_us: u64,
    /// As displayed, after any rotation flag.
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Video,
    Photo,
    Audio,
}

pub fn probe(path: &str) -> Result<Media> {
    let p = Path::new(path);
    ensure!(p.is_absolute(), "\"{path}\" must be a full path");
    ensure!(p.is_file(), "there is no file at {path}");
    let out = Command::new(tool("ffprobe"))
        .args(["-v", "error", "-show_streams", "-show_format", "-of", "json", "-i"])
        .arg(p)
        .output()
        .context("ffprobe could not be run; install ffmpeg (brew install ffmpeg)")?;
    ensure!(out.status.success(), "{path} can't be read as media: {}", String::from_utf8_lossy(&out.stderr).trim());
    let j: Value = serde_json::from_slice(&out.stdout)?;
    let streams = j["streams"].as_array().cloned().unwrap_or_default();
    let of = |t: &str| streams.iter().find(|s| s["codec_type"] == t && s["disposition"]["attached_pic"] != 1);
    let (video, audio) = (of("video"), of("audio"));
    let num = |v: &Value| v.as_str().and_then(|s| s.parse::<f64>().ok());
    let secs = video.and_then(|v| num(&v["duration"])).or_else(|| num(&j["format"]["duration"])).unwrap_or(0.0);
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let photo = ["jpg", "jpeg", "png", "webp", "heic", "bmp", "tif", "tiff"].contains(&ext.as_str());
    let kind = match (photo, video) {
        (true, Some(_)) => Kind::Photo,
        (false, Some(_)) => Kind::Video,
        _ => Kind::Audio,
    };
    ensure!(kind == Kind::Photo || secs > 0.0, "{path} has no length");
    ensure!(video.is_some() || audio.is_some(), "{path} has no picture or sound");
    let (mut width, mut height) = video.map_or((0, 0), |v| (v["width"].as_u64().unwrap_or(0) as u32, v["height"].as_u64().unwrap_or(0) as u32));
    ensure!(video.is_none() || (width > 0 && height > 0), "{path} can't be read as a picture");
    let turned = |v: &Value| v["side_data_list"].as_array()?.iter().find_map(|s| s["rotation"].as_f64());
    let mut rotation = video.and_then(turned);
    if rotation.is_none() && kind == Kind::Photo {
        // A phone photo's rotation is only on the decoded frame.
        let out = Command::new(tool("ffprobe")).args(["-v", "error", "-select_streams", "v:0", "-show_frames", "-of", "json", "-i"]).arg(p).output()?;
        rotation = serde_json::from_slice::<Value>(&out.stdout).ok().and_then(|j| turned(&j["frames"][0]));
    }
    let rotation = rotation.unwrap_or(0.0);
    if (rotation.abs() - 90.0).abs() < 1.0 || (rotation.abs() - 270.0).abs() < 1.0 {
        (width, height) = (height, width);
    }
    let fps = video
        .and_then(|v| v["avg_frame_rate"].as_str())
        .and_then(|s| s.split_once('/'))
        .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok().filter(|b| *b > 0.0)?))
        .unwrap_or(0.0);
    Ok(Media {
        name: p.file_name().and_then(|n| n.to_str()).ok_or_else(|| anyhow!("{path} has an unreadable name"))?.to_owned(),
        path: path.to_owned(),
        kind,
        duration_us: (secs * 1e6).round() as u64,
        audio_us: (audio.and_then(|a| num(&a["duration"])).or_else(|| num(&j["format"]["duration"])).unwrap_or(secs) * 1e6).round() as u64,
        width,
        height,
        fps,
        has_audio: audio.is_some(),
    })
}

/// Shot changes and silences in a file, for finding cut points.
pub fn analyze(path: &str, silence_db: f64, min_silence: f64) -> Result<Value> {
    ensure!((-90.0..=0.0).contains(&silence_db) && (0.05..=60.0).contains(&min_silence), "silence_db must be -90 to 0 and min_silence 0.05 to 60");
    let m = probe(path)?;
    let secs = m.duration_us as f64 / 1e6;
    let mut shots = vec![];
    if m.kind == Kind::Video {
        let log = ffmpeg_log(path, &["-an", "-vf", "scale=320:-2,scdet=threshold=8", "-f", "null", "-"])?;
        shots = after(&log, "lavfi.scd.time:");
    }
    let mut silences = vec![];
    if m.has_audio {
        silences = self::silences(path, silence_db, min_silence, secs)?;
    }
    Ok(serde_json::json!({
        "file": m.name, "kind": format!("{:?}", m.kind).to_lowercase(), "seconds": secs, "width": m.width, "height": m.height,
        "fps": (m.fps * 1000.0).round() / 1000.0, "has_audio": m.has_audio, "shot_changes": shots, "silences": silences,
    }))
}

pub fn silences(path: &str, below_db: f64, shortest: f64, length: f64) -> Result<Vec<[f64; 2]>> {
    let log = ffmpeg_log(path, &["-vn", "-af", &format!("silencedetect=noise={below_db}dB:d={shortest}"), "-f", "null", "-"])?;
    let ends = after(&log, "silence_end:");
    Ok(after(&log, "silence_start:").into_iter().enumerate().map(|(i, a)| [a.max(0.0), ends.get(i).copied().unwrap_or(length)]).collect())
}

fn ffmpeg_log(path: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(tool("ffmpeg")).args(["-hide_banner", "-nostdin", "-i"]).arg(path).args(args).output().context("ffmpeg could not be run; install it with brew install ffmpeg")?;
    let log = String::from_utf8_lossy(&out.stderr).into_owned();
    ensure!(out.status.success(), "ffmpeg failed on {path}: {}", log.lines().last().unwrap_or(""));
    Ok(log)
}

fn after(log: &str, key: &str) -> Vec<f64> {
    log.split(key).skip(1).filter_map(|s| s.split_whitespace().next()?.trim_end_matches(',').parse().ok()).collect()
}

/// Small JPEG stills at the given times.
pub fn stills(path: &str, times: &[f64]) -> Result<Vec<Vec<u8>>> {
    let m = probe(path)?;
    ensure!(m.kind != Kind::Audio, "{path} has no picture");
    ensure!(!times.is_empty() && times.len() <= 12, "ask for 1 to 12 stills");
    times
        .iter()
        .map(|t| {
            ensure!(*t >= 0.0 && (m.kind == Kind::Photo || *t < m.duration_us as f64 / 1e6), "{t}s is outside {}", m.name);
            let mut c = Command::new(tool("ffmpeg"));
            c.args(["-v", "error", "-nostdin"]);
            if m.kind == Kind::Video {
                // Seeking past the start of the last frame finds nothing.
                let last = m.duration_us as f64 / 1e6 - 1.5 / m.fps.max(1.0);
                c.args(["-ss", &t.min(last.max(0.0)).to_string()]);
            }
            let out = c
                .arg("-i")
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=640:640:force_original_aspect_ratio=decrease", "-f", "image2pipe", "-c:v", "mjpeg", "-q:v", "4", "-"])
                .output()
                .context("ffmpeg could not be run")?;
            ensure!(out.status.success() && !out.stdout.is_empty(), "could not read a frame at {t}s: {}", String::from_utf8_lossy(&out.stderr).trim());
            Ok(out.stdout)
        })
        .collect()
}
