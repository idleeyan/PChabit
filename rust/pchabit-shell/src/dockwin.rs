//! 桌面 Dock：把 AppDock 的核心入口条搬进 PChabit。
//!
//! 条目、启动目标、64px 图标都来自 AppDock 3.10.1 的 `AppDock.exe --dockjson <path>`，
//! 配置共用 `%APPDATA%\AppDock\config.json` 的 `dock` 段（收藏/常用/我的项目、停靠方位、
//! 自动隐藏、图标大小与间距）。PChabit 只负责：透明置顶窗口、边缘吸附、悬停放大、
//! 点击启动/切到已有窗口、运行圆点。
//!
//! 窗口尺寸由页面量出来后回传（`dock_resize`），Rust 只按方位把窗口贴到工作区边缘；
//! 自动隐藏时只留 3px 在屏幕内，鼠标碰到滑出、离开 420ms 收起。

use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "dock";
const HIDE_STRIP: f64 = 3.0;

static DATA: Mutex<Option<Value>> = Mutex::new(None);
/// 自动隐藏状态下当前是否滑出
static SHOWN: Mutex<bool> = Mutex::new(true);
/// 页面量出来的逻辑尺寸（宽, 高）
static SIZE: Mutex<(f64, f64)> = Mutex::new((320.0, 90.0));
/// 同一时刻只跑一次 AppDock 扫描（页面首拉与配置监听可能撞车）
static FETCH_LOCK: Mutex<()> = Mutex::new(());
/// 前台是全屏游戏/视频时为 true：Dock 整个隐藏，连 3px 触发条都不留
static SUPPRESSED: AtomicBool = AtomicBool::new(false);
/// 建窗互斥（4.12.78）：启动、配置监听、顶栏开关三方都可能想建 Dock，
/// 只靠「已存在就不建」的检查在并发下会建出两个同名窗口。
static CREATE_LOCK: Mutex<()> = Mutex::new(());
/// 滑出/收起动画的代数：新动画开始后旧线程自己退出，避免高频悬停堆线程。
static ANIM_GEN: AtomicU64 = AtomicU64::new(0);
/// 运行圆点缓存：进程枚举（Toolhelp 快照）不进主线程，1 s 内的重复请求直接命中缓存。
static RUN_CACHE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

fn shown_state() -> bool {
    SHOWN.lock().map(|g| *g).unwrap_or(true)
}

fn win_size() -> (f64, f64) {
    SIZE.lock().map(|g| *g).unwrap_or((320.0, 90.0))
}

// ---------------------------------------------------------------- 配置与数据

fn config_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("AppDock")
        .join("config.json")
}

fn appdock_exe() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = std::env::var_os("PCHABIT_APPDOCK") {
        candidates.push(PathBuf::from(p));
    }
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(PathBuf::from(base).join("AppDock").join("AppDock.exe"));
    }
    candidates.push(PathBuf::from(r"D:\Tool\AppDock\appdock.exe"));
    candidates.into_iter().find(|p| p.is_file())
}

fn load_conf() -> Option<Value> {
    let text = std::fs::read_to_string(config_path()).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn dock_enabled() -> bool {
    load_conf()
        .as_ref()
        .and_then(|v| v.get("dock"))
        .and_then(|d| d.get("enabled"))
        .and_then(|b| b.as_bool())
        .unwrap_or(false)
}

/// 当前生效的 dock 配置：优先用已取到的数据，数据还没来时读配置文件。
fn current_cfg() -> Value {
    if let Some(d) = cached() {
        if let Some(c) = d.get("cfg") {
            return c.clone();
        }
    }
    load_conf()
        .as_ref()
        .and_then(|v| v.get("dock"))
        .cloned()
        .unwrap_or_else(|| json!({}))
}

fn fnum(v: &Value, k: &str, d: f64) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite()).unwrap_or(d)
}
fn fbool(v: &Value, k: &str, d: bool) -> bool {
    v.get(k).and_then(|x| x.as_bool()).unwrap_or(d)
}
fn fstr(v: &Value, k: &str, d: &str) -> String {
    v.get(k)
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(d)
        .to_string()
}

/// 把 `dock.<key>` 写回共享配置（保留 AppDock 的其它字段）。
fn patch_dock(key: &str, value: Value) -> Result<(), String> {
    let path = config_path();
    let mut root: Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({}));
    let obj = root
        .as_object_mut()
        .ok_or_else(|| "AppDock 配置不是 JSON 对象".to_string())?;
    let dock = obj.entry("dock").or_insert_with(|| json!({}));
    if !dock.is_object() {
        *dock = json!({});
    }
    dock[key] = value;
    let text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写配置失败：{e}"))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("替换配置失败：{e}"))?;
    Ok(())
}

pub fn cached() -> Option<Value> {
    DATA.lock().ok().and_then(|g| g.clone())
}

/// 调 AppDock 导出一份 Dock 数据（约 0.3 s，含 64px 图标）。
fn fetch_data() -> Result<Value, String> {
    let exe = appdock_exe().ok_or_else(|| "找不到 AppDock.exe（桌面 Dock 数据源）".to_string())?;
    let out = std::env::temp_dir().join(format!("pchabit_dock_{}.json", std::process::id()));
    let _ = std::fs::remove_file(&out);
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--dockjson").arg(&out);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let status = cmd.status().map_err(|e| format!("调用 AppDock 失败：{e}"))?;
    let text = std::fs::read_to_string(&out).map_err(|e| {
        format!(
            "读取 Dock 数据失败（AppDock 退出码 {:?}）：{e}",
            status.code()
        )
    })?;
    let _ = std::fs::remove_file(&out);
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("解析 Dock 数据失败：{e}"))?;
    if !v.get("ok").and_then(|b| b.as_bool()).unwrap_or(false) {
        return Err("AppDock 返回的 Dock 数据无效".to_string());
    }
    Ok(v)
}

fn refresh_data() -> Result<Value, String> {
    let _guard = FETCH_LOCK.lock().map_err(|e| format!("Dock 数据锁异常：{e}"))?;
    let v = fetch_data()?;
    if let Ok(mut g) = DATA.lock() {
        *g = Some(v.clone());
    }
    Ok(v)
}

fn push_data(app: &AppHandle, data: &Value) {
    let data = with_quick_note(data.clone());
    let js = format!(
        "window.renderDock && window.renderDock({});",
        data
    );
    let app2 = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = app2.get_webview_window(LABEL) {
            let _ = w.eval(&js);
        }
    });
}

// ---------------------------------------------------------------- 工作区与定位

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "user32")]
extern "system" {
    fn SystemParametersInfoW(action: u32, param: u32, pv: *mut std::ffi::c_void, winini: u32) -> i32;
    fn GetCursorPos(p: *mut Point) -> i32;
}

fn cursor_pos() -> (i32, i32) {
    let mut p = Point { x: 0, y: 0 };
    unsafe {
        if GetCursorPos(&mut p) == 0 {
            return (0, 0);
        }
    }
    (p.x, p.y)
}

#[repr(C)]
struct MonitorInfo {
    cb_size: u32,
    rc_monitor: Rect,
    rc_work: Rect,
    flags: u32,
}

#[link(name = "user32")]
extern "system" {
    fn GetForegroundWindow() -> isize;
    fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
    fn GetWindowRect(hwnd: isize, rect: *mut Rect) -> i32;
    fn MonitorFromWindow(hwnd: isize, flags: u32) -> isize;
    fn GetMonitorInfoW(monitor: isize, info: *mut MonitorInfo) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    /// 0=成功；2=全屏应用占用、3=D3D 独占全屏、4=演示模式、7=全屏商店应用
    fn SHQueryUserNotificationState(state: *mut i32) -> i32;
}

const MONITOR_DEFAULTTONEAREST: u32 = 2;
const GWL_STYLE: i32 = -16;
const WS_CAPTION: u32 = 0x00C0_0000;
const WS_POPUP: u32 = 0x8000_0000;

/// 当前前台是否处于「全屏游戏 / 全屏视频」状态。
///
/// 双重判据：
/// 1. `SHQueryUserNotificationState` 直接给出的 D3D 独占全屏 / 演示 / 全屏应用；
/// 2. 前台窗口无标题栏且矩形覆盖整个显示器（无边框全屏、浏览器视频全屏）。
///
/// 这样全屏游戏、全屏视频、无边框全屏都会被识别；普通最大化窗口仍保留标题栏，
/// 不会被误判，Dock 正常可用。
fn foreground_fullscreen() -> bool {
    unsafe {
        let mut state: i32 = 0;
        if SHQueryUserNotificationState(&mut state) == 0 && matches!(state, 2 | 3 | 4 | 7) {
            return true;
        }
        let hwnd = GetForegroundWindow();
        if hwnd == 0 || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let borderless = (style & WS_CAPTION) == 0 || (style & WS_POPUP) != 0;
        if !borderless {
            return false;
        }
        let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
        if GetWindowRect(hwnd, &mut r) == 0 {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon == 0 {
            return false;
        }
        let mut mi = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            rc_work: Rect { left: 0, top: 0, right: 0, bottom: 0 },
            flags: 0,
        };
        if GetMonitorInfoW(mon, &mut mi) == 0 {
            return false;
        }
        let m = &mi.rc_monitor;
        r.left <= m.left + 1
            && r.top <= m.top + 1
            && r.right >= m.right - 1
            && r.bottom >= m.bottom - 1
    }
}

const SPI_GETWORKAREA: u32 = 0x0030;

/// 当前缩放比。4.12.78 起不再问 `app.primary_monitor()`——那是一次跨线程消息往返，
/// 主线程里的同步命令调它会自己等自己；直接问窗口/系统的 DPI，纯 Win32、任意线程可用。
fn dpi_scale(app: &AppHandle) -> f64 {
    #[link(name = "user32")]
    extern "system" {
        fn GetDpiForWindow(hwnd: isize) -> u32;
        fn GetDpiForSystem() -> u32;
    }
    if let Some(w) = app.get_webview_window(LABEL) {
        if let Ok(h) = w.hwnd() {
            let d = unsafe { GetDpiForWindow(h.0 as isize) };
            if d > 0 {
                return d as f64 / 96.0;
            }
        }
    }
    let d = unsafe { GetDpiForSystem() };
    if d > 0 {
        d as f64 / 96.0
    } else {
        1.0
    }
}

/// 主屏工作区（扣掉任务栏），逻辑像素：(x, y, w, h)。
fn work_area(app: &AppHandle) -> Option<(f64, f64, f64, f64)> {
    let mut r = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut r as *mut Rect as *mut std::ffi::c_void,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    let scale = dpi_scale(app).max(0.5);
    Some((
        r.left as f64 / scale,
        r.top as f64 / scale,
        (r.right - r.left) as f64 / scale,
        (r.bottom - r.top) as f64 / scale,
    ))
}

/// 按方位算窗口左上角。`shown=false` 且自动隐藏时只留 3px 在屏幕内。
fn calc_pos(
    cfg: &Value,
    size: (f64, f64),
    shown: bool,
    work: (f64, f64, f64, f64),
) -> (f64, f64) {
    let (left, top, ww, wh) = work;
    let (w, h) = size;
    let edge = fstr(cfg, "edge", "bottom");
    let autohide = fbool(cfg, "autohide", false);
    let margin = if autohide {
        0.0
    } else {
        fnum(cfg, "bottom", 10.0).max(0.0)
    };
    let hide = autohide && !shown;
    match edge.as_str() {
        "top" => {
            let x = left + (ww - w) * 0.5;
            let y = if hide { top - (h - HIDE_STRIP) } else { top + margin };
            (x, y)
        }
        "left" => {
            let y = top + (wh - h) * 0.5;
            let x = if hide { left - (w - HIDE_STRIP) } else { left + margin };
            (x, y)
        }
        "right" => {
            let y = top + (wh - h) * 0.5;
            let x = if hide { left + ww - HIDE_STRIP } else { left + ww - w - margin };
            (x, y)
        }
        _ => {
            let x = left + (ww - w) * 0.5;
            let y = if hide { top + wh - HIDE_STRIP } else { top + wh - h - margin };
            (x, y)
        }
    }
}

fn reposition(app: &AppHandle) {
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    let cfg = current_cfg();
    let autohide = fbool(&cfg, "autohide", false);
    let shown = if autohide { shown_state() } else { true };
    let size = win_size();
    let Some(work) = work_area(app) else {
        return;
    };
    let (x, y) = calc_pos(&cfg, size, shown, work);
    let _ = win.set_position(LogicalPosition::new(x, y));
}

// ---------------------------------------------------------------- 窗口

fn create(app: &AppHandle) -> Result<(), String> {
    // 串行化建窗：并发进来两个 create 会各建一个同名 Dock 窗口（4.12.77 实测出现过两扇）
    let _guard = CREATE_LOCK
        .lock()
        .map_err(|e| format!("Dock 建窗锁异常：{e}"))?;
    if app.get_webview_window(LABEL).is_some() {
        return Ok(());
    }
    // 全屏游戏/视频期间连窗口都不建：有些独占全屏游戏对新建的置顶窗口很敏感
    if foreground_fullscreen() {
        return Ok(());
    }
    let (w, h) = win_size();
    let win = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("pages/dock.html".into()))
        .title("PChabit Dock")
        .inner_size(w, h)
        .position(0.0, 0.0)
        .decorations(false)
        .transparent(true)
        // WebView2 层的默认底色不设成全透明时，透明窗口会显示成一块黑底
        .background_color(tauri::window::Color(0, 0, 0, 0))
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(false)
        .focused(false)
        .build()
        .map_err(|e| format!("创建桌面 Dock 失败：{e}"))?;
    // 关键：Dock 是「点了就走」的悬浮条，绝不能抢焦点。
    // 抢了焦点 → GetForegroundWindow 变成自己 → 全屏判定翻成 false → 恢复 → 又抢 → 再翻，
    // 4.12.77 日志里 741 次「进入全屏/退出全屏」来回翻转就是这么来的（show/hide 风暴）。
    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongW(hwnd: isize, index: i32) -> i32;
        fn SetWindowLongW(hwnd: isize, index: i32, value: i32) -> i32;
    }
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_NOACTIVATE: i32 = 0x0800_0000;
    const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
    if let Ok(h) = win.hwnd() {
        unsafe {
            let hwnd = h.0 as isize;
            let ex = GetWindowLongW(hwnd, GWL_EXSTYLE);
            SetWindowLongW(hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW);
        }
    }
    crate::log_line("[Dock] 窗口已创建");
    Ok(())
}

/// 启动时：配置启用且 AppDock 存在就建窗；之后由页面自己取数据。
pub fn startup(app: AppHandle) {
    if dock_enabled() {
        if appdock_exe().is_none() {
            crate::log_line("[Dock] 配置已启用，但找不到 AppDock.exe，暂不显示");
        } else if let Err(e) = create(&app) {
            crate::log_line(&format!("[Dock] {e}"));
        }
    }
    spawn_hover_monitor(app.clone());
    spawn_watcher(app);
}

/// 每 2 秒看一眼共享配置：启用状态、mtime 变化（在 AppDock 里改收藏/方位后自动跟随）。
fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut stamp: Option<u128> = None;
        loop {
            std::thread::sleep(Duration::from_secs(2));
            if !dock_enabled() {
                if let Some(w) = app.get_webview_window(LABEL) {
                    if w.is_visible().unwrap_or(false) {
                        let _ = w.hide();
                        crate::log_line("[Dock] 配置已关闭，窗口收起");
                    }
                }
                stamp = None;
                continue;
            }
            let m = std::fs::metadata(config_path())
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis());
            if stamp != m {
                stamp = m;
                match refresh_data() {
                    Ok(d) => push_data(&app, &d),
                    Err(e) => crate::log_line(&format!("[Dock] 数据刷新失败：{e}")),
                }
            }
            if app.get_webview_window(LABEL).is_none() && !foreground_fullscreen() {
                let a2 = app.clone();
                let _ = app.run_on_main_thread(move || {
                    if let Err(e) = create(&a2) {
                        crate::log_line(&format!("[Dock] {e}"));
                    }
                });
            }
        }
    });
}

// ---------------------------------------------------------------- 启动 / 聚焦

fn quote_args(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.contains(' ') || a.contains('\t') || a.contains('"') {
                format!("\"{}\"", a.replace('"', "\\\""))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

struct FocusSearch {
    exe_lower: String,
    checked: Vec<u32>,
    found: isize,
}

#[link(name = "user32")]
extern "system" {
    fn EnumWindows(
        cb: Option<extern "system" fn(isize, isize) -> i32>,
        lparam: isize,
    ) -> i32;
    fn IsWindowVisible(hwnd: isize) -> i32;
    fn GetWindowTextLengthW(hwnd: isize) -> i32;
    fn GetWindowThreadProcessId(hwnd: isize, pid: *mut u32) -> u32;
    fn IsIconic(hwnd: isize) -> i32;
    fn ShowWindow(hwnd: isize, cmd: i32) -> i32;
    fn SetForegroundWindow(hwnd: isize) -> i32;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn QueryFullProcessImageNameW(
        handle: *mut std::ffi::c_void,
        flags: u32,
        buf: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
}

extern "system" fn focus_cb(hwnd: isize, lparam: isize) -> i32 {
    unsafe {
        let st = &mut *(lparam as *mut FocusSearch);
        if IsWindowVisible(hwnd) == 0 || GetWindowTextLengthW(hwnd) == 0 {
            return 1;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        // 跳过本进程：否则点「PChabit」会把 Dock 自己当成已有窗口去置顶，
        // 既不会打开主界面，又可能在 WebView2 输入回调里重入窗口消息。
        if pid == 0 || pid == std::process::id() || st.checked.contains(&pid) {
            return 1;
        }
        st.checked.push(pid);
        let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
        if h.is_null() {
            return 1;
        }
        let mut buf = [0u16; 600];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        if ok == 0 {
            return 1;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        if path == st.exe_lower {
            st.found = hwnd;
            return 0;
        }
        1
    }
}

/// 已有可见窗口就切到前台（AppDock 的「点击启动 / 切到已有窗口」同一行为）。
fn focus_existing(exe: &str) -> bool {
    let exe_lower = std::fs::canonicalize(exe)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| exe.to_string())
        .to_lowercase();
    let mut st = FocusSearch {
        exe_lower,
        checked: Vec::new(),
        found: 0,
    };
    unsafe {
        let _ = EnumWindows(Some(focus_cb), &mut st as *mut FocusSearch as isize);
        if st.found == 0 {
            return false;
        }
        let hwnd = st.found;
        if IsIconic(hwnd) != 0 {
            let _ = ShowWindow(hwnd, 9); // SW_RESTORE
        }
        let _ = SetForegroundWindow(hwnd);
        // 前台锁定时 SetForegroundWindow 会失败，用一次置顶/取消置顶把窗口顶上来
        const HWND_TOPMOST: isize = -1;
        const HWND_NOTOPMOST: isize = -2;
        const SWP_NOSIZE: u32 = 0x0001;
        const SWP_NOMOVE: u32 = 0x0002;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        let _ = SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    }
    true
}

// ---------------------------------------------------------------- 命令

/// 在 Dock 列表最前面插入「快速便签」入口（4.12.83）。
///
/// 它不是外部程序：页面按 `kind = "note"` 走 `dock_new_note`，不经过 `dock_launch`。
/// 便签功能被关掉（`StickyNotesEnabled = false`）时整个入口都不出现。
fn with_quick_note(mut v: Value) -> Value {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !crate::setting_bool_default("StickyNotesEnabled", true) {
        return v;
    }
    let Some(obj) = v.as_object_mut() else {
        return v;
    };
    let old = obj
        .remove("items")
        .and_then(|x| x.as_array().cloned())
        .unwrap_or_default();
    if old
        .iter()
        .any(|i| i.get("kind").and_then(|k| k.as_str()) == Some("note"))
    {
        obj.insert("items".to_string(), Value::Array(old));
        return v;
    }
    if !LOGGED.swap(true, Ordering::Relaxed) {
        crate::log_line(&format!(
            "[Dock] 已注入「快速便签」入口（现有 {} 项应用，点它等同 Ctrl+Alt+N）",
            old.len()
        ));
    }
    let mut out = vec![json!({ "kind": "note", "name": "快速便签" })];
    if !old.is_empty() {
        out.push(json!({ "divider": true }));
    }
    out.extend(old);
    obj.insert("items".to_string(), Value::Array(out));
    v
}

/// Dock 的「快速便签」：与托盘菜单 / `Ctrl+Alt+N` 共用同一条链路
/// （写库 → 标记桌面便签 → 开悬浮窗），建完由页面把 Dock 收起。
#[tauri::command]
pub async fn dock_new_note(app: AppHandle) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let id = crate::tray_new_note(&app)?;
        crate::log_line(&format!("[Dock] 快速便签已建 {id}"));
        Ok(id)
    })
    .await
    .unwrap_or_else(|e| Err(format!("新建便签线程异常：{e}")))
}

/// 页面取 Dock 数据：默认命中缓存，缓存为空才调 AppDock。
#[tauri::command]
pub async fn dock_data(force: Option<bool>) -> Result<Value, String> {
    if !force.unwrap_or(false) {
        if let Some(v) = cached() {
            return Ok(with_quick_note(v));
        }
    }
    tauri::async_runtime::spawn_blocking(refresh_data)
        .await
        .unwrap_or_else(|e| Err(format!("Dock 数据线程异常：{e}")))
        .map(with_quick_note)
}

/// 页面量好宽度/高度后回传，Rust 按方位重新贴边。
///
/// 4.12.78 起所有 Dock 命令都走 `spawn_blocking`：Tauri 的同步命令跑在主线程上，
/// 里面只要有一句会等消息回包的窗口调用（set_size / show / 读显示器信息），
/// 主线程就会自己等自己，整个 PChabit 立刻「未响应」。
#[tauri::command]
pub async fn dock_resize(app: AppHandle, width: f64, height: f64) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let w = width.clamp(60.0, 2400.0);
        let h = height.clamp(40.0, 2400.0);
        if let Ok(mut g) = SIZE.lock() {
            *g = (w, h);
        }
        if let Some(win) = app.get_webview_window(LABEL) {
            let _ = win.set_size(LogicalSize::new(w, h));
        }
        reposition(&app);
    })
    .await;
}

/// 页面首帧渲染完成：显示窗口（此时尺寸与位置已经就绪）。
#[tauri::command]
pub async fn dock_ready(app: AppHandle) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if !dock_enabled() || SUPPRESSED.load(Ordering::SeqCst) || foreground_fullscreen() {
            return;
        }
        let Some(win) = app.get_webview_window(LABEL) else {
            return;
        };
        reposition(&app);
        let _ = win.show();
    })
    .await;
}

/// 把窗口动画移动到「滑出 / 收起」位置。
fn animate_to(app: &AppHandle, show: bool) {
    let Some(win) = app.get_webview_window(LABEL) else {
        return;
    };
    let cfg = current_cfg();
    let Some(work) = work_area(app) else {
        return;
    };
    let size = win_size();
    let (tx, ty) = calc_pos(&cfg, size, show, work);
    let (fx, fy) = calc_pos(&cfg, size, !show, work);
    // 代数自增：鼠标快速进出时旧动画线程看到代数变了就退出，不会堆一堆线程抢着设位置
    let gen = ANIM_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        for i in 1..=6 {
            if ANIM_GEN.load(Ordering::SeqCst) != gen {
                return;
            }
            let t = i as f64 / 6.0;
            let e = 1.0 - (1.0 - t) * (1.0 - t);
            let x = fx + (tx - fx) * e;
            let y = fy + (ty - fy) * e;
            let _ = win.set_position(LogicalPosition::new(x, y));
            std::thread::sleep(Duration::from_millis(12));
        }
    });
}

/// 自动隐藏 + 全屏抑制：页面鼠标事件在透明分层窗口上并不可靠（alpha=0 的细条不参与
/// 命中测试），所以由 Rust 每 40ms 看一次光标/前台窗口——
/// 隐藏时窗口只剩 3px 在屏内，光标碰到这条边也算「在窗口里」，于是能稳定滑出；
/// 前台一旦进入全屏（游戏/视频）立刻把整个 Dock 隐藏，延迟压到 40ms 内。
fn spawn_hover_monitor(app: AppHandle) {
    crate::log_line("[Dock] 光标监控已启动");
    std::thread::spawn(move || {
        let mut last_inside = std::time::Instant::now();
        // 全屏判定防抖：连续 3 次（120 ms）都判为全屏才隐藏 Dock，
        // 且两次状态切换至少隔 800 ms —— 4.12.77 每 40 ms 就可能翻一次，
        // 一晚上 show/hide 了 700 多次，WebView2 窗口被反复激活/隐藏到卡死。
        let mut fs_hits: u32 = 0;
        let mut last_switch = std::time::Instant::now() - Duration::from_secs(5);
        loop {
            std::thread::sleep(Duration::from_millis(40));

            fs_hits = if foreground_fullscreen() {
                (fs_hits + 1).min(8)
            } else {
                0
            };
            let want = fs_hits >= 3;
            let now = std::time::Instant::now();
            if want != SUPPRESSED.load(Ordering::SeqCst)
                && now.duration_since(last_switch) >= Duration::from_millis(800)
            {
                last_switch = now;
                SUPPRESSED.store(want, Ordering::SeqCst);
                if want {
                    crate::log_line("[Dock] 前台全屏，隐藏 Dock");
                    if let Some(w) = app.get_webview_window(LABEL) {
                        let _ = w.hide();
                    }
                } else {
                    crate::log_line("[Dock] 退出全屏，恢复 Dock");
                    if dock_enabled() {
                        if let Some(w) = app.get_webview_window(LABEL) {
                            let autohide = fbool(&current_cfg(), "autohide", false);
                            if let Ok(mut s) = SHOWN.lock() {
                                *s = !autohide;
                            }
                            reposition(&app);
                            let _ = w.show();
                        }
                    }
                }
            }
            if SUPPRESSED.load(Ordering::SeqCst) {
                continue;
            }

            if !dock_enabled() {
                continue;
            }
            let cfg = current_cfg();
            if !fbool(&cfg, "autohide", false) {
                if !shown_state() {
                    if let Ok(mut s) = SHOWN.lock() {
                        *s = true;
                    }
                    animate_to(&app, true);
                }
                continue;
            }
            let Some(win) = app.get_webview_window(LABEL) else {
                continue;
            };
            let pos = match win.outer_position() {
                Ok(p) => p,
                Err(e) => {
                    crate::log_line(&format!("[Dock] 读取窗口位置失败：{e}"));
                    continue;
                }
            };
            let size = win.outer_size().unwrap_or(tauri::PhysicalSize::new(1, 1));
            let (cx, cy) = cursor_pos();
            let inside = cx >= pos.x
                && cx <= pos.x + size.width as i32
                && cy >= pos.y
                && cy <= pos.y + size.height as i32;
            if inside {
                last_inside = std::time::Instant::now();
                if !shown_state() {
                    crate::log_line(&format!(
                        "[Dock] 光标进入 ({cx},{cy}) win=({},{} {}x{})，滑出",
                        pos.x, pos.y, size.width, size.height
                    ));
                    if let Ok(mut s) = SHOWN.lock() {
                        *s = true;
                    }
                    animate_to(&app, true);
                }
            } else if shown_state() && last_inside.elapsed() >= Duration::from_millis(420) {
                crate::log_line("[Dock] 光标离开，收起");
                if let Ok(mut s) = SHOWN.lock() {
                    *s = false;
                }
                animate_to(&app, false);
            }
        }
    });
}

/// 页面也可主动通知（鼠标事件能到的时候更快响应）。
#[tauri::command]
pub async fn dock_hover(app: AppHandle, inside: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || {
        if SUPPRESSED.load(Ordering::SeqCst) {
            return;
        }
        let cfg = current_cfg();
        if !fbool(&cfg, "autohide", false) {
            return;
        }
        {
            let mut s = match SHOWN.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if *s == inside {
                return;
            }
            *s = inside;
        }
        animate_to(&app, inside);
    })
    .await;
}

/// 运行圆点：当前进程 exe 名（去扩展名、小写）。
/// 进程快照走后台线程 + 1 s 缓存；页面每 2 s 拉一次，不再每次都在 UI 线程扫进程表。
#[tauri::command]
pub async fn dock_running() -> Vec<String> {
    tauri::async_runtime::spawn_blocking(|| {
        if let Ok(c) = RUN_CACHE.lock() {
            if let Some((t, v)) = c.as_ref() {
                if t.elapsed() < Duration::from_millis(1000) {
                    return v.clone();
                }
            }
        }
        let v: Vec<String> = crate::icons::running_stems().into_iter().collect();
        if let Ok(mut c) = RUN_CACHE.lock() {
            *c = Some((Instant::now(), v.clone()));
        }
        v
    })
    .await
    .unwrap_or_default()
}

/// 启动 / 切到已有窗口。
#[tauri::command]
pub async fn dock_launch(
    app: AppHandle,
    exe: String,
    args: Vec<String>,
    admin: bool,
    name: String,
) -> Result<(), String> {
    // 必须在后台线程：focus 枚举窗口、ShellExecute 遇到提权目标可能长时间等待，
    // 同步命令会卡住 Tauri 主线程（表现为整个 PChabit 未响应）。
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let t0 = std::time::Instant::now();
        crate::log_line(&format!(
            "[Dock] 启动请求 {name}（{exe}）admin={admin} args={args:?}"
        ));
        let path = std::path::Path::new(&exe);
        if !path.is_file() {
            return Err(format!("启动目标不存在：{exe}"));
        }
        // 点 Dock 上的 PChabit：直接亮主窗口，不再启动第二个实例
        let self_exe = std::env::current_exe().ok();
        let same = self_exe
            .as_ref()
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .zip(path.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .map(|(a, b)| a == b)
            .unwrap_or(false);
        if same {
            // 这里本来就在 spawn_blocking 里，直接亮窗口；再套 run_on_main_thread
            // 会在主线程里同步建窗，主线程自己等自己是 4.12.77 卡死的另一条路径。
            open_main_now(&app2);
            crate::log_line("[Dock] 目标是 PChabit 自身，已切换主窗口");
            return Ok(());
        }
        if !admin {
            let hit = focus_existing(&exe);
            crate::log_line(&format!(
                "[Dock] focus_existing={hit}（{} ms）",
                t0.elapsed().as_millis()
            ));
            if hit {
                crate::log_line(&format!("[Dock] {name} 已有窗口，已切到前台"));
                return Ok(());
            }
        }
        let dir = path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let params = quote_args(&args);
        let op = if admin { "runas" } else { "open" };
        crate::log_line(&format!(
            "[Dock] 调 ShellExecute（{} ms）op={op}",
            t0.elapsed().as_millis()
        ));
        crate::shell_execute(op, &exe, &params, &dir)
            .map_err(|e| format!("启动 {name} 失败（{e}）"))?;
        crate::log_line(&format!(
            "[Dock] 已启动 {name}（{exe}，{} ms）",
            t0.elapsed().as_millis()
        ));
        Ok(())
    })
    .await
    .unwrap_or_else(|e| Err(format!("Dock 启动线程异常：{e}")))
}

/// 亮主窗口（内部实现，后台线程/主线程都能调；窗口不存在时按托盘同一条路径新建）。
fn open_main_now(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        crate::log_line("[Dock] 已切到主窗口");
        return;
    }
    match crate::make_window(app, &crate::inject_script(), "app.html") {
        Ok(w) => {
            let _ = w.set_focus();
            crate::log_line("[Dock] 主窗口不存在，已新建");
        }
        Err(e) => crate::log_line(&format!("[Dock] 新建主窗口失败：{e}")),
    }
}

/// 右键 Dock：打开 PChabit 主窗口（窗口不存在时按托盘同一条路径新建）。
#[tauri::command]
pub async fn dock_open_main(app: AppHandle) {
    let _ = tauri::async_runtime::spawn_blocking(move || open_main_now(&app)).await;
}

#[tauri::command]
pub fn dock_status() -> Value {
    json!({
        "enabled": dock_enabled(),
        "available": appdock_exe().is_some(),
        "cached": cached().is_some(),
    })
}

/// 顶栏「桌面 Dock」开关：写回共享配置，同时立即建窗/收起。
#[tauri::command]
pub async fn dock_toggle(app: AppHandle, enabled: bool) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        patch_dock("enabled", json!(enabled))?;
        if enabled {
            // 全屏游戏/视频中只写配置，不建窗、不显示；退出全屏后监控线程会自动补上
            if !foreground_fullscreen() {
                create(&app)?;
                if let Some(w) = app.get_webview_window(LABEL) {
                    if let Ok(mut s) = SHOWN.lock() {
                        *s = true;
                    }
                    reposition(&app);
                    let _ = w.show();
                    let _ = w.eval("window.__dockRearm && window.__dockRearm();");
                }
            } else {
                crate::log_line("[Dock] 当前为全屏状态，暂不显示（退出全屏后自动恢复）");
            }
            let a2 = app.clone();
            std::thread::spawn(move || match refresh_data() {
                Ok(d) => push_data(&a2, &d),
                Err(e) => crate::log_line(&format!("[Dock] 数据刷新失败：{e}")),
            });
            crate::log_line("[Dock] 已开启");
        } else if let Some(w) = app.get_webview_window(LABEL) {
            let _ = w.hide();
            crate::log_line("[Dock] 已关闭");
        }
        Ok(dock_status())
    })
    .await
    .unwrap_or_else(|e| Err(format!("Dock 开关线程异常：{e}")))
}
