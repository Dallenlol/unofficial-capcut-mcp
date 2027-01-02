//! CapCut desktop control for Claude and other AI agents, over MCP on stdin/stdout.

mod app;
mod beats;
mod color;
mod draft;
mod edit;
mod effects;
mod media;
mod os;
mod plan;
mod read;
mod speech;

use anyhow::{Result, anyhow, ensure};
use base64::{Engine, prelude::BASE64_STANDARD};
use draft::Project;
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::*,
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone)]
struct Server {
    tool_router: ToolRouter<Self>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Name {
    /// Project name, exactly as list_projects shows it.
    project: String,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Plan {
    /// The user's own answer. Leave it out to find out what is known.
    has_pro: Option<bool>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Create {
    name: String,
    /// 1080 x 1920 is a vertical reel; 1920 x 1080 is widescreen.
    width: u32,
    height: u32,
    /// 24, 25, 30, 50 or 60.
    fps: f64,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ApplyEdits {
    project: String,
    /// The revision from read_timeline, create_project or the last apply_edits. If the project has changed since,
    /// nothing is written.
    revision: String,
    /// Done in order. If one fails, none are saved.
    edits: Vec<edit::Edit>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Undo {
    project: String,
    /// A backup from list_backups. Leave out to undo the last save.
    backup: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Beat {
    /// Full path of a song, or a video with music.
    path: String,
    /// Where in the file to start listening, in seconds (default 0).
    from: Option<f64>,
    /// Where to stop (default two minutes after `from`).
    to: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Analyze {
    /// Full path.
    path: String,
    /// Sound below this counts as silence (default -35).
    silence_db: Option<f64>,
    /// Shortest silence to report, in seconds (default 0.4).
    min_silence: Option<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Transcribe {
    /// Full path to a video or sound file.
    path: String,
    /// Two-letter code such as "en". Leave out to detect it.
    language: Option<String>,
    /// Names and terms likely to be said, so they are spelled right.
    vocabulary: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Stills {
    path: String,
    /// Times in seconds, up to 12.
    times: Vec<f64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Effects {
    /// transition, filter, effect, sticker, text_effect, font, clip_in, clip_out, clip_combo, text_in, text_out, text_loop or text_caption.
    kind: String,
    /// Part of a name, to narrow the list.
    search: Option<String>,
    /// Only what can be used right now: already downloaded, and free unless the user has Pro.
    #[serde(default)]
    ready_only: bool,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Operate {
    /// Done in order.
    steps: Vec<app::Act>,
}

/// Runs file work off the async threads and turns errors into a readable tool error.
async fn run(f: impl FnOnce() -> Result<Vec<ContentBlock>> + Send + 'static) -> CallToolResult {
    match tokio::task::spawn_blocking(f).await {
        Ok(Ok(c)) => CallToolResult::success(c),
        Ok(Err(e)) => CallToolResult::error(vec![ContentBlock::text(format!("{e:#}"))]),
        Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("internal error: {e}"))]),
    }
}

fn text(v: Value) -> Result<Vec<ContentBlock>> {
    Ok(vec![ContentBlock::text(v.to_string())])
}

#[tool_router(router = tool_router)]
impl Server {
    #[tool(description = "Whether the user has CapCut Pro. Call it once before editing. Without Pro, edits that use Pro items are refused, because CapCut may not export them. If the answer is unknown, ask the user and call this again with has_pro; it is remembered.")]
    async fn capcut_plan(&self, p: Parameters<Plan>) -> CallToolResult {
        run(move || {
            match p.0.has_pro {
                Some(pro) => plan::save(if pro { "pro" } else { "free" })?,
                // Only a hint, so a missing permission mustn't get in the way.
                None => drop(app::learn_plan()),
            }
            let from = if plan::user_said() { "the user said so" } else { "CapCut's window" };
            text(match plan::has_pro() {
                Some(pro) => json!({"pro": pro, "from": from}),
                None => json!({"pro": null, "next": "ask the user whether they have CapCut Pro, then call capcut_plan with has_pro"}),
            })
        })
        .await
    }

    #[tool(description = "List CapCut projects, newest first, and whether each is open in CapCut.")]
    async fn list_projects(&self) -> CallToolResult {
        run(|| text(draft::list()?)).await
    }

    #[tool(description = "Make a new empty CapCut project. CapCut must be closed.")]
    async fn create_project(&self, p: Parameters<Create>) -> CallToolResult {
        run(move || {
            let _turn = draft::take_turn("projects")?;
            let c = p.0;
            let p = draft::create(&c.name, c.width, c.height, c.fps)?;
            text(json!({"project": p.name, "revision": p.revision}))
        })
        .await
    }

    #[tool(description = "Read a project's timeline: every track, clip, caption, grade, keyframe and transition, with the ids and the revision apply_edits needs. A keyframe time below 0 is in a part of the clip that was trimmed off.")]
    async fn read_timeline(&self, p: Parameters<Name>) -> CallToolResult {
        run(move || {
            let p = Project::load(&p.0.project)?;
            let mut v = read::timeline(&p.doc);
            v["revision"] = json!(p.revision);
            v["open_in_capcut"] = json!(draft::is_open(&p.dir)?);
            text(v)
        })
        .await
    }

    #[tool(description = "Edit a timeline: add, cut, move, trim, caption, animate, grade and join clips. All edits are saved together or not at all, and the version before is backed up. The project must not be open in CapCut.")]
    async fn apply_edits(&self, p: Parameters<ApplyEdits>) -> CallToolResult {
        run(move || {
            let _turn = draft::take_turn("projects")?;
            let a = p.0;
            let mut p = Project::load(&a.project)?;
            ensure!(p.revision == a.revision, "\"{}\" has changed since you read it (someone may have edited it in CapCut). Call read_timeline again", p.name);
            let out = edit::apply(&mut p.doc, &a.edits)?;
            let (backup, more) = p.save()?;
            let warnings: Vec<String> = out.warnings.into_iter().chain(more).collect();
            text(json!({"revision": p.revision, "seconds": p.doc["duration"].as_f64().unwrap_or(0.0) / 1e6, "new_ids": out.aliases, "warnings": warnings, "backup": backup}))
        })
        .await
    }

    #[tool(description = "Undo this tool's last save, or go back to a chosen backup. Undoing twice redoes. It refuses if the user has changed the project by hand since, unless you name a backup.")]
    async fn undo(&self, p: Parameters<Undo>) -> CallToolResult {
        run(move || {
            let _turn = draft::take_turn("projects")?;
            let u = p.0;
            let mut p = Project::load(&u.project)?;
            if u.backup.is_none() {
                let last = p.last_written().ok_or_else(|| anyhow!("this tool hasn't saved \"{}\" yet, so there is nothing to undo", p.name))?;
                let theirs = read::changes(&read::timeline(&last), &read::timeline(&p.doc));
                ensure!(theirs == read::changes(&Value::Null, &Value::Null), "the user has changed \"{}\" by hand since the last save, and undo would lose that. Ask them first; then pick a backup from list_backups", p.name);
            }
            let (id, warnings) = p.restore(u.backup.as_deref())?;
            text(json!({"restored": id, "revision": p.revision, "warnings": warnings}))
        })
        .await
    }

    #[tool(description = "List a project's backups, oldest first. The number is when it was made, in microseconds since 1970.")]
    async fn list_backups(&self, p: Parameters<Name>) -> CallToolResult {
        run(move || text(json!(Project::load(&p.0.project)?.backups()))).await
    }

    #[tool(description = "What the user changed by hand in CapCut since this tool last saved the project. Read this before editing again, and keep their changes.")]
    async fn changes_since_last_save(&self, p: Parameters<Name>) -> CallToolResult {
        run(move || {
            let p = Project::load(&p.0.project)?;
            let old = p.last_written().ok_or_else(|| anyhow!("this tool hasn't saved \"{}\" yet, so there is nothing to compare with", p.name))?;
            text(read::changes(&read::timeline(&old), &read::timeline(&p.doc)))
        })
        .await
    }

    #[tool(description = "Length, size, frame rate, shot changes and silences of a video, photo or sound file.")]
    async fn analyze_media(&self, p: Parameters<Analyze>) -> CallToolResult {
        run(move || text(media::analyze(&p.0.path, p.0.silence_db.unwrap_or(-35.0), p.0.min_silence.unwrap_or(0.4))?)).await
    }

    #[tool(description = "The beat of a piece of music: tempo, every beat, a guess at the bars, and the strongest hits, in seconds of the file. Use it before cutting to music, so clips change on a beat. On the timeline a beat is at: at + (beat - source_in) / speed.")]
    async fn find_beats(&self, p: Parameters<Beat>) -> CallToolResult {
        run(move || text(beats::find(&p.0.path, p.0.from.unwrap_or(0.0), p.0.to)?)).await
    }

    #[tool(description = "Write out what is said in a file, with [word, start, end] in seconds of the source file for each word. Runs on this computer. Use it for captions and for cutting on speech. To caption a trimmed or sped-up clip, convert with: at + (word time - source_in) / speed.")]
    async fn transcribe(&self, p: Parameters<Transcribe>) -> CallToolResult {
        run(move || text(speech::transcribe(&p.0.path, p.0.language.as_deref(), p.0.vocabulary.as_deref())?)).await
    }

    #[tool(description = "Look at a video or photo: returns small stills at the times you ask for.")]
    async fn view_media(&self, p: Parameters<Stills>) -> CallToolResult {
        run(move || {
            let shots = media::stills(&p.0.path, &p.0.times)?;
            Ok(p.0.times.iter().zip(shots).flat_map(|(t, s)| [ContentBlock::text(format!("{t}s")), ContentBlock::image(BASE64_STANDARD.encode(s), "image/jpeg")]).collect())
        })
        .await
    }

    #[tool(description = "CapCut's own library: transitions, filters, effects, stickers, text effects, fonts and animations. Shows the name, whether it needs Pro, whether it is downloaded and ready to use, and an effect's settings. At most 200 at a time, ready and free ones first.")]
    async fn list_effects(&self, p: Parameters<Effects>) -> CallToolResult {
        run(move || {
            let want = p.0.search.unwrap_or_default().to_lowercase();
            let v: Vec<Value> = effects::all(&p.0.kind)?
                .into_iter()
                .filter(|e| e.name.to_lowercase().contains(&want) && (!p.0.ready_only || (e.ready && (!e.pro || plan::has_pro() == Some(true)))))
                .take(200)
                .map(|e| {
                    let mut v = json!({"name": e.name, "id": e.id, "pro": e.pro, "ready": e.ready});
                    if !e.settings.is_empty() {
                        v["settings"] = e.settings.iter().map(|s| (s.0.clone(), json!((s.1 * 100.0).round()))).collect::<serde_json::Map<_, _>>().into();
                    }
                    v
                })
                .collect();
            text(json!(v))
        })
        .await
    }

    #[tool(description = "Open a project in CapCut so the user can see it, or so it can be exported. If another project is open, CapCut saves it and restarts.")]
    async fn open_project(&self, p: Parameters<Name>) -> CallToolResult {
        run(move || {
            let _turn = draft::take_turn("mouse")?;
            app::open_project(&p.0.project)?;
            text(json!({"open": p.0.project}))
        })
        .await
    }

    #[tool(description = "Quit CapCut, saving the open project. Do this before create_project, or before editing a project that is open.")]
    async fn close_capcut(&self) -> CallToolResult {
        run(|| {
            let _turn = draft::take_turn("mouse")?;
            app::close()?;
            text(json!({"closed": true}))
        })
        .await
    }

    #[tool(description = "Export a project to a video file with the settings CapCut used last, and return the file's path. Opens the project first if needed. It never posts or shares anything.")]
    async fn export_project(&self, p: Parameters<Name>) -> CallToolResult {
        run(move || {
            let _turn = draft::take_turn("mouse")?;
            text(json!({"file": app::export(&p.0.project)?}))
        })
        .await
    }

    #[tool(description = "See CapCut's window, starting CapCut if it isn't running: a picture 1400 wide, and the named things on it with their positions, for operate_capcut.")]
    async fn look_at_capcut(&self) -> CallToolResult {
        run(|| {
            let _turn = draft::take_turn("mouse")?;
            let (picture, named) = app::look()?;
            Ok(vec![ContentBlock::image(BASE64_STANDARD.encode(picture), "image/jpeg"), ContentBlock::text(named.to_string())])
        })
        .await
    }

    #[tool(description = "Click, drag, scroll, type and press keys in CapCut, for anything the other tools don't cover. Prefer apply_edits: it is faster and exact. Unless the user set CAPCUT_HEADLESS to 0, this uses a pointer of its own while CapCut stays in the background, so the user can keep working. In the background you can't type, right-click, or drag media in from the bin; use apply_edits instead. Call look_at_capcut first and after. Never sign in, buy, spend credits, update CapCut, share or publish without the user asking for it.")]
    async fn operate_capcut(&self, p: Parameters<Operate>) -> CallToolResult {
        run(move || {
            let _turn = draft::take_turn("mouse")?;
            app::operate(&p.0.steps)?;
            text(json!({"done": p.0.steps.len()}))
        })
        .await
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "capcut-mcp",
    instructions = "Edits real CapCut desktop projects the user can open and adjust by hand. Look at the footage first (analyze_media, view_media), then create_project or read_timeline, then apply_edits. CapCut must be closed to create a project, and a project must be closed in CapCut to edit it. If the user has worked on a project since, call changes_since_last_save and keep what they did. Call capcut_plan before the first edit, so you only use what the user's CapCut allows. \
For captions, transcribe the voice, group the words into short lines, and give add_captions each line's `words` so word-by-word caption styles follow the voice. \
To rebuild the style of another video, analyze_media it for the cuts, transcribe it, view_media a frame from every shot, write down the pace, framing, text and moves, then make the same choices with the user's own footage. \
To see the result, open_project and look_at_capcut."
)]
impl ServerHandler for Server {}

#[tokio::main]
async fn main() -> Result<()> {
    let server = Server { tool_router: Server::tool_router() };
    server.serve(rmcp::transport::stdio()).await?.waiting().await?;
    Ok(())
}
