//! 网速浮窗（进程网速排行）与相关命令。
//!
//! 从 `main.rs` 原样搬出，纯搬移不改行为。

use tauri::Manager;

use crate::config::{log_line, VERSION};
use crate::tray::read_theme_preset;

#[tauri::command]
pub(crate) async fn net_procs(top: usize)-> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || net_procs_impl(top))
        .await
        .map_err(|e| format!("net_procs 工作线程异常：{e}"))?
}

pub(crate) fn net_procs_impl(top: usize)-> Result<serde_json::Value, String> {

    let mut p = pchabit_collect::netd::Pipe::connect(3)
        .ok_or_else(|| "netd 未连接（守护进程没起）".to_string())?;
    let text = p
        .cmd(&format!("SNAP {}", top.clamp(1, 80)))
        .ok_or_else(|| "netd 无响应".to_string())?;
    serde_json::from_str::<serde_json::Value>(&text).map_err(|e| format!("快照解析失败：{e}"))
}
/// 打开/收起「进程网速」浮窗（旧版 `NetworkProcessWindow`）。
/// 无边框、置顶、不进任务栏，失焦自动收起；位置贴主屏右下（任务栏小窗附近）。
/// 浮窗最近一次「显示」的时刻（毫秒）。失焦自动收起必须按本次显示计时，
/// 不能按窗口创建时刻——否则预创建/建窗 800ms 之后再唤起，一失焦就立刻收起，看起来像唤不起来。
pub(crate) static NETPROCS_SHOWN_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 构建网速浮窗。`visible = false` 用于启动时预创建：先把 WebView2 实例与页面起好并藏起来，
/// 用户点任务栏小窗时只需 `show()`，省掉首次唤起等待 WebView 初始化（实测 0.5–1.5 s）。
pub(crate) fn build_netprocs(app: &tauri::AppHandle, visible: bool) -> Result<tauri::WebviewWindow, String> {
    let (w, h) = (430.0_f64, 560.0_f64);
    let (mut x, mut y) = (900.0_f64, 240.0_f64);
    if let Ok(Some(m)) = app.primary_monitor() {
        let scale = m.scale_factor();
        let pos = m.position();
        let size = m.size();
        x = pos.x as f64 / scale + size.width as f64 / scale - w - 18.0;
        y = pos.y as f64 / scale + size.height as f64 / scale - h - 72.0;
    }
    // 浮窗只用 IPC 与主题，不需要 __PAGES__。注入全量载荷会在这里查库算 14 页数据，
    // 预创建时跑在主线程上就是一次可见的卡顿，所以只给版本与配色。
    let (theme, accent) = read_theme_preset();
    let light_script = format!(
        "window.__VER__='{}';window.__THEME__={{theme:'{}',accent:'{}'}};",
        VERSION, theme, accent
    );
    let win = tauri::WebviewWindowBuilder::new(
        app,
        "netprocs",
        tauri::WebviewUrl::App("pages/netprocs.html".into()),
    )
    .title("实时网速 · 进程排行")
    .inner_size(w, h)
    .position(x, y)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .visible(visible)
    .focused(visible)
    .initialization_script(&light_script)
    .build()
    .map_err(|e| format!("创建浮窗失败：{e}"))?;

    let w2 = win.clone();
    win.on_window_event(move |ev| {
        if let tauri::WindowEvent::Focused(false) = ev {
            // 刚显示出来的头 600 ms 忽略失焦：任务栏小窗/主窗口可能在这一瞬抢回焦点
            let since = now_ms().saturating_sub(
                NETPROCS_SHOWN_AT.load(std::sync::atomic::Ordering::Relaxed),
            );
            if since > 600 {
                let _ = w2.hide();
            }
        }
    });
    Ok(win)
}

/// 显示网速浮窗（旧版 `NetworkProcessWindow`）。窗口不存在时先构建，存在则直接 show。
pub(crate) fn open_netprocs(app: &tauri::AppHandle) -> Result<(), String> {
    let t0 = std::time::Instant::now();
    let win = match app.get_webview_window("netprocs") {
        Some(w) => w,
        None => build_netprocs(app, false)?,
    };
    // 每次显示都刷新时间戳，失焦保护按本次显示算
    NETPROCS_SHOWN_AT.store(now_ms(), std::sync::atomic::Ordering::Relaxed);

    // 浮窗常驻内存，主题可能已经被切过；显示前同步一次，避免它停留在旧配色
    let (theme, accent) = read_theme_preset();
    let js = format!(
        "document.documentElement.setAttribute('data-theme','{theme}');\
         (function(){{var a='{accent}';if(a&&a!=='auto'){{document.documentElement.setAttribute('data-accent',a);}}\
         else{{document.documentElement.removeAttribute('data-accent');}}}})();"
    );
    let _ = win.eval(&js);

    win.show().map_err(|e| format!("显示浮窗失败：{e}"))?;
    let _ = win.set_focus();
    // 轮询在隐藏时是停的，不主动刷一次会先显示挂起前的旧数字，随后再跳变
    let _ = win.eval("if (window.__NP_REFRESH__) window.__NP_REFRESH__();");

    // 量真实延迟：点击（wndproc）→ 这里显示完成
    let click_at = crate::taskbar::CLICK_AT.load(std::sync::atomic::Ordering::Relaxed);
    let lag = if click_at == 0 {
        "—".to_string()
    } else {
        format!("{} ms", now_ms().saturating_sub(click_at))
    };
    log_line(&format!(
        "[浮窗] 已显示：点击→显示 {lag}，本函数 {:.1} ms",
        t0.elapsed().as_secs_f64() * 1000.0
    ));
    Ok(())
}

/// 收起浮窗。走自定义命令而不是前端的 window 插件 API：
/// `core:window:default` 不含 allow-hide，依赖插件权限时按钮会静默失效（4.12.47 修的正是这个）。
#[tauri::command]
pub(crate) fn netprocs_hide(app: tauri::AppHandle) -> Result<(), String> {
    match app.get_webview_window("netprocs") {
        Some(w) => {
            w.hide().map_err(|e| format!("收起浮窗失败：{e}"))?;
            log_line("[浮窗] 已收起");
            Ok(())
        }
        None => Ok(()),
    }
}

