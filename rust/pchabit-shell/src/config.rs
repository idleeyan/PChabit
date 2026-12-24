//! 全局配置与日志。
//!
//! 从 `main.rs` 原样搬出：`settings.json` 读写、日志滚动、版本号、资产路径。
//! 纯搬移不改行为；`main.rs` 通过 `pub(crate) use` 重导出，外部模块的
//! `crate::log_line` / `crate::setting_*` 路径保持不变。

use std::io::Write;
use std::path::PathBuf;

/// 壳的版本号（与 WPF 版对齐，发布时一起改）
pub(crate) const VERSION: &str = "4.12.92";

/// 全局 AppHandle：后台线程（备份/热键）要发通知时用。
static APP_HANDLE: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();

/// 找壳自己的 `dist` 目录（页面资产由 build.rs 从 WPF 工程原样复制进来）。
pub(crate) fn dist_dir() -> PathBuf {
    let mut bases: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            bases.push(dir.to_path_buf());
            if let Some(up2) = dir.parent().and_then(|p| p.parent()) {
                bases.push(up2.to_path_buf());
            }
        }
    }
    bases.push(PathBuf::from("."));

    for b in &bases {
        if b.join("dist").join("pages").exists() {
            return b.join("dist");
        }
    }
    PathBuf::from("dist")
}

pub(crate) fn log_line(msg: &str) {
    // 多线程同时写日志会把行写串（采集线程、小窗线程、IPC 线程都会写），这里串行化
    static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOG_LOCK.lock();
    let base = std::env::var("TEMP").unwrap_or_else(|_| ".".to_string());
    let path = PathBuf::from(base).join("pchabit-shell.log");
    // 4.12.78：日志只追加不轮转，实测涨到 30 MB；超过 8 MB 就滚成 .1（只留一份）
    if let Ok(m) = std::fs::metadata(&path) {
        if m.len() > 8 * 1024 * 1024 {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {msg}", pchabit_datad::today_local());
    }
}

/// 后台线程拿到全局句柄（`setup` 里调用一次）。
pub(crate) fn set_app_handle(handle: tauri::AppHandle) {
    let _ = APP_HANDLE.set(handle);
}

/// 系统通知（`ShowNotifications` 关掉就只写日志）。
pub(crate) fn notify(title: &str, body: &str) {
    log_line(&format!("[通知] {title}：{body}"));
    if !setting_bool_default("ShowNotifications", true) {
        return;
    }
    let Some(app) = APP_HANDLE.get() else { return };
    use tauri_plugin_notification::NotificationExt;
    if let Err(e) = app.notification().builder().title(title).body(body).show() {
        log_line(&format!("[通知] 发系统通知失败：{e}"));
    }
}

fn settings_path() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
        .join("PChabit")
        .join("settings.json")
}

/// 读 `settings.json` 里的布尔开关（缺文件/缺键用 `default`）。
pub(crate) fn setting_bool_default(key: &str, default: bool) -> bool {
    let Ok(text) = std::fs::read_to_string(settings_path()) else {
        return default;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return default;
    };
    v.get(key).and_then(|x| x.as_bool()).unwrap_or(default)
}

/// 读 `settings.json` 里的布尔开关（缺文件/缺键一律 false）。
pub(crate) fn setting_bool(key: &str) -> bool {
    setting_bool_default(key, false)
}

/// 读 `settings.json` 里的整数（缺文件/缺键用 `default`）。
pub(crate) fn setting_i64(key: &str, default: i64) -> i64 {
    read_setting_value(key)
        .and_then(|x| x.as_i64())
        .unwrap_or(default)
}

/// 读 `settings.json` 里的字符串（缺文件/缺键用 `default`）。
pub(crate) fn setting_str(key: &str, default: &str) -> String {
    read_setting_value(key)
        .and_then(|x| x.as_str().map(|s| s.to_string()))
        .unwrap_or_else(|| default.to_string())
}

pub(crate) fn read_setting_value(key: &str) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(settings_path()).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    v.get(key).cloned()
}

/// 内部直接改写一个设置键（不做白名单校验，供程序自己回写时间戳/状态用）。
pub(crate) fn update_setting_file(key: &str, value: serde_json::Value) {
    let path = settings_path();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return;
    };
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    obj.insert(key.to_string(), value);
    if let Ok(pretty) = serde_json::to_string_pretty(&v) {
        let _ = std::fs::write(&path, pretty);
    }
}

/// 小窗跟随当前主题：`settings.json` 的 `CurrentTheme` 为 light 时用浅色配色。
#[allow(dead_code)]
pub(crate) fn read_theme_is_light() -> bool {
    read_setting_value("CurrentTheme")
        .and_then(|t| t.as_str().map(|s| s.eq_ignore_ascii_case("light")))
        .unwrap_or(false)
}

/// 本地当前小时（UTC+8），用于把"还没到的时段"和"真的零活跃"区分开。
#[allow(dead_code)]
pub(crate) fn current_hour() -> i64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    ((secs + 8 * 3600) / 3600 % 24) as i64
}
