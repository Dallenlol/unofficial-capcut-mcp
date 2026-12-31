//! CapCut projects on disk: find, load, create, save safely, back up, restore.
//! Layout learned from CapCut 10.2.0-beta3 itself (see FORMAT.md).

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const BLANK: &str = include_str!("../assets/blank_10_2.json");
const KEEP_BACKUPS: usize = 50;

pub fn uid() -> String {
    uuid::Uuid::new_v4().to_string().to_uppercase()
}

pub fn now_us() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64)
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn user_data() -> PathBuf {
    std::env::var_os("CAPCUT_USER_DATA").map_or_else(|| home().join("Movies/CapCut/User Data"), PathBuf::from)
}

pub fn root() -> PathBuf {
    user_data().join("Projects/com.lveditor.draft")
}

/// Our own files (backups, last-written snapshots) stay outside CapCut's folders.
pub fn state_dir() -> PathBuf {
    std::env::var_os("CAPCUT_MCP_STATE")
        .map_or_else(|| home().join("Library/Application Support/capcut-mcp"), PathBuf::from)
}

/// Held while projects are written ("projects") or the mouse is used ("mouse"), so agents take turns even across several servers.
pub fn take_turn(what: &str) -> Result<fs::File> {
    let dir = state_dir();
    fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    let f = fs::File::create(dir.join(format!("{what}.lock")))?;
    f.lock()?;
    Ok(f)
}

/// A project name is a single folder name, never a path.
fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.len() <= 200 && !name.starts_with('.') && !name.contains(['/', '\\', ':', '\0', '\n']),
        "\"{name}\" is not a valid project name"
    );
    Ok(())
}

pub fn dir_of(name: &str) -> Result<PathBuf> {
    check_name(name)?;
    let dir = root().join(name);
    ensure!(dir.join("draft_info.json").is_file(), "no CapCut project called \"{name}\"; use list_projects to see the names");
    Ok(dir)
}

pub fn capcut_running() -> Result<bool> {
    let out = Command::new("/usr/bin/pgrep").args(["-x", "CapCut"]).output().context("could not check whether CapCut is running")?;
    Ok(out.status.success())
}

/// CapCut holds `.locked` open while a project is open. A leftover file nobody holds means nothing.
pub fn is_open(dir: &Path) -> Result<bool> {
    let lock = dir.join(".locked");
    if !lock.exists() {
        return Ok(false);
    }
    let out = Command::new("/usr/sbin/lsof").arg("-t").arg("--").arg(&lock).output().context("could not check whether the project is open")?;
    Ok(!out.stdout.is_empty())
}

fn read_json(path: &Path) -> Result<(Value, String)> {
    let bytes = fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    ensure!(bytes.first() == Some(&b'{'), "{} is encrypted or damaged, so it can't be edited", path.display());
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    Ok((serde_json::from_slice(&bytes).with_context(|| format!("{} is not valid JSON", path.display()))?, format!("{:016x}", h.finish())))
}

/// Write beside the target, then swap in, so a crash never leaves half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    let write = || -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, path)
    };
    write().map_err(|e| {
        let _ = fs::remove_file(&tmp);
        anyhow!("could not write {}: {e}", path.display())
    })
}

pub struct Project {
    pub name: String,
    pub dir: PathBuf,
    pub doc: Value,
    /// Fingerprint of the file as read. Saving refuses if the file has changed since.
    pub revision: String,
}

impl Project {
    pub fn load(name: &str) -> Result<Self> {
        let dir = dir_of(name)?;
        let (doc, revision) = read_json(&dir.join("draft_info.json"))?;
        ensure!(doc["tracks"].is_array() && doc["materials"].is_object(), "\"{name}\" does not look like a CapCut timeline");
        Ok(Self { name: name.to_owned(), dir, doc, revision })
    }

    /// Every copy of the timeline CapCut keeps for this project.
    fn copies(&self) -> Vec<PathBuf> {
        let mut out = vec![self.dir.join("draft_info.json"), self.dir.join("template-2.tmp")];
        if let Some(id) = self.doc["id"].as_str().filter(|s| uuid::Uuid::parse_str(s).is_ok()) {
            let tl = self.dir.join("Timelines").join(id);
            if tl.is_dir() {
                out.extend([tl.join("draft_info.json"), tl.join("template-2.tmp")]);
            }
        }
        out
    }

    /// Returns the backup's name and anything the user should know. Call it while holding the "projects" turn.
    pub fn save(&mut self) -> Result<(String, Vec<String>)> {
        ensure!(!is_open(&self.dir)?, "\"{}\" is open in CapCut. Close it there first, or CapCut would overwrite this change. Nothing was saved", self.name);
        let (_, on_disk) = read_json(&self.dir.join("draft_info.json"))?;
        ensure!(on_disk == self.revision, "\"{}\" changed since it was read. Read the timeline again. Nothing was saved", self.name);
        let backup = self.backup()?;
        let now = now_us();
        self.doc["update_time"] = json!(now / 1_000_000);
        let bytes = serde_json::to_vec(&self.doc)?;
        let copies = self.copies();
        ensure!(!is_open(&self.dir)?, "\"{}\" was just opened in CapCut. Close it there first. Nothing was saved", self.name);
        for (i, p) in copies.iter().enumerate() {
            if let Err(e) = write_atomic(p, &bytes) {
                // Put back what was already swapped, so the copies never disagree.
                let old = fs::read(self.backup_dir().join(&backup))?;
                for done in &copies[..i] {
                    write_atomic(done, &old)?;
                }
                return Err(e.context("nothing was changed"));
            }
        }
        // The project is saved from here on, so later trouble is a warning and not a failure.
        self.revision = read_json(&self.dir.join("draft_info.json"))?.1;
        let mut warnings = vec![];
        if is_open(&self.dir).unwrap_or(false) {
            warnings.push(format!("\"{}\" was opened in CapCut during the save, so CapCut may write over this change. Close it, then read the timeline again.", self.name));
        }
        if let Err(e) = write_atomic(&self.state().join("last_written.json"), &bytes) {
            warnings.push(format!("Saved, but changes_since_last_save won't be accurate: {e:#}"));
        }
        if let Err(e) = self.touch_listing(now) {
            warnings.push(format!("Saved, but CapCut's home page may show the old length: {e:#}"));
        }
        Ok((backup, warnings))
    }

    /// Length and modified time shown on CapCut's home screen.
    fn touch_listing(&self, now: u64) -> Result<()> {
        let duration = self.doc["duration"].clone();
        let meta_path = self.dir.join("draft_meta_info.json");
        if let Ok((mut meta, _)) = read_json(&meta_path) {
            meta["tm_duration"] = duration.clone();
            meta["tm_draft_modified"] = json!(now);
            write_atomic(&meta_path, &serde_json::to_vec(&meta)?)?;
        }
        // CapCut keeps the home list in memory while it runs and would write over ours.
        if !capcut_running()? {
            let path = root().join("root_meta_info.json");
            if let Ok((mut list, _)) = read_json(&path) {
                let here = self.dir.to_string_lossy();
                for row in list["all_draft_store"].as_array_mut().into_iter().flatten().filter(|r| r["draft_fold_path"] == here.as_ref()) {
                    row["tm_duration"] = duration.clone();
                    row["tm_draft_modified"] = json!(now);
                }
                write_atomic(&path, &serde_json::to_vec(&list)?)?;
            }
        }
        Ok(())
    }

    fn state(&self) -> PathBuf {
        // A deleted project's name can be used again, so the timeline's own id is part of the folder name.
        let id: String = self.doc["id"].as_str().unwrap_or("").chars().filter(char::is_ascii_alphanumeric).take(8).collect();
        state_dir().join(format!("{} {id}", self.name))
    }

    fn backup_dir(&self) -> PathBuf {
        self.state().join("backups")
    }

    fn backup(&self) -> Result<String> {
        let dir = self.backup_dir();
        fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        let id = format!("{}.json", now_us());
        fs::copy(self.dir.join("draft_info.json"), dir.join(&id)).context("could not back up the project, so nothing was changed")?;
        let mut all = self.backups();
        while all.len() > KEEP_BACKUPS {
            // The oldest is the project as it was before this tool touched it, so that one stays.
            let _ = fs::remove_file(dir.join(all.remove(1)));
        }
        Ok(id)
    }

    /// Oldest first.
    pub fn backups(&self) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.backup_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".json"))
            .collect();
        v.sort();
        v
    }

    /// Puts a backup back (the newest by default). The current version is backed up first, so restoring twice is a redo.
    pub fn restore(&mut self, id: Option<&str>) -> Result<(String, Vec<String>)> {
        let all = self.backups();
        let id = match id {
            Some(id) => all.iter().find(|b| *b == id).ok_or_else(|| anyhow!("no backup called {id}"))?.clone(),
            None => all.last().ok_or_else(|| anyhow!("there is nothing to undo for \"{}\"", self.name))?.clone(),
        };
        self.doc = read_json(&self.backup_dir().join(&id))?.0;
        let (_, warnings) = self.save()?;
        Ok((id, warnings))
    }

    /// The timeline exactly as we last wrote it, to compare with what the user has changed since.
    pub fn last_written(&self) -> Option<Value> {
        read_json(&self.state().join("last_written.json")).ok().map(|x| x.0)
    }
}

pub fn list() -> Result<Value> {
    let mut out = vec![];
    for e in fs::read_dir(root()).with_context(|| format!("CapCut's project folder was not found at {}", root().display()))?.flatten() {
        let (dir, Ok(name)) = (e.path(), e.file_name().into_string()) else { continue };
        if name.starts_with('.') || !dir.join("draft_info.json").is_file() {
            continue;
        }
        let meta = read_json(&dir.join("draft_meta_info.json")).map(|x| x.0).unwrap_or_default();
        out.push(json!({
            "name": name,
            "seconds": meta["tm_duration"].as_f64().unwrap_or(0.0) / 1e6,
            "modified_unix": meta["tm_draft_modified"].as_u64().unwrap_or(0) / 1_000_000,
            "open_in_capcut": is_open(&dir)?,
        }));
    }
    out.sort_by_key(|p| std::cmp::Reverse(p["modified_unix"].as_u64()));
    Ok(json!({ "capcut_running": capcut_running()?, "projects": out }))
}

pub fn create(name: &str, width: u32, height: u32, fps: f64) -> Result<Project> {
    check_name(name)?;
    ensure!((16..=8192).contains(&width) && (16..=8192).contains(&height), "width and height must be 16 to 8192");
    ensure!([24.0, 25.0, 30.0, 50.0, 60.0].contains(&fps), "fps must be 24, 25, 30, 50 or 60");
    if capcut_running()? {
        bail!("CapCut is running. Close it first: it only notices new projects when it starts");
    }
    let dir = root().join(name);
    ensure!(!dir.exists(), "a project called \"{name}\" already exists");

    let mut blank: Value = serde_json::from_str(BLANK)?;
    let (timeline, now) = (uid(), now_us());
    let folder = dir.to_string_lossy().into_owned();
    let mut doc = blank["draft"].take();
    doc["id"] = json!(timeline);
    doc["fps"] = json!(fps);
    doc["canvas_config"] = json!({ "ratio": ratio(width, height), "width": width, "height": height, "background": null });

    let mut meta = blank["meta"].take();
    let mut row = blank["home_row"].take();
    let draft_id = uid();
    for x in [&mut meta, &mut row] {
        x["draft_id"] = json!(draft_id);
        x["draft_name"] = json!(name);
        x["draft_fold_path"] = json!(folder);
        x["draft_root_path"] = json!(root().to_string_lossy());
        x["tm_draft_create"] = json!(now);
        x["tm_draft_modified"] = json!(now);
    }
    row["draft_cover"] = json!(format!("{folder}/draft_cover.jpg"));
    row["draft_json_file"] = json!(format!("{folder}/draft_info.json"));

    // Read the home list first: if it is damaged, stop before making anything.
    let list_path = root().join("root_meta_info.json");
    let mut list = if list_path.exists() {
        read_json(&list_path)?.0
    } else {
        json!({"all_draft_store":[],"draft_ids":0,"root_path":root().to_string_lossy()})
    };
    list["all_draft_store"].as_array_mut().ok_or_else(|| anyhow!("CapCut's project list is damaged"))?.insert(0, row);
    list["draft_ids"] = json!(list["draft_ids"].as_u64().unwrap_or(0) + 1);

    // Build it in a hidden folder and rename, so CapCut never sees a half-made project.
    let tmp = root().join(format!(".new-{}", uid()));
    let build = || -> Result<()> {
        let tl = tmp.join("Timelines").join(&timeline);
        fs::create_dir_all(&tl)?;
        let body = serde_json::to_vec(&doc)?;
        for d in [&tmp, &tl] {
            fs::write(d.join("draft_info.json"), &body)?;
            fs::write(d.join("template-2.tmp"), &body)?;
        }
        fs::write(tmp.join("draft_meta_info.json"), serde_json::to_vec(&meta)?)?;
        fs::write(tmp.join("draft_biz_config.json"), "")?;
        fs::write(
            tmp.join("timeline_layout.json"),
            json!({"dockItems":[{"dockIndex":0,"ratio":1,"timelineIds":[timeline],"timelineNames":["Timeline 01"]}],"layoutOrientation":1}).to_string(),
        )?;
        fs::write(
            tmp.join("Timelines/project.json"),
            json!({"config":{"color_space":-1,"hdr_vivid":false,"mixed_track_mode_on":false,"render_index_track_mode_on":false,"use_float_render":false},
                "create_time":now,"id":uid(),"main_timeline_id":timeline,
                "timelines":[{"create_time":now,"id":timeline,"is_marked_delete":false,"name":"Timeline 01","update_time":now}],
                "update_time":now,"version":0})
            .to_string(),
        )?;
        let s = now / 1_000_000;
        fs::write(tmp.join("draft_settings"), format!("[General]\ndraft_create_time={s}\ndraft_last_edit_time={s}\nreal_edit_keys=1\nreal_edit_seconds=0\n"))?;
        fs::rename(&tmp, &dir)?;
        Ok(())
    };
    build().map_err(|e| {
        let _ = fs::remove_dir_all(&tmp);
        e.context("could not create the project")
    })?;

    write_atomic(&list_path, &serde_json::to_vec(&list)?)?;
    Project::load(name)
}

pub fn ratio(w: u32, h: u32) -> &'static str {
    let r = f64::from(w) / f64::from(h);
    [("16:9", 16.0 / 9.0), ("9:16", 9.0 / 16.0), ("1:1", 1.0), ("4:3", 4.0 / 3.0), ("3:4", 0.75), ("4:5", 0.8), ("5:4", 1.25), ("2:1", 2.0)]
        .into_iter()
        .find(|(_, v)| (r - v).abs() < 0.005)
        .map_or("original", |x| x.0)
}
