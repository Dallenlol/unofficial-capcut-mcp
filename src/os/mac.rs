//! CapCut on a Mac.

use anyhow::{Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Command,
};

/// The timeline file in a project folder.
pub const DRAFT: &str = "draft_info.json";
pub const COMPUTER: &str = "Mac";
pub const GET_FFMPEG: &str = "brew install ffmpeg";

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn user_data() -> PathBuf {
    home().join("Movies/CapCut/User Data")
}

pub fn projects(user_data: &Path) -> PathBuf {
    user_data.join("Projects/com.lveditor.draft")
}

pub fn state_dir() -> PathBuf {
    home().join("Library/Application Support/capcut-mcp")
}

pub fn tool_folders() -> Vec<PathBuf> {
    vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()]
}

/// The files that come with the app, such as blend modes.
pub fn resources() -> Result<PathBuf> {
    Ok("/Applications/CapCut.app/Contents/Resources".into())
}

/// The same place, spelled the way CapCut spells it in a LUT record.
pub fn lut_engine() -> Result<String> {
    Ok("/Applications/CapCut.app/Contents/MacOS/../Resources/DefaultAdjustBundle/FC".into())
}

/// The blank project was made by this system's CapCut, so it needs no changes.
pub fn stamp(_draft: &mut serde_json::Value) {}

pub fn capcut_running() -> Result<bool> {
    let out = Command::new("/usr/bin/pgrep").args(["-x", "CapCut"]).output().context("could not check whether CapCut is running")?;
    Ok(out.status.success())
}

/// Whether any program has this file open.
pub fn is_held(file: &Path) -> Result<bool> {
    let out = Command::new("/usr/sbin/lsof").arg("-t").arg("--").arg(file).output().context("could not check whether the project is open")?;
    Ok(!out.stdout.is_empty())
}
