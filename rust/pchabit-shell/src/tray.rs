//! 主窗口与托盘。
//!
//! 从 `main.rs` 原样搬出：主窗口构建、注入脚本、托盘菜单与托盘触发的开窗动作。
//! 纯搬移不改行为。

use tauri::Manager;

use crate::config::{log_line, VERSION};
use crate::note::open_note_window;

/// 建主窗口（headless 下由托盘按需调用，所以抽成函数）。
pub(crate) fn make_window(
    app: &tauri::AppHandle,
    inject: &str,
    url: &str,
) -> Result<tauri::WebviewWindow, Box<dyn std::error::Error>> {
    let w = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App(url.into()))
        .title("PChabit（P5 采集宿主）")
        .inner_size(1440.0, 940.0)
        .min_inner_size(1000.0, 640.0)
        .center()
        .initialization_script(inject)
        .build()?;
    // 标题栏/任务栏的窗口图标（bundle 关掉时不会自动带）
    let _ = w.set_icon(tauri::image::Image::from_bytes(include_bytes!("../icons/icon.ico"))?);
    Ok(w)
}

/// 注入脚本（窗口创建时才需要，故做成函数，托盘开窗时现算）。
/// 读配色方案（settings.json 的 `ThemePreset` / `ThemeAccent`，缺省 `azure` / `auto`）。
/// 页面侧的 `theme-boot.js` 会据此给 `<html>` 打 `data-theme` / `data-accent`。
pub(crate) fn read_theme_preset() -> (String, String) {
    let p = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
        .join("PChabit")
        .join("settings.json");
    let fallback = ("azure".to_string(), "auto".to_string());
    let Ok(text) = std::fs::read_to_string(p) else {
        return fallback;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return fallback;
    };
    let get = |k: &str| {
        v.get(k)
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(if k == "ThemeAccent" { "auto" } else { "azure" })
            .to_string()
    };
    (get("ThemePreset"), get("ThemeAccent"))
}

/// 注入脚本（窗口创建时才需要，故做成函数，托盘开窗时现算）。
///
/// **不再在注入时算全量载荷**：`all_pages()` 要查库聚合 14 页，实测 7.4 s，
/// 而注入脚本在窗口创建前同步执行，等于每次开窗先冻 7 秒（点任何页都像「未响应」）。
/// 现在只给版本与配色，页面要数据时按需 `page_data` 取（工作线程，不堵 UI）。
pub(crate) fn inject_script() -> String {
    let (theme, accent) = read_theme_preset();
    format!(
        "window.__PAGES__ = {{}};window.__VER__ = '{}';window.__THEME__ = {{theme:'{}',accent:'{}'}};",
        VERSION, theme, accent
    )
}

/// headless 的托盘，菜单项对齐 WPF `TrayService.ShowContextMenu`
/// （显示窗口 / 新建便签 / 便签列表 / — / 退出）。
/// 托盘必须活到进程结束，否则 Drop 会把图标摘掉，所以在这里 forget。
pub(crate) fn add_tray(app: tauri::AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::TrayIconBuilder;

    let show = MenuItem::with_id(&app, "show", "显示窗口", true, None::<&str>)?;
    let new_note = MenuItem::with_id(&app, "newnote", "新建便签", true, None::<&str>)?;
    let note_list = MenuItem::with_id(&app, "notes", "便签列表", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(&app)?;
    let quit = MenuItem::with_id(&app, "quit", "退出采集", true, None::<&str>)?;
    let menu = Menu::with_items(&app, &[&show, &new_note, &note_list, &sep, &quit])?;
    let icon = tauri::image::Image::from_bytes(include_bytes!("../icons/icon.ico"))?;

    let tray = TrayIconBuilder::with_id("pchabit")
        .icon(icon)
        .tooltip("PChabit 采集宿主（后台运行中）")
        .menu(&menu)
        .show_menu_on_left_click(false)
        // 左键单击按常规认知就是「打开主窗口」（右键才是菜单）
        .on_tray_icon_event(|tray, event| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                let app2 = app.clone();
                let _ = app.run_on_main_thread(move || tray_show(&app2, "托盘左键"));
            }
        })
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => tray_show(app, "托盘菜单"),
            "newnote" => {
                // 托盘「新建便签」：真建一张、放桌面、直接把窗口摆出来（光标进去就能打字）。
                // 之前只是把便签页里的输入框聚焦，等于没建，用户看着像没反应。
                let app2 = app.clone();
                let _ = app.run_on_main_thread(move || match tray_new_note(&app2) {
                    Ok(id) => log_line(&format!("[壳] 托盘：已新建桌面便签 {id}")),
                    Err(e) => log_line(&format!("[壳] 托盘新建便签失败：{e}")),
                });
            }
            "notes" => {
                // 有窗口就复用（直接跳便签页），没有才新建，避免每次点都关掉仪表盘
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                    let _ = w.eval("location.href='app.html?p=notes'");
                    log_line("[壳] 托盘：便签列表（复用已有窗口）");
                } else {
                    open_window_at(app, "app.html?p=notes", "托盘：便签列表");
                }
            }
            "quit" => {
                if let Some(state) = app.try_state::<crate::HostState>() {
                    state.stop();
                }
                log_line("[壳] 托盘：退出采集宿主");
                app.exit(0);
            }
            _ => {}
        })
        .build(&app)?;

    std::mem::forget(tray);
    Ok(())
}

/// 托盘的「打开主窗口」：有窗口就亮出来，没有就现建一个（左键与菜单「显示」共用）。
pub(crate) fn tray_show(app: &tauri::AppHandle, from: &str) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        log_line(&format!("[壳] {from}：显示已有窗口"));
    } else {
        match make_window(app, &inject_script(), "app.html") {
            Ok(_) => log_line(&format!("[壳] {from}：已打开仪表盘窗口")),
            Err(e) => log_line(&format!("[壳] {from}开窗失败：{e}")),
        }
    }
}

/// 托盘「新建便签」：写库 → 标记为桌面便签 → 开悬浮窗，返回新便签 id。
pub(crate) fn tray_new_note(app: &tauri::AppHandle) -> Result<String, String> {
    let id = pchabit_datad::notes_create_blank("yellow")?;
    // 新纸条给个错开的起始位置（库里的默认是 -1，会贴到屏幕左上角）
    let n = pchabit_datad::notes_desktop_json(&pchabit_datad::default_db())
        .ok()
        .and_then(|v| v["count"].as_u64())
        .unwrap_or(0) as f64;
    let step = (n % 6.0) * 26.0;
    pchabit_datad::notes_set_pos(&id, 260.0 + step, 200.0 + step, 300.0, 220.0)?;
    pchabit_datad::notes_set_desktop(&id, true)?;
    open_note_window(app, &id)?;
    if let Some(w) = app.get_webview_window(&format!("note-{id}")) {
        let _ = w.set_focus();
    }
    Ok(id)
}

/// 托盘里「打开某个页面」：先关掉旧窗口再按目标地址开一个（换页只需重建，代价极小）。
pub(crate) fn open_window_at(app: &tauri::AppHandle, url: &str, what: &str) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.close();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    match make_window(app, &inject_script(), url) {
        Ok(_) => log_line(&format!("[壳] {what}（已开窗）")),
        Err(e) => log_line(&format!("[壳] {what} 开窗失败：{e}")),
    }
}
