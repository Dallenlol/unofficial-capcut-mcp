//! CapCut's window on Windows. It gives its buttons no names there, so they are found by place and colour, and clicked by position.
//! Messages go straight to CapCut's window, so the user's own mouse and keyboard stay theirs.

use super::{Act, Button, HEADLESS, VIEW, exported};
use crate::{draft, media, os};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::{
        Arc, Once,
        atomic::{AtomicBool, Ordering},
    },
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, ScreenToClient, SelectObject,
        },
        Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow},
        System::{
            Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
            SystemInformation::GetTickCount,
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext},
            Input::KeyboardAndMouse::{GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, LASTINPUTINFO, SendInput, VIRTUAL_KEY},
            WindowsAndMessaging::{
                EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PW_RENDERFULLCONTENT, PostMessageW, SW_SHOWNOACTIVATE,
                SetForegroundWindow, ShowWindowAsync, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
            },
        },
    },
    core::{BOOL, HSTRING, w},
};

const LEFT_HELD: usize = 1;
const RIGHT_HELD: usize = 2;

/// One of CapCut's windows, in screen pixels. Menus, tips and dialogs are windows of their own.
#[derive(Clone)]
struct Win {
    id: HWND,
    title: String,
    /// An ordinary window, and not a tip, menu or shadow.
    solid: bool,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl Win {
    fn area(&self) -> i64 {
        i64::from(self.width) * i64::from(self.height)
    }
    fn contains(&self, (x, y): (i32, i32)) -> bool {
        (self.left..self.left + self.width).contains(&x) && (self.top..self.top + self.height).contains(&y)
    }
}

/// A window's pixels: blue, green, red and one unused byte each.
struct Shot {
    width: i32,
    height: i32,
    px: Vec<u8>,
}

impl Shot {
    fn at(&self, x: i32, y: i32) -> [u8; 3] {
        let i = (y * self.width + x) as usize * 4;
        self.px.get(i..i + 3).and_then(|p| p.try_into().ok()).unwrap_or_default()
    }

    /// The middle of the widest stretch of CapCut's button colour in some rows: its main button, such as Export.
    fn main_button(&self, rows: std::ops::Range<i32>) -> Option<(i32, i32)> {
        let mut best = (0, 0, 0);
        for y in rows.start.max(0)..rows.end.min(self.height) {
            let mut run = 0;
            for x in 0..=self.width {
                if x < self.width && is_button(self.at(x, y)) {
                    run += 1;
                } else {
                    best = best.max((run, x - 1 - run / 2, y));
                    run = 0;
                }
            }
        }
        // Dots and slider ends have the same colour, but are small.
        (best.0 >= 12).then_some((best.1, best.2))
    }
}

fn is_button([b, g, r]: [u8; 3]) -> bool {
    r < 40 && g > 170 && b > 180
}

fn windows() -> Result<Vec<Win>> {
    static SHARP: Once = Once::new();
    // Without this Windows reports scaled positions, and clicks miss on screens set to more than 100%.
    SHARP.call_once(|| drop(unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) }));
    let ours: Vec<u32> = os::processes()?.into_iter().map(|p| p.0).collect();
    let mut all: Vec<HWND> = vec![];
    unsafe extern "system" fn note(id: HWND, all: LPARAM) -> BOOL {
        unsafe { (*(all.0 as *mut Vec<HWND>)).push(id) };
        true.into()
    }
    unsafe { EnumWindows(Some(note), LPARAM(&raw mut all as isize)) }.context("Windows didn't list the windows")?;
    Ok(all
        .into_iter()
        .filter_map(|id| {
            let mut owner = 0;
            unsafe { GetWindowThreadProcessId(id, Some(&raw mut owner)) };
            if !ours.contains(&owner) || !unsafe { IsWindowVisible(id) }.as_bool() {
                return None;
            }
            let mut r = RECT::default();
            unsafe { GetWindowRect(id, &raw mut r) }.ok()?;
            let words = |f: unsafe fn(HWND, &mut [u16]) -> i32| {
                let mut b = [0; 128];
                let n = unsafe { f(id, &mut b) };
                String::from_utf16_lossy(&b[..n as usize])
            };
            Some(Win { id, title: words(GetWindowTextW), solid: words(GetClassNameW).ends_with("QWindowIcon"), left: r.left, top: r.top, width: r.right - r.left, height: r.bottom - r.top })
        })
        .filter(|w| w.width > 20 && w.height > 10)
        .collect())
}

fn minimised(w: &Win) -> bool {
    unsafe { IsIconic(w.id) }.as_bool()
}

/// The editor, or the home page.
fn window() -> Result<Win> {
    windows()?.into_iter().filter(|w| w.solid && !minimised(w)).max_by_key(Win::area).filter(|w| w.width > 600).ok_or_else(|| anyhow!("CapCut has no window open"))
}

/// A dialog, such as the export window. CapCut's corner notices are smaller.
fn dialog() -> Result<Option<Win>> {
    let main = window()?;
    Ok(windows()?.into_iter().find(|w| w.solid && w.id != main.id && w.width > 450 && w.height > 350))
}

/// Photographs one window, even when other windows cover it.
fn photograph(w: &Win) -> Result<Shot> {
    let mut px = vec![0; w.width as usize * w.height as usize * 4];
    let mut info = BITMAPINFO {
        // A negative height puts the top row first.
        bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w.width, biHeight: -w.height, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
        ..Default::default()
    };
    let rows = unsafe {
        let screen = GetDC(None);
        let (page, bitmap) = (CreateCompatibleDC(Some(screen)), CreateCompatibleBitmap(screen, w.width, w.height));
        let before = SelectObject(page, bitmap.into());
        let drawn = PrintWindow(w.id, page, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
        SelectObject(page, before);
        let rows = if drawn { GetDIBits(page, bitmap, 0, w.height as u32, Some(px.as_mut_ptr().cast()), &raw mut info, DIB_RGB_COLORS) } else { 0 };
        let _ = (DeleteObject(bitmap.into()), DeleteDC(page), ReleaseDC(None, screen));
        rows
    };
    ensure!(rows == w.height, "Windows didn't allow a picture of CapCut");
    Ok(Shot { width: w.width, height: w.height, px })
}

fn in_front() -> bool {
    let front = unsafe { GetForegroundWindow() };
    windows().is_ok_and(|all| all.iter().any(|w| w.id == front))
}

/// Windows only lets the program in front hand the front on, so this borrows its place for a moment.
fn bring_forward(id: HWND) {
    unsafe {
        let (us, them) = (GetCurrentThreadId(), GetWindowThreadProcessId(GetForegroundWindow(), None));
        let joined = us != them && AttachThreadInput(us, them, true).as_bool();
        let _ = SetForegroundWindow(id);
        if joined {
            let _ = AttachThreadInput(us, them, false);
        }
    }
}

/// Whether the user touched their real mouse or keyboard just now. Messages this tool sends don't count.
fn user_acted() -> bool {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe { GetLastInputInfo(&raw mut last).as_bool() && GetTickCount().wrapping_sub(last.dwTime) < 300 }
}

/// CapCut comes to the front when it starts and when a project opens. Gives the front back to the user's app each time,
/// unless the user is busy with their mouse or keyboard and may have gone to CapCut themself.
fn stay_behind<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    let theirs = unsafe { GetForegroundWindow() }.0 as isize;
    if !*HEADLESS || theirs == 0 || in_front() {
        return work();
    }
    let done = Arc::new(AtomicBool::new(false));
    let finished = done.clone();
    std::thread::spawn(move || {
        // Longer than the work, because CapCut can be a second late.
        let mut end = None;
        while end.is_none_or(|e| Instant::now() < e) {
            if in_front() && !user_acted() {
                bring_forward(HWND(theirs as *mut _));
            }
            sleep(Duration::from_millis(50));
            if end.is_none() && finished.load(Ordering::Relaxed) {
                end = Some(Instant::now() + Duration::from_secs(2));
            }
        }
    });
    let result = work();
    done.store(true, Ordering::Relaxed);
    result
}

/// Waits until `find` gives something.
fn wait<T>(seconds: u64, what: &str, mut find: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop {
        if let Some(t) = find()? {
            return Ok(t);
        }
        ensure!(Instant::now() < end, "waited {seconds} seconds for {what}, but it didn't appear. Call look_at_capcut to see what is on screen");
        sleep(Duration::from_millis(250));
    }
}

/// Gets CapCut ready to be used: running with a window, and in front unless working in the background.
fn front() -> Result<()> {
    if !draft::capcut_running()? {
        let program = os::capcut().join("Apps/CapCut.exe");
        ensure!(program.is_file(), "CapCut could not be opened. Is it installed?");
        // Through Explorer, so CapCut doesn't belong to this server and stays open when it stops.
        Command::new("explorer.exe").arg(program).status().context("CapCut could not be opened")?;
    }
    wait(60, "CapCut's window", || {
        if let Ok(w) = window() {
            return Ok(Some(w));
        }
        for w in windows()?.iter().filter(|w| w.solid && minimised(w)) {
            let _ = unsafe { ShowWindowAsync(w.id, SW_SHOWNOACTIVATE) };
        }
        Ok(None)
    })?;
    if !*HEADLESS && !in_front() {
        bring_forward(window()?.id);
        sleep(Duration::from_millis(200));
        ensure!(in_front(), "Windows didn't let CapCut come to the front. Click its window once, then try again");
    }
    Ok(())
}

fn post(w: &Win, message: u32, held: usize, value: isize) -> Result<()> {
    unsafe { PostMessageW(Some(w.id), message, WPARAM(held), LPARAM(value)) }.context("CapCut didn't take the click or key. If CapCut runs as administrator, this server has to as well")
}

fn packed(x: i32, y: i32) -> isize {
    (((y & 0xffff) << 16) | (x & 0xffff)) as isize
}

fn mouse(w: &Win, message: u32, held: usize, (x, y): (i32, i32)) -> Result<()> {
    let mut p = POINT { x, y };
    ensure!(unsafe { ScreenToClient(w.id, &raw mut p) }.as_bool(), "that CapCut window has just closed");
    post(w, message, held, packed(p.x, p.y))
}

/// The frontmost CapCut window drawn at a spot. Around menus and tips are see-through edges, which photograph as pure black.
fn under(p: (i32, i32)) -> Result<Win> {
    let main = window()?.id;
    windows()?
        .into_iter()
        .filter(|w| w.contains(p) && !minimised(w))
        .find(|w| w.id == main || photograph(w).is_ok_and(|s| s.at(p.0 - w.left, p.1 - w.top) != [0; 3]))
        .context("that spot isn't in a CapCut window")
}

fn click(p: (i32, i32), button: Button) -> Result<()> {
    let w = under(p)?;
    mouse(&w, WM_MOUSEMOVE, 0, p)?;
    sleep(Duration::from_millis(60));
    let (down, up, held) = if matches!(button, Button::Right) { (WM_RBUTTONDOWN, WM_RBUTTONUP, RIGHT_HELD) } else { (WM_LBUTTONDOWN, WM_LBUTTONUP, LEFT_HELD) };
    let presses: &[u32] = if matches!(button, Button::Double) { &[down, WM_LBUTTONDBLCLK] } else { &[down] };
    for press in presses {
        mouse(&w, *press, held, p)?;
        sleep(Duration::from_millis(40));
        mouse(&w, up, 0, p)?;
        sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Moves smoothly, because CapCut ignores drags that jump. The window where the drag began gets all of it, as with a real mouse.
fn drag(from: (i32, i32), to: (i32, i32)) -> Result<()> {
    let w = under(from)?;
    mouse(&w, WM_MOUSEMOVE, 0, from)?;
    mouse(&w, WM_LBUTTONDOWN, LEFT_HELD, from)?;
    sleep(Duration::from_millis(120));
    let steps = (f64::from(to.0 - from.0).hypot(f64::from(to.1 - from.1)) / 30.0).clamp(4.0, 30.0) as i32;
    let moved = (1..=steps).try_for_each(|i| {
        sleep(Duration::from_millis(12));
        mouse(&w, WM_MOUSEMOVE, LEFT_HELD, (from.0 + (to.0 - from.0) * i / steps, from.1 + (to.1 - from.1) * i / steps))
    });
    sleep(Duration::from_millis(120));
    let up = mouse(&w, WM_LBUTTONUP, 0, to);
    moved.and(up)
}

fn scroll(p: (i32, i32), lines: i32) -> Result<()> {
    let w = under(p)?;
    mouse(&w, WM_MOUSEMOVE, 0, p)?;
    // One notch of a wheel is 120 and moves three lines. This message carries its place on the screen and not in the window.
    post(&w, WM_MOUSEWHEEL, ((-lines * 40) as u16 as usize) << 16, packed(p.0, p.1))
}

/// Splits "ctrl+shift+z" into its key and the keys held with it. "cmd" means Ctrl here, so the same steps work on a Mac and a PC.
fn key_code(chord: &str) -> Result<(u16, Vec<u16>)> {
    const SHIFT: u16 = 0x10;
    const CTRL: u16 = 0x11;
    const ALT: u16 = 0x12;
    let (mut held, mut code) = (vec![], None);
    for part in chord.to_lowercase().split('+').map(str::trim) {
        let key = match part {
            "cmd" | "command" | "ctrl" | "control" => {
                held.push(CTRL);
                continue;
            }
            "shift" => {
                held.push(SHIFT);
                continue;
            }
            "alt" | "option" => {
                held.push(ALT);
                continue;
            }
            "backspace" => 0x08,
            "tab" => 0x09,
            "return" | "enter" => 0x0d,
            "escape" | "esc" => 0x1b,
            "space" => 0x20,
            "end" => 0x23,
            "home" => 0x24,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "delete" => 0x2e,
            ";" => 0xba,
            "=" => 0xbb,
            "," => 0xbc,
            "-" => 0xbd,
            "." => 0xbe,
            "/" => 0xbf,
            "[" => 0xdb,
            "\\" => 0xdc,
            "]" => 0xdd,
            "'" => 0xde,
            k => match k.as_bytes() {
                [c] if c.is_ascii_alphanumeric() => u16::from(c.to_ascii_uppercase()),
                _ => bail!("\"{k}\" isn't a key this tool knows"),
            },
        };
        ensure!(code.is_none(), "\"{chord}\" has more than one key");
        code = Some(key);
    }
    Ok((code.ok_or_else(|| anyhow!("\"{chord}\" has no key to press"))?, held))
}

fn press(chord: &str) -> Result<()> {
    let (code, held) = key_code(chord)?;
    if *HEADLESS {
        ensure!(held.is_empty(), "CapCut ignores \"{chord}\" while it is in the background. Press a button for it instead, or set CAPCUT_HEADLESS to 0 in the MCP settings");
        let w = dialog()?.map_or_else(window, Ok)?;
        post(&w, WM_KEYDOWN, code.into(), 1)?;
        sleep(Duration::from_millis(30));
        return post(&w, WM_KEYUP, code.into(), 0xc000_0001_u32 as i32 as isize);
    }
    ensure!(in_front(), "stopped: CapCut isn't in front any more, and the key would have gone to another app");
    let key = |k: u16, flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(k), dwFlags: flags, ..Default::default() } } };
    let down = held.iter().chain([&code]).map(|k| key(*k, KEYBD_EVENT_FLAGS(0)));
    let up = [&code].into_iter().chain(held.iter().rev()).map(|k| key(*k, KEYEVENTF_KEYUP));
    // Sent as one, so no key can be left down.
    let all: Vec<INPUT> = down.chain(up).collect();
    ensure!(unsafe { SendInput(&all, size_of::<INPUT>() as i32) } as usize == all.len(), "Windows refused a key press");
    Ok(())
}

/// A picture of CapCut's windows as JPEG, stacked as they are on screen. Nothing else on the user's screen can be in it.
pub fn look() -> Result<(Vec<u8>, Value)> {
    // A picture needs nothing from CapCut that is already running, so the user isn't disturbed.
    if !*HEADLESS || window().is_err() {
        stay_behind(front)?;
    }
    let main = window()?;
    let mut page = photograph(&main)?;
    let k = VIEW / f64::from(main.width);
    let mut others = vec![];
    for w in windows()?.iter().rev().filter(|w| w.id != main.id && !minimised(w)) {
        // A tip or menu that has just closed.
        let Ok(s) = photograph(w) else { continue };
        for y in 0..s.height {
            for x in 0..s.width {
                let (px, py) = (x + w.left - main.left, y + w.top - main.top);
                let dot = s.at(x, y);
                if dot != [0; 3] && (0..page.width).contains(&px) && (0..page.height).contains(&py) {
                    let i = (py * page.width + px) as usize * 4;
                    page.px[i..i + 3].copy_from_slice(&dot);
                }
            }
        }
        let scaled = |v: i32| (f64::from(v) * k).round();
        others.push(json!([w.title, scaled(w.left - main.left), scaled(w.top - main.top), scaled(w.width), scaled(w.height)]));
    }
    let mut ffmpeg = Command::new(os::tool("ffmpeg"))
        .args(["-v", "error", "-f", "rawvideo", "-pix_fmt", "bgr0", "-s", &format!("{}x{}", page.width, page.height), "-i", "-"])
        .args(["-vf", &format!("scale={VIEW}:-2:flags=lanczos"), "-frames:v", "1", "-q:v", "3", "-f", "mjpeg", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("ffmpeg could not be run; install it with {}", os::GET_FFMPEG))?;
    // ffmpeg writes nothing until it has the whole picture, so this can't get stuck.
    ffmpeg.stdin.take().context("ffmpeg took no picture")?.write_all(&page.px)?;
    let out = ffmpeg.wait_with_output()?;
    ensure!(out.status.success() && !out.stdout.is_empty(), "the picture of CapCut could not be made");
    Ok((
        out.stdout,
        json!({ "named_items": [], "other_windows": others, "format": "[title, left, top, width, height] in the picture",
            "note": "CapCut for Windows gives its buttons no names, so read them in the picture and click by x and y" }),
    ))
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
    let main = window()?;
    let spot = |x: f64, y: f64| {
        let k = f64::from(main.width) / VIEW;
        ensure!((0.0..=VIEW).contains(&x) && (0.0..=f64::from(main.height) / k).contains(&y), "{x}, {y} is outside CapCut's window");
        Ok((main.left + (x * k) as i32, main.top + (y * k) as i32))
    };
    match a {
        Act::Click { name: None, x: Some(x), y: Some(y), button } => {
            ensure!(!(*HEADLESS && matches!(button, Button::Right)), "CapCut opens its right-click menus at the user's own mouse, so they can't be used in the background. Use a button or apply_edits, or set CAPCUT_HEADLESS to 0 in the MCP settings");
            click(spot(*x, *y)?, *button)?;
        }
        Act::Click { name: Some(n), .. } => bail!("CapCut for Windows gives its buttons no names, so \"{n}\" can't be found. Call look_at_capcut and give x and y"),
        Act::Click { .. } => bail!("give both x and y"),
        Act::Drag { from, to } => drag(spot(from[0], from[1])?, spot(to[0], to[1])?)?,
        Act::Scroll { x, y, lines } => scroll(spot(*x, *y)?, *lines)?,
        Act::Type { text } => {
            let w = dialog()?.map_or(main, |d| d);
            for c in text.encode_utf16() {
                post(&w, WM_CHAR, c.into(), 1)?;
                sleep(Duration::from_millis(10));
            }
        }
        Act::Key { key } => press(key)?,
        Act::Wait { seconds } => {
            ensure!((0.0..=30.0).contains(seconds), "wait at most 30 seconds at a time");
            sleep(Duration::from_secs_f64(*seconds));
        }
    }
    sleep(Duration::from_millis(150));
    Ok(())
}

/// Nothing on CapCut's Windows screen says it in a way a program can read, so the user is asked.
pub fn learn_plan() -> Result<()> {
    Ok(())
}

/// Closes CapCut the normal way, as its X does, which saves the open project. From the editor that leads to the home page first.
pub fn close() -> Result<()> {
    let end = Instant::now() + Duration::from_secs(40);
    while draft::capcut_running()? {
        ensure!(Instant::now() < end, "CapCut is still running. It may be asking something; call look_at_capcut");
        // A dialog blocks everything else, so that goes first. With no window left, CapCut is on its way out.
        if let Ok(main) = window() {
            let _ = post(&dialog()?.unwrap_or(main), WM_CLOSE, 0, 0);
        }
        sleep(Duration::from_millis(1500));
    }
    Ok(())
}

pub fn open_project(name: &str) -> Result<()> {
    stay_behind(|| open(name))
}

fn open(name: &str) -> Result<()> {
    let dir = draft::dir_of(name)?;
    if draft::is_open(&dir)? {
        return front();
    }
    // The home page puts the newest project first, so make this the newest and press the first one. The list only takes that while CapCut is closed.
    close()?;
    draft::put_first(name)?;
    front()?;
    let end = Instant::now() + Duration::from_secs(45);
    while !draft::is_open(&dir)? {
        ensure!(Instant::now() < end, "CapCut didn't open \"{name}\". Call look_at_capcut to see what is on screen");
        // Offers can cover the home page when CapCut starts.
        if let Some(offer) = dialog()? {
            post(&offer, WM_CLOSE, 0, 0)?;
        }
        let home = window()?;
        let scale = f64::from(unsafe { GetDpiForWindow(home.id) }) / 96.0;
        click((home.left + (FIRST_PROJECT.0 * scale) as i32, home.top + (FIRST_PROJECT.1 * scale) as i32), Button::Left)?;
        let pressed = Instant::now();
        while pressed.elapsed() < Duration::from_secs(4) && !draft::is_open(&dir)? {
            sleep(Duration::from_millis(200));
        }
    }
    Ok(())
}

/// The middle of the first project's picture on the home page, in unscaled pixels from the window's corner.
const FIRST_PROJECT: (f64, f64) = (294.0, 583.0);

/// The folder in CapCut's export window. CapCut keeps it in the registry.
fn export_folder() -> Result<PathBuf> {
    let mut b = [0_u16; 1024];
    let mut size = size_of_val(&b) as u32;
    let code = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(r"Software\Bytedance\CapCut\Modules\Export"), w!("ExportPath"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&raw mut size))
    };
    ensure!(code.is_ok(), "CapCut hasn't exported anything on this PC yet, so it isn't known where its exports go. Export once by hand, then try again");
    let text = String::from_utf16_lossy(&b[..(size as usize / 2).saturating_sub(1)]);
    Ok(PathBuf::from(text))
}

/// Exports with the settings CapCut used last, and returns the file.
pub fn export(name: &str) -> Result<PathBuf> {
    stay_behind(|| render(name))
}

fn render(name: &str) -> Result<PathBuf> {
    open(name)?;
    let folder = export_folder()?;
    let started = SystemTime::now();
    let scale = f64::from(unsafe { GetDpiForWindow(window()?.id) }) / 96.0;
    let title_bar = (44.0 * scale) as i32;
    wait(30, "the export window", || {
        if let Some(d) = dialog()? {
            return Ok(Some(d));
        }
        // The editor takes a moment to draw its Export button, and ignores presses while it loads.
        let main = window()?;
        if let Some((x, y)) = photograph(&main)?.main_button(0..title_bar) {
            click((main.left + x, main.top + y), Button::Left)?;
            sleep(Duration::from_secs(1));
        }
        dialog()
    })?;
    let (x, y) = wait(15, "the Export button in the export window", || {
        let Some(d) = dialog()? else { return Ok(None) };
        Ok(photograph(&d)?.main_button(d.height * 4 / 5..d.height).map(|(x, y)| (d.left + x, d.top + y)))
    })?;
    click((x, y), Button::Left)?;
    // Pro items and errors stop an export with a message of their own, so give up once nothing has been written for a while.
    let (mut size, mut moved) = (0, Instant::now());
    let file = loop {
        let file = exported(&folder, name, started).ok();
        // A video can be read only once CapCut has written its last part.
        if let Some(f) = file.as_ref().filter(|f| media::probe(&f.to_string_lossy()).is_ok()) {
            break f.clone();
        }
        let now = super::rendered(&folder);
        if now != size {
            (size, moved) = (now, Instant::now());
        }
        ensure!(moved.elapsed() < Duration::from_secs(60), "the export has stopped moving. CapCut may be asking something, such as to buy Pro; call look_at_capcut");
        sleep(Duration::from_millis(500));
    };
    // What is left is CapCut's offer to share the video. CapCut can still hold the file until that is closed.
    if let Some(d) = dialog()? {
        post(&d, WM_CLOSE, 0, 0)?;
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_become_key_codes() {
        assert_eq!(key_code("a").unwrap(), (0x41, vec![]));
        assert_eq!(key_code("cmd+z").unwrap(), key_code("ctrl+z").unwrap());
        assert_eq!(key_code("ctrl+shift+left").unwrap(), (0x25, vec![0x11, 0x10]));
        assert!(key_code("ctrl+").is_err() && key_code("a+b").is_err() && key_code("é").is_err());
    }

    #[test]
    fn the_main_button_is_found_by_its_colour() {
        let mut s = Shot { width: 100, height: 10, px: vec![30; 4000] };
        assert_eq!(s.main_button(0..10), None);
        let mut paint = |x: std::ops::Range<usize>, y: usize| x.for_each(|x| s.px[(y * 100 + x) * 4..][..3].copy_from_slice(&[215, 196, 0]));
        // A dot, then the button.
        paint(5..11, 4);
        paint(60..81, 4);
        assert_eq!(s.main_button(0..10), Some((70, 4)));
        assert_eq!(s.main_button(5..10), None);
    }
}
