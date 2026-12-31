//! Operates the CapCut app itself, for what a project file can't do: opening a project, exporting, and any other button.
//! It has a pointer of its own, so the user can keep working, and needs macOS's Accessibility permission.

use crate::{draft, media, plan};
use anyhow::{Context, Result, anyhow, bail, ensure};
use core_foundation::{
    array::CFArray,
    base::{CFType, CFTypeRef, TCFType},
    boolean::CFBoolean,
    dictionary::{CFDictionary, CFDictionaryRef},
    number::CFNumber,
    string::{CFString, CFStringRef},
};
use core_graphics::{
    event::{CGEvent, CGEventFlags, CGEventType, CGMouseButton, EventField, ScrollEventUnit},
    event_source::{CGEventSource, CGEventSourceStateID},
    geometry::{CGPoint, CGRect, CGSize},
    window::{self, CGWindowID},
};
use foreign_types::ForeignType;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};

/// Whether CapCut stays behind the user's other windows. On unless the MCP settings say otherwise.
static HEADLESS: LazyLock<bool> = LazyLock::new(|| !matches!(std::env::var("CAPCUT_HEADLESS").unwrap_or_default().to_lowercase().as_str(), "0" | "false" | "off" | "no"));
/// The field of an event that says which window it belongs to. Apple doesn't document it.
const WINDOW_NUMBER: u32 = 51;
/// Apple doesn't document this function either, so look for it instead of failing to start without it.
static SET_WINDOW_LOCATION: LazyLock<Option<unsafe extern "C" fn(*mut c_void, CGPoint)>> = LazyLock::new(|| {
    let f = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"CGEventSetWindowLocation".as_ptr()) };
    (!f.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, unsafe extern "C" fn(*mut c_void, CGPoint)>(f) })
});
/// Where this tool's own pointer is.
static POINTER: Mutex<CGPoint> = Mutex::new(CGPoint { x: 0.0, y: 0.0 });

const BUNDLE: &str = "com.lemon.lvoverseas";
/// Pictures of the window are this wide, and click positions use the same scale.
const VIEW: f64 = 1400.0;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: CFStringRef;
    fn AXIsProcessTrustedWithOptions(options: CFTypeRef) -> bool;
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementCopyAttributeValue(element: CFTypeRef, name: CFStringRef, value: *mut CFTypeRef) -> i32;
    fn AXUIElementSetAttributeValue(element: CFTypeRef, name: CFStringRef, value: CFTypeRef) -> i32;
    fn AXUIElementPerformAction(element: CFTypeRef, name: CFStringRef) -> i32;
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    fn AXValueGetValue(value: CFTypeRef, kind: u32, out: *mut c_void) -> bool;
}

/// One thing on CapCut's screen, in screen points.
struct Item {
    role: String,
    names: Vec<String>,
    at: CGPoint,
    size: CGSize,
}

impl Item {
    fn is(&self, name: &str) -> bool {
        self.names.iter().any(|n| n == name)
    }
    fn centre(&self) -> CGPoint {
        CGPoint::new(self.at.x + self.size.width / 2.0, self.at.y + self.size.height / 2.0)
    }
}

fn permitted() -> Result<()> {
    let ask = CFDictionary::from_CFType_pairs(&[(unsafe { CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt) }, CFBoolean::true_value())]);
    ensure!(
        unsafe { AXIsProcessTrustedWithOptions(ask.as_CFTypeRef()) },
        "macOS hasn't allowed this yet. The user has to turn on the app that runs this server (such as Claude or Terminal) in System Settings > Privacy & Security > Accessibility, then try again"
    );
    Ok(())
}

fn get(e: &CFType, name: &str) -> Option<CFType> {
    let mut v: CFTypeRef = std::ptr::null();
    let code = unsafe { AXUIElementCopyAttributeValue(e.as_CFTypeRef(), CFString::new(name).as_concrete_TypeRef(), &raw mut v) };
    (code == 0 && !v.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(v) })
}

fn words(e: &CFType, name: &str) -> Option<String> {
    get(e, name)?.downcast::<CFString>().map(|s| s.to_string()).filter(|s| !s.is_empty())
}

fn list(e: &CFType, name: &str) -> Vec<CFType> {
    let Some(a) = get(e, name).and_then(|v| v.downcast::<CFArray>()) else { return vec![] };
    a.iter().map(|p| unsafe { CFType::wrap_under_get_rule((*p).cast()) }).collect()
}

fn place(e: &CFType) -> Option<(CGPoint, CGSize)> {
    let (at, size) = (get(e, "AXPosition")?, get(e, "AXSize")?);
    let (mut p, mut s) = (CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
    let ok = unsafe { AXValueGetValue(at.as_CFTypeRef(), 1, (&raw mut p).cast()) && AXValueGetValue(size.as_CFTypeRef(), 2, (&raw mut s).cast()) };
    ok.then_some((p, s))
}

fn pid() -> Result<i32> {
    let out = Command::new("/usr/bin/pgrep").args(["-x", "CapCut"]).output()?;
    String::from_utf8_lossy(&out.stdout).lines().next().and_then(|l| l.trim().parse().ok()).ok_or_else(|| anyhow!("CapCut isn't running"))
}

fn app() -> Result<CFType> {
    Ok(unsafe { CFType::wrap_under_create_rule(AXUIElementCreateApplication(pid()?)) })
}

/// CapCut's windows, front to back. macOS leaves out windows on another desktop, such as when the user is in a full-screen app,
/// but still names the one CapCut is using and its main one.
fn windows(app: &CFType) -> Vec<CFType> {
    let here = list(app, "AXWindows");
    if !here.is_empty() {
        return here;
    }
    let mut away: Vec<CFType> = ["AXFocusedWindow", "AXMainWindow"].iter().filter_map(|n| get(app, n)).collect();
    away.dedup();
    away
}

fn in_front(app: &CFType) -> bool {
    get(app, "AXFrontmost").and_then(|v| v.downcast::<CFBoolean>()).is_some_and(bool::from)
}

/// CapCut in the background ignores its title bar and the keyboard. Say so, instead of pretending it worked.
fn guard(at: Option<CGPoint>) -> Result<()> {
    if in_front(&app()?) {
        return Ok(());
    }
    let title_bar = window()?.0.y..window()?.0.y + 34.0;
    match at {
        Some(p) if title_bar.contains(&p.y) => bail!("buttons in CapCut's title bar don't work while it is in the background. To export, use export_project. For the others, set CAPCUT_HEADLESS to 0 in the MCP settings"),
        None => bail!("stopped: CapCut isn't in front any more, so it doesn't hear the keyboard"),
        Some(_) => Ok(()),
    }
}

/// Everything CapCut shows, outermost first.
fn items() -> Result<Vec<Item>> {
    let mut out = vec![];
    let mut todo = windows(&app()?);
    todo.reverse();
    while let Some(element) = todo.pop() {
        let mut kids = list(&element, "AXChildren");
        kids.reverse();
        todo.extend(kids);
        if let Some((at, size)) = place(&element) {
            let mut names: Vec<String> = ["AXTitle", "AXDescription", "AXValue", "AXIdentifier"].iter().filter_map(|a| words(&element, a)).collect();
            // Long internal class names, which say nothing on their own.
            names.retain(|n| !n.starts_with("EMGuiApplication."));
            names.dedup();
            out.push(Item { role: words(&element, "AXRole").unwrap_or_default(), names, at, size });
        }
        ensure!(out.len() < 20_000, "CapCut's window has too many parts to read");
    }
    Ok(out)
}

/// Waits until `find` picks something out of CapCut's screen.
fn wait<T>(seconds: u64, what: &str, find: impl Fn(&[Item]) -> Option<T>) -> Result<T> {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(t) = find(&items()?) {
            return Ok(t);
        }
        ensure!(Instant::now() < end, "waited {seconds} seconds for {what}, but it didn't appear. Call look_at_capcut to see what is on screen");
        sleep(Duration::from_millis(250));
    }
}

/// CapCut's windows on screen, front to back. When they are on another desktop, the ones `windows` gives.
fn on_screen() -> Result<Vec<(CGWindowID, CGRect)>> {
    let mut here = listed(window::kCGWindowListOptionOnScreenOnly)?;
    if !elsewhere(&here) {
        return Ok(here);
    }
    // The full list also has windows CapCut has hidden, with nothing to tell them apart.
    let all = listed(window::kCGWindowListOptionAll)?;
    let same = |r: &CGRect, (p, s): (CGPoint, CGSize)| [r.origin.x - p.x, r.origin.y - p.y, r.size.width - s.width, r.size.height - s.height].iter().all(|d| d.abs() < 2.0);
    here.extend(windows(&app()?).iter().filter_map(place).filter_map(|w| all.iter().find(|(_, r)| same(r, w)).copied()));
    Ok(here)
}

/// Whether CapCut is on another desktop. A tooltip can still be listed there without the window it belongs to.
fn elsewhere(here: &[(CGWindowID, CGRect)]) -> bool {
    !here.iter().any(|(_, r)| r.size.width * r.size.height > 200_000.0)
}

fn listed(which: window::CGWindowListOption) -> Result<Vec<(CGWindowID, CGRect)>> {
    use window::{kCGNullWindowID, kCGWindowBounds, kCGWindowListExcludeDesktopElements, kCGWindowNumber, kCGWindowOwnerPID};
    let ours = i64::from(pid()?);
    let info = window::copy_window_info(which | kCGWindowListExcludeDesktopElements, kCGNullWindowID).context("macOS didn't list the windows")?;
    Ok(info
        .iter()
        .filter_map(|w| {
            let w: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_get_rule((*w) as CFDictionaryRef) };
            let value = |k: CFStringRef| w.find(unsafe { CFString::wrap_under_get_rule(k) }).map(|v| (*v).clone());
            let number = |k| value(k)?.downcast::<CFNumber>()?.to_i64();
            let bounds = CGRect::from_dict_representation(&value(unsafe { kCGWindowBounds })?.downcast::<CFDictionary>()?)?;
            // Tiny windows are helpers nobody can see.
            (number(unsafe { kCGWindowOwnerPID })? == ours && bounds.size.width * bounds.size.height > 400.0).then_some((number(unsafe { kCGWindowNumber })? as CGWindowID, bounds))
        })
        .collect())
}

/// Gets CapCut ready to be used: running with a window, and in front unless working in the background.
fn front() -> Result<()> {
    permitted()?;
    let ready = || app().is_ok_and(|a| !windows(&a).is_empty() && (*HEADLESS || in_front(&a)));
    // Leave it alone when it is ready, because activating an app closes its menus.
    if ready() {
        return Ok(());
    }
    stay_behind(|| {
        let how: &[&str] = if *HEADLESS { &["-g", "-b", BUNDLE] } else { &["-b", BUNDLE] };
        ensure!(Command::new("/usr/bin/open").args(how).status()?.success(), "CapCut could not be opened. Is it installed?");
        let end = Instant::now() + Duration::from_secs(30);
        while !ready() {
            ensure!(Instant::now() < end, "CapCut didn't open a window");
            sleep(Duration::from_millis(100));
        }
        sleep(Duration::from_millis(200));
        Ok(())
    })
}

/// CapCut's biggest window: the editor, or the home page.
fn window() -> Result<(CGPoint, CGSize)> {
    windows(&app()?)
        .iter()
        .filter_map(place)
        .max_by(|a, b| (a.1.width * a.1.height).total_cmp(&(b.1.width * b.1.height)))
        .ok_or_else(|| anyhow!("CapCut has no window open"))
}

fn source() -> Result<CGEventSource> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|()| anyhow!("macOS refused mouse control"))
}

/// Notes every move and press in the file CAPCUT_TRACE names, so a screen recording can show where the pointer was.
fn trace(e: &CGEvent) {
    let Some(file) = std::env::var_os("CAPCUT_TRACE") else { return };
    // A key press carries the user's own mouse position, which is nobody's business.
    let key = matches!(e.get_type(), CGEventType::KeyDown | CGEventType::KeyUp);
    let at = if key { cursor().unwrap_or(CGPoint::new(0.0, 0.0)) } else { e.location() };
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    if let Ok(mut f) = std::fs::File::options().create(true).append(true).open(file) {
        let _ = writeln!(f, "{}", json!({"t": now, "x": at.x, "y": at.y, "event": e.get_type() as u32}));
    }
}

/// Straight to CapCut, so the user's own mouse and keyboard stay theirs.
fn send(e: &CGEvent) -> Result<()> {
    let mouse = !matches!(e.get_type(), CGEventType::KeyDown | CGEventType::KeyUp);
    if mouse {
        let at = e.location();
        // macOS works these out for a real mouse. Here CapCut has to be told which window it is, and where in that window.
        let (id, r) = on_screen()?.into_iter().find(|w| w.1.contains(&at)).context("that spot isn't in a CapCut window")?;
        for field in [WINDOW_NUMBER, EventField::MOUSE_EVENT_WINDOW_UNDER_MOUSE_POINTER, EventField::MOUSE_EVENT_WINDOW_UNDER_MOUSE_POINTER_THAT_CAN_HANDLE_THIS_EVENT] {
            e.set_integer_value_field(field, i64::from(id));
        }
        e.set_integer_value_field(EventField::MOUSE_EVENT_SUB_TYPE, 3);
        // Keys the user is holding in their own app don't count.
        e.set_flags(CGEventFlags::empty());
        let place = SET_WINDOW_LOCATION.context("this version of macOS doesn't allow clicks that leave the user's mouse alone")?;
        unsafe { place(e.as_ptr().cast(), CGPoint::new(at.x - r.origin.x, at.y - r.origin.y)) };
        *POINTER.lock().map_err(|_| anyhow!("an earlier click crashed; restart the CapCut MCP"))? = at;
    }
    trace(e);
    e.post_to_pid(pid()?);
    Ok(())
}

fn event(kind: CGEventType, at: CGPoint, button: CGMouseButton, clicks: i64) -> Result<CGEvent> {
    let e = CGEvent::new_mouse_event(source()?, kind, at, button).map_err(|()| anyhow!("macOS refused a mouse event"))?;
    e.set_integer_value_field(EventField::MOUSE_EVENT_CLICK_STATE, clicks);
    Ok(e)
}

/// Presses, runs `held`, and always lets go again.
fn hold(at: CGPoint, button: CGMouseButton, clicks: i64, up_at: CGPoint, held: impl FnOnce() -> Result<()>) -> Result<()> {
    let (down, up) = match button {
        CGMouseButton::Right => (CGEventType::RightMouseDown, CGEventType::RightMouseUp),
        _ => (CGEventType::LeftMouseDown, CGEventType::LeftMouseUp),
    };
    // Both are made first, so the button can't be left down.
    let (down, up) = (event(down, at, button, clicks)?, event(up, up_at, button, clicks)?);
    guard(Some(at))?;
    send(&down)?;
    let done = held();
    let up = send(&up);
    sleep(Duration::from_millis(12));
    done.and(up)
}

fn cursor() -> Result<CGPoint> {
    POINTER.lock().map(|p| *p).map_err(|_| anyhow!("an earlier click crashed; restart the CapCut MCP"))
}

/// Moves smoothly, because CapCut ignores drags that jump.
fn glide(to: CGPoint, kind: CGEventType) -> Result<()> {
    let from = cursor()?;
    let from = if !on_screen()?.iter().any(|w| w.1.contains(&from)) { to } else { from };
    let steps = ((to.x - from.x).hypot(to.y - from.y) / 30.0).clamp(4.0, 30.0) as i32;
    for i in 1..=steps {
        let f = f64::from(i) / f64::from(steps);
        let f = f * f * (3.0 - 2.0 * f);
        send(&event(kind, CGPoint::new(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f), CGMouseButton::Left, 0)?)?;
        sleep(Duration::from_millis(12));
    }
    Ok(())
}

fn click(at: CGPoint, button: CGMouseButton, times: i64) -> Result<()> {
    glide(at, CGEventType::MouseMoved)?;
    for n in 1..=times {
        hold(at, button, n, at, || {
            sleep(Duration::from_millis(40));
            Ok(())
        })?;
    }
    Ok(())
}

fn scroll(at: CGPoint, lines: i32) -> Result<()> {
    glide(at, CGEventType::MouseMoved)?;
    guard(Some(at))?;
    let e = CGEvent::new_scroll_event(source()?, ScrollEventUnit::LINE, 1, -lines, 0, 0).map_err(|()| anyhow!("macOS refused to scroll"))?;
    // macOS starts it off at the user's own mouse.
    e.set_location(at);
    send(&e)?;
    Ok(())
}

/// The app in front, according to macOS. CapCut itself is slow to answer while it is loading.
fn front_pid() -> Option<i32> {
    let ask = |args: &[&str]| Command::new("/usr/bin/lsappinfo").args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let front = ask(&["front"])?;
    ask(&["info", "-only", "pid", front.trim()])?.split_once("pid = ")?.1.split_whitespace().next()?.parse().ok()
}

/// Whether the user pressed their real mouse or the Command key just now. Events this tool sends to CapCut don't count.
fn user_acted() -> bool {
    const HARDWARE: i32 = 1;
    const MOUSE_DOWN: u32 = 1;
    const MODIFIER_KEY: u32 = 12;
    [MOUSE_DOWN, MODIFIER_KEY].iter().any(|k| unsafe { CGEventSourceSecondsSinceLastEventType(HARDWARE, *k) } < 0.5)
}

/// CapCut pushes itself to the front when it starts, when a project opens and after some clicks. Gives the front back to the user's app
/// each time, unless the user went to CapCut themself.
fn stay_behind<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    let Some(theirs) = front_pid().filter(|p| *HEADLESS && pid().ok() != Some(*p)) else { return work() };
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    std::thread::spawn(move || {
        // Longer than the work, because CapCut can be a second late.
        let mut end = None;
        while end.is_none_or(|e| Instant::now() < e) {
            if front_pid().is_some_and(|p| pid().ok() == Some(p)) {
                if user_acted() {
                    return;
                }
                unsafe {
                    let them = CFType::wrap_under_create_rule(AXUIElementCreateApplication(theirs));
                    AXUIElementSetAttributeValue(them.as_CFTypeRef(), CFString::new("AXFrontmost").as_concrete_TypeRef(), CFBoolean::true_value().as_CFTypeRef());
                }
            }
            sleep(Duration::from_millis(10));
            if end.is_none() && finished.load(Ordering::Relaxed) {
                end = Some(Instant::now() + Duration::from_secs(2));
            }
        }
    });
    let result = work();
    done.store(true, Ordering::Relaxed);
    result
}

pub fn open_project(name: &str) -> Result<()> {
    stay_behind(|| {
        open(name)?;
        learn_plan()
    })
}

/// Whether CapCut offers Pro for sale, which it does in its title bar to people without it. That button is the only one there without a name.
/// None when the editor isn't open.
fn sells_pro(all: &[Item]) -> Option<bool> {
    let export = all.iter().find(|i| i.is("MainWindowTitleBarExportBtn"))?;
    Some(all.iter().any(|i| i.role == "AXButton" && i.names.is_empty() && i.size.width > 60.0 && i.at.x < export.at.x && (i.at.y - export.at.y).abs() < 10.0))
}

/// Finds out from CapCut's window whether the user has Pro, unless they already said.
pub fn learn_plan() -> Result<()> {
    if plan::user_said() || !draft::capcut_running()? {
        return Ok(());
    }
    // The button carries a price, which can take a moment to arrive.
    for _ in 0..6 {
        match sells_pro(&items()?) {
            None => return Ok(()),
            Some(true) => return plan::seen(true),
            Some(false) => sleep(Duration::from_millis(500)),
        }
    }
    plan::seen(false)
}

fn open(name: &str) -> Result<()> {
    let dir = draft::dir_of(name)?;
    front()?;
    if draft::is_open(&dir)? {
        return Ok(());
    }
    let editor = |all: &[Item]| all.iter().any(|i| i.is("MainWindowTitleBarExportBtn")).then_some(());
    if editor(&items()?).is_some() {
        // Another project is open. Quitting saves it and brings back the home page.
        close()?;
        front()?;
    }
    wait(20, "CapCut's home page", |all| all.iter().any(|i| i.is("HomePageDraft")).then_some(()))?;
    // Pressing the project's picture opens it. The newest come first; older ones need scrolling to.
    let label = format!("HomePageDraftTitle:{name}");
    let (at, size) = window()?;
    let mut tile = None;
    for _ in 0..40 {
        let all = items()?;
        tile = all.iter().find(|i| i.is(&label)).and_then(|l| {
            let above = |i: &&Item| i.is("HomePageDraft") && (i.at.x..i.at.x + i.size.width).contains(&l.at.x) && i.centre().y < l.at.y;
            all.iter().filter(above).max_by(|a, b| a.at.y.total_cmp(&b.at.y)).map(Item::centre)
        });
        if tile.is_some() {
            break;
        }
        scroll(CGPoint::new(at.x + size.width * 0.6, at.y + size.height * 0.85), 5)?;
        sleep(Duration::from_millis(250));
    }
    click(tile.ok_or_else(|| anyhow!("\"{name}\" isn't on CapCut's home page. Call look_at_capcut to see what is"))?, CGMouseButton::Left, 1)?;
    wait(30, "the editor", editor)?;
    ensure!(draft::is_open(&dir)?, "CapCut opened something other than \"{name}\"");
    Ok(())
}

/// Presses File > Export, found by its shortcut, which is the same in every language.
fn export_menu() -> Result<()> {
    let mut todo = list(&get(&app()?, "AXMenuBar").context("CapCut has no menu bar")?, "AXChildren");
    while let Some(e) = todo.pop() {
        if words(&e, "AXMenuItemCmdChar").as_deref() == Some("E") {
            unsafe { AXUIElementPerformAction(e.as_CFTypeRef(), CFString::new("AXPress").as_concrete_TypeRef()) };
            return Ok(());
        }
        todo.extend(list(&e, "AXChildren"));
    }
    bail!("CapCut's Export menu item wasn't found")
}

/// Closes the export window, which blocks everything else. After an export its other button is Share.
fn close_export_window() -> Result<()> {
    let all = items()?;
    let shows = |name| all.iter().any(|i| i.is(name));
    let way_out = if shows("publish_pc_btn") { "automationcloseBtn" } else if shows("ExportOkBtn") { "automationcancel" } else { return Ok(()) };
    if let Some(b) = all.iter().find(|i| i.is(way_out)) {
        click(b.centre(), CGMouseButton::Left, 1)?;
        sleep(Duration::from_millis(500));
    }
    Ok(())
}

/// Quits CapCut the normal way, which saves the open project.
pub fn close() -> Result<()> {
    if !draft::capcut_running()? {
        return Ok(());
    }
    permitted()?;
    close_export_window()?;
    let bar = get(&app()?, "AXMenuBar").context("CapCut has no menu bar")?;
    // The app menu is the second one, after Apple's, and Quit is its last item.
    let quit = list(&bar, "AXChildren").get(1).and_then(|m| list(m, "AXChildren").first().cloned()).and_then(|m| list(&m, "AXChildren").pop());
    let quit = quit.context("CapCut's Quit menu wasn't found")?;
    unsafe { AXUIElementPerformAction(quit.as_CFTypeRef(), CFString::new("AXPress").as_concrete_TypeRef()) };
    let end = Instant::now() + Duration::from_secs(20);
    while draft::capcut_running()? {
        ensure!(Instant::now() < end, "CapCut is still running. It may be asking something; call look_at_capcut");
        sleep(Duration::from_millis(200));
    }
    Ok(())
}

/// Photographs CapCut's own windows one by one and stacks them, so nothing else on the user's screen can be in the picture.
fn picture(dir: &Path, corner: CGPoint, k: f64) -> Result<Vec<u8>> {
    let mut windows = on_screen()?;
    windows.reverse();
    // The biggest is the page the others are laid on.
    let area = |r: &CGRect| r.size.width * r.size.height;
    let main = (0..windows.len()).max_by(|a, b| area(&windows[*a].1).total_cmp(&area(&windows[*b].1))).context("CapCut has no window on screen")?;
    let main = windows.remove(main);
    windows.insert(0, main);
    let mut join = Command::new(media::tool("ffmpeg"));
    join.args(["-v", "error", "-nostdin"]);
    let mut filter = String::new();
    for (n, (id, r)) in windows.iter().enumerate() {
        let file = dir.join(format!("{n}.png"));
        let shot = Command::new("/usr/sbin/screencapture").args(["-x", "-o", "-a", &format!("-l{id}")]).arg(&file).status()?;
        if n > 0 && !file.is_file() {
            // A tooltip or menu that has just closed.
            join.args(["-f", "lavfi", "-i", "color=black@0:s=2x2,format=rgba"]);
            filter += &format!("[{n}]null[w{n}];");
            continue;
        }
        ensure!(shot.success() && file.is_file(), "macOS didn't allow a picture. The user has to turn on the app that runs this server in System Settings > Privacy & Security > Screen Recording");
        join.arg("-i").arg(&file);
        filter += &format!("[{n}]scale={}:{}[w{n}];", (r.size.width * k).round(), (r.size.height * k).round());
    }
    filter += "[w0]null[p0]";
    for (n, (_, r)) in windows.iter().enumerate().skip(1) {
        filter += &format!(";[p{}][w{n}]overlay={}:{}[p{n}]", n - 1, ((r.origin.x - corner.x) * k).round(), ((r.origin.y - corner.y) * k).round());
    }
    let out = join.args(["-filter_complex", &filter, "-map", &format!("[p{}]", windows.len().saturating_sub(1)), "-frames:v", "1", "-q:v", "4", "-f", "mjpeg", "-"]).output()?;
    ensure!(out.status.success(), "the picture of CapCut could not be put together: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(out.stdout)
}

/// A picture of CapCut's window as JPEG, and what can be named on it.
pub fn look() -> Result<(Vec<u8>, Value)> {
    front()?;
    let (at, size) = window()?;
    let k = VIEW / size.width;
    let dir = std::env::temp_dir().join(format!("capcut-mcp-{}", draft::uid()));
    std::fs::create_dir(&dir)?;
    let picture = picture(&dir, at, k);
    let _ = std::fs::remove_dir_all(&dir);
    let mut named: Vec<Value> = vec![];
    for i in items()?.iter().filter(|i| i.size.width > 1.0 && i.size.height > 1.0 && !i.names.is_empty() && i.role != "AXWindow") {
        let v = json!([i.names.join(" | "), ((i.at.x - at.x) * k).round(), ((i.at.y - at.y) * k).round(), (i.size.width * k).round(), (i.size.height * k).round()]);
        // CapCut lists a button and its label separately, with the same name and place.
        if !named.contains(&v) {
            named.push(v);
        }
    }
    named.truncate(400);
    let mut out = json!({ "named_items": named, "format": "[name, left, top, width, height] in the picture" });
    if elsewhere(&listed(window::kCGWindowListOptionOnScreenOnly)?) {
        out["warning"] = json!("CapCut is on another desktop, or the user is in a full-screen app, so macOS redraws it late: this picture can be out of date and clicks in its panels can be lost. Use apply_edits, or ask the user to put CapCut on the desktop they are using. Their windows can cover it");
    }
    Ok((picture?, out))
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", tag = "do", deny_unknown_fields)]
pub enum Act {
    /// Press something by the name look_at_capcut gave it, or at a position in its picture.
    Click {
        name: Option<String>,
        x: Option<f64>,
        y: Option<f64>,
        /// left (default), right or double.
        #[serde(default)]
        button: Button,
    },
    /// Hold at `from`, move to `to`, let go. Each is [x, y] in look_at_capcut's picture.
    Drag { from: [f64; 2], to: [f64; 2] },
    /// Positive scrolls down.
    Scroll { x: f64, y: f64, lines: i32 },
    /// Type into whatever has the text cursor.
    Type { text: String },
    /// Such as "space", "escape", "cmd+z" or "shift+left".
    Key { key: String },
    Wait { seconds: f64 },
}

#[derive(Debug, Clone, Copy, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    #[default]
    Left,
    Right,
    Double,
}

/// Splits "cmd+shift+z" into its key code and held keys.
fn key_code(chord: &str) -> Result<(u16, CGEventFlags)> {
    let mut flags = CGEventFlags::empty();
    let mut code = None;
    for part in chord.to_lowercase().split('+').map(str::trim) {
        match part {
            "cmd" | "command" => flags |= CGEventFlags::CGEventFlagCommand,
            "shift" => flags |= CGEventFlags::CGEventFlagShift,
            "alt" | "option" => flags |= CGEventFlags::CGEventFlagAlternate,
            "ctrl" | "control" => flags |= CGEventFlags::CGEventFlagControl,
            k => {
                ensure!(code.is_none(), "\"{chord}\" has more than one key");
                code = Some(match k {
                    "return" | "enter" => 36,
                    "tab" => 48,
                    "space" => 49,
                    "backspace" | "delete" => 51,
                    "escape" | "esc" => 53,
                    "home" => 115,
                    "end" => 119,
                    "left" => 123,
                    "right" => 124,
                    "down" => 125,
                    "up" => 126,
                    // US layout, in key code order.
                    _ => "asdfhgzxcv\u{0}bqweryt123465=97-80]ou[ip\u{0}lj'k;\\,/nm."
                        .chars()
                        .position(|c| c != '\0' && k.chars().eq([c]))
                        .ok_or_else(|| anyhow!("\"{k}\" isn't a key this tool knows"))? as u16,
                });
            }
        }
    }
    Ok((code.ok_or_else(|| anyhow!("\"{chord}\" has no key to press"))?, flags))
}

/// The button that does the same as a key, for when CapCut is in the background and doesn't hear the keyboard.
fn key_button(chord: &str) -> Result<Item> {
    let (code, flags) = key_code(chord)?;
    let (cmd, shift) = (CGEventFlags::CGEventFlagCommand, CGEventFlags::CGEventFlagShift);
    let names: &[&str] = match code {
        6 if flags == cmd => &["undo"],
        6 if flags == cmd | shift => &["redo"],
        11 if flags == cmd => &["cutoff"],
        51 if flags.is_empty() => &["del"],
        49 if flags.is_empty() => &["PlayerPlayBtn", "PlayerPauseBtn"],
        _ => bail!("CapCut ignores \"{chord}\" while it is in the background. Press a button for it instead, or set CAPCUT_HEADLESS to 0 in the MCP settings"),
    };
    items()?.into_iter().find(|i| names.iter().any(|n| i.is(n))).ok_or_else(|| anyhow!("CapCut isn't showing the button for \"{chord}\" right now"))
}

fn press(code: u16, flags: CGEventFlags, text: Option<&str>) -> Result<()> {
    let key = |down| -> Result<CGEvent> {
        let e = CGEvent::new_keyboard_event(source()?, code, down).map_err(|()| anyhow!("macOS refused a key press"))?;
        e.set_flags(flags);
        if let Some(t) = text {
            e.set_string(t);
        }
        Ok(e)
    };
    let both = [key(true)?, key(false)?];
    guard(None)?;
    for e in both {
        send(&e)?;
        sleep(Duration::from_millis(15));
    }
    Ok(())
}

/// Does the steps in order in CapCut's window.
pub fn operate(acts: &[Act]) -> Result<()> {
    for a in acts {
        if let Act::Key { key } = a {
            key_code(key)?;
        }
    }
    stay_behind(|| {
        front()?;
        acts.iter().enumerate().try_for_each(|(i, a)| step(a).with_context(|| format!("step {} of {} failed; the ones before it were done", i + 1, acts.len())))
    })
}

fn step(a: &Act) -> Result<()> {
    let (at, size) = window()?;
    let on_screen = |x: f64, y: f64| {
        let k = size.width / VIEW;
        ensure!((0.0..=VIEW).contains(&x) && (0.0..=size.height / k).contains(&y), "{x}, {y} is outside CapCut's window");
        Ok(CGPoint::new(at.x + x * k, at.y + y * k))
    };
    match a {
        Act::Click { name, x, y, button } => {
            let p = match (name, x, y) {
                (Some(n), None, None) => wait(5, &format!("\"{n}\""), |all| all.iter().find(|i| i.is(n) || i.names.join(" | ") == *n).map(Item::centre))?,
                (None, Some(x), Some(y)) => on_screen(*x, *y)?,
                _ => bail!("give a name, or both x and y"),
            };
            match button {
                Button::Left => click(p, CGMouseButton::Left, 1)?,
                Button::Right if *HEADLESS => bail!("CapCut opens its right-click menus at the user's own mouse, so they can't be used in the background. Use a button or apply_edits, or set CAPCUT_HEADLESS to 0 in the MCP settings"),
                Button::Right => click(p, CGMouseButton::Right, 1)?,
                Button::Double => click(p, CGMouseButton::Left, 2)?,
            }
        }
        Act::Drag { from, to } => {
            let (from, to) = (on_screen(from[0], from[1])?, on_screen(to[0], to[1])?);
            glide(from, CGEventType::MouseMoved)?;
            hold(from, CGMouseButton::Left, 1, to, || {
                sleep(Duration::from_millis(120));
                glide(to, CGEventType::LeftMouseDragged)?;
                sleep(Duration::from_millis(120));
                Ok(())
            })?;
        }
        Act::Scroll { x, y, lines } => {
            scroll(on_screen(*x, *y)?, *lines)?;
        }
        Act::Type { .. } if *HEADLESS => bail!("CapCut ignores typing while it is in the background. Change text and numbers with apply_edits, or set CAPCUT_HEADLESS to 0 in the MCP settings"),
        Act::Type { text } => {
            for c in text.chars() {
                press(0, CGEventFlags::empty(), Some(c.encode_utf8(&mut [0; 4])))?;
            }
        }
        Act::Key { key } => {
            let (code, flags) = key_code(key)?;
            if !in_front(&app()?) {
                click(key_button(key)?.centre(), CGMouseButton::Left, 1)?;
            } else {
                press(code, flags, None)?;
            }
        }
        Act::Wait { seconds } => {
            ensure!((0.0..=30.0).contains(seconds), "wait at most 30 seconds at a time");
            sleep(Duration::from_secs_f64(*seconds));
        }
    }
    sleep(Duration::from_millis(150));
    Ok(())
}

fn movies() -> PathBuf {
    draft::user_data().parent().map(PathBuf::from).unwrap_or_default()
}

/// Bytes CapCut has rendered so far. It works in a hidden folder next to the finished file.
fn rendered(folder: &Path) -> u64 {
    let files = |d: &Path| std::fs::read_dir(d).into_iter().flatten().flatten().collect::<Vec<_>>();
    let size = |f: &std::fs::DirEntry| f.metadata().map_or(0, |m| m.len());
    files(folder).iter().map(|f| if f.file_name().to_string_lossy().starts_with(".__capcut_export") { files(&f.path()).iter().map(size).sum() } else { size(f) }).sum()
}

/// Exports with the settings CapCut used last, and returns the file.
pub fn export(name: &str) -> Result<PathBuf> {
    stay_behind(|| render(name))
}

fn render(name: &str) -> Result<PathBuf> {
    open(name)?;
    close_export_window()?;
    let started = SystemTime::now();
    let button = |id: &'static str| move |all: &[Item]| all.iter().find(|i| i.is(id)).map(Item::centre);
    if *HEADLESS {
        export_menu()?;
    } else {
        click(wait(10, "CapCut's Export button", button("MainWindowTitleBarExportBtn"))?, CGMouseButton::Left, 1)?;
    }
    let ok = wait(15, "the export window", button("ExportOkBtn"))?;
    // The window shows where the file goes. It opens on the folder used last.
    let folder = items()?.iter().flat_map(|i| &i.names).find(|n| n.starts_with('/')).map(PathBuf::from).and_then(|p| if p.is_dir() { Some(p) } else { p.parent().map(PathBuf::from) });
    click(ok, CGMouseButton::Left, 1)?;
    // Pro items and errors stop an export with a message of their own, so give up once nothing has been written for a while.
    let folder_now = folder.clone().filter(|f| f.is_dir()).unwrap_or_else(movies);
    let (mut size, mut moved) = (0, Instant::now());
    while !items()?.iter().any(|i| i.is("publish_pc_btn")) {
        let now = rendered(&folder_now);
        if now != size {
            (size, moved) = (now, Instant::now());
        }
        ensure!(moved.elapsed() < Duration::from_secs(60), "the export has stopped moving. CapCut may be asking something, such as to buy Pro; call look_at_capcut");
        sleep(Duration::from_millis(500));
    }
    close_export_window()?;
    let folder = folder_now;
    std::fs::read_dir(&folder)?
        .flatten()
        .filter(|f| f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t >= started))
        .map(|f| f.path())
        .find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(name) && (n.ends_with(".mp4") || n.ends_with(".mov"))))
        .ok_or_else(|| anyhow!("CapCut says it exported, but no new file is in {}", folder.display()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn chords_become_key_codes() {
        use core_graphics::event::CGEventFlags as F;
        // Codes from Apple's HIToolbox/Events.h.
        for (chord, code, flags) in [("a", 0, F::empty()), ("cmd+z", 6, F::CGEventFlagCommand), ("b", 11, F::empty()), ("shift+cmd+m", 46, F::CGEventFlagCommand | F::CGEventFlagShift), ("1", 18, F::empty()), ("0", 29, F::empty()), ("p", 35, F::empty()), ("l", 37, F::empty()), (".", 47, F::empty())] {
            assert_eq!(super::key_code(chord).unwrap(), (code, flags), "{chord}");
        }
        assert!(super::key_code("cmd+").is_err() && super::key_code("a+b").is_err());
    }
}
