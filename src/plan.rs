//! Whether the user has CapCut Pro. Without it, CapCut may refuse to export a project that uses Pro items.
use crate::draft::state_dir;
use anyhow::{Result, bail};
use std::fs;

/// "pro" and "free" are the user's own answer. "seen free" is what CapCut's window showed.
fn saved() -> Option<String> {
    fs::read_to_string(state_dir().join("plan")).ok()
}

pub fn save(plan: &str) -> Result<()> {
    fs::create_dir_all(state_dir())?;
    Ok(fs::write(state_dir().join("plan"), plan)?)
}

pub fn has_pro() -> Option<bool> {
    match saved()?.as_str() {
        "pro" => Some(true),
        "free" | "seen free" => Some(false),
        _ => None,
    }
}

pub fn user_said() -> bool {
    matches!(saved().as_deref(), Some("pro" | "free"))
}

/// Keeps what CapCut's window showed, unless the user already said.
#[cfg(target_os = "macos")]
pub fn seen(sells_pro: bool) -> Result<()> {
    if user_said() { Ok(()) } else { save(if sells_pro { "seen free" } else { "unknown" }) }
}

/// Stops an edit that uses a Pro item, unless the user has Pro.
pub fn need_pro(what: &str) -> Result<()> {
    match has_pro() {
        Some(true) => Ok(()),
        Some(false) => bail!("{what} needs CapCut Pro, and this CapCut is on the free plan, so it may refuse to export. Use something free instead. If the user does have Pro, call capcut_plan with has_pro true"),
        None => bail!("{what} needs CapCut Pro, and it isn't known whether the user has it. Ask them, then call capcut_plan with their answer"),
    }
}
