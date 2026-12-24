//! 游戏门户、外链打开与关联项目启动。
//!
//! 从 `main.rs` 原样搬出，纯搬移不改行为。

use crate::config::log_line;
use crate::icons;

#[link(name = "shell32")]
extern "system" {
    fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        op: *const u16,
        file: *const u16,
        params: *const u16,
        dir: *const u16,
        show: i32,
    ) -> *mut std::ffi::c_void;
}

/// 调 ShellExecuteW 打开文件 / 链接 / 目录。
/// 返回码 <= 32 表示失败（Shell 的约定），统一转成可读错误。
pub(crate) fn shell_execute(op: &str, file: &str, params: &str, dir: &str) -> Result<(), String> {
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let op_w = wide(op);
    let file_w = wide(file);
    let params_w = wide(params);
    let dir_w = wide(dir);
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op_w.as_ptr(),
            file_w.as_ptr(),
            params_w.as_ptr(),
            dir_w.as_ptr(),
            1,
        )
    };
    if rc as isize <= 32 {
        Err(format!("ShellExecute 返回 {}", rc as isize))
    } else {
        Ok(())
    }
}

/// 用系统默认浏览器打开链接（旧版 `UrlLauncher` 的等价实现）。
/// 只放行 http/https，避免被页面上任意字符串当成 shell 命令执行。
#[tauri::command]
pub(crate) fn open_url(url: String) -> Result<String, String> {
    let u = url.trim();
    if !(u.starts_with("http://")
        || u.starts_with("https://")
        || u.starts_with("steam://"))
    {
        return Err("只允许 http/https/steam 链接".to_string());
    }
    shell_execute("open", u, "", "").map_err(|e| format!("打开失败（{e}）"))?;
    log_line(&format!("[打开链接] {u}"));
    Ok(u.to_string())
}

// ---------------------------------------------------------------- 游戏门户

/// 游戏门户允许打开的本机路径根（4.12.78）。只放行这几棵子树，
/// 防止页面被注入后拿 `open_path` 当任意命令执行器。
pub(crate) const PORTAL_ROOTS: [&str; 3] = [r"E:\游戏相关", r"E:\Game", r"E:\SYNC"];

pub(crate) fn norm_path(p: &std::path::Path) -> String {
    let s = p.to_string_lossy().to_string();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s).to_string();
    s.replace('/', "\\").to_lowercase()
}

/// 打开本机的工程目录 / 文档 / 网页文件（走系统默认关联）。
#[tauri::command]
pub(crate) async fn open_path(path: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let raw = std::path::Path::new(path.trim());
        if !raw.exists() {
            return Err(format!("路径不存在：{}", raw.display()));
        }
        let real = std::fs::canonicalize(raw).unwrap_or_else(|_| raw.to_path_buf());
        let key = norm_path(&real);
        let ok = PORTAL_ROOTS
            .iter()
            .any(|r| key.starts_with(&norm_path(std::path::Path::new(r))));
        if !ok {
            return Err(format!("不在允许的目录内：{}", real.display()));
        }
        shell_execute("open", &real.to_string_lossy(), "", "")
            .map_err(|e| format!("打开失败（{e}）"))?;
        log_line(&format!("[门户] 打开 {}", real.display()));
        Ok(real.to_string_lossy().to_string())
    })
    .await
    .unwrap_or_else(|e| Err(format!("打开路径线程异常：{e}")))
}

/// 游戏门户的数据文件（4.12.81 起门户工程已并入本仓库 `integrations/game-portal/`）。
///
/// 编译期内嵌：门户数据随 exe 一起走，不依赖 `E:\游戏相关\游戏门户` 是否存在。
/// 代价是改 `projects.json` 必须重新构建；换来的是迁移后原目录可以彻底删掉。
pub(crate) const PORTAL_PROJECTS_JSON: &str = include_str!("../../../integrations/game-portal/projects.json");

/// 读游戏门户的数据文件。
#[tauri::command]
pub(crate) async fn portal_data() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let v: serde_json::Value = serde_json::from_str(PORTAL_PROJECTS_JSON)
            .map_err(|e| format!("解析门户数据失败：{e}"))?;
        if !v.as_array().map(|a| !a.is_empty()).unwrap_or(false) {
            return Err("projects.json 不是非空数组".to_string());
        }
        Ok(v)
    })
    .await
    .unwrap_or_else(|e| Err(format!("门户数据线程异常：{e}")))
}

/// 探测本机网页面板的端口是否在听（600 ms 超时，不阻塞 UI 线程）。
#[tauri::command]
pub(crate) async fn portal_ping(host: String, port: u16) -> bool {
    tauri::async_runtime::spawn_blocking(move || {
        use std::net::{TcpStream, ToSocketAddrs};
        let addr = format!("{host}:{port}");
        let Ok(mut addrs) = addr.to_socket_addrs() else {
            return false;
        };
        match addrs.next() {
            Some(a) => TcpStream::connect_timeout(&a, std::time::Duration::from_millis(600)).is_ok(),
            None => false,
        }
    })
    .await
    .unwrap_or(false)
}

/// 白名单项目：id / 显示名 / exe 路径。
pub(crate) const PROJECT_TARGETS: [(&str, &str, &str); 4] = [
    ("appdock", "AppDock", r"D:\Tool\AppDock\appdock.exe"),
    (
        "picturebutler",
        "PictureButler",
        r"D:\Tool\PictureButler\PictureButler.exe",
    ),
    ("comfyui", "ComfyUI天问启动器", r"D:\ComfyUI\comfy-launcher.exe"),
    (
        "superlauncher",
        "超级启动板",
        r"E:\Proxy\publish\rust-win-x64\SuperLauncher.exe",
    ),
];

pub(crate) fn project_target(target: &str) -> Option<(&'static str, &'static str)> {
    PROJECT_TARGETS
        .iter()
        .find(|p| p.0 == target)
        .map(|p| (p.1, p.2))
}

/// 关联项目入口的程序图标（按 exe 路径直接取，不要求程序正在运行）。
#[tauri::command]
pub(crate) fn project_icons() -> serde_json::Value {
    let mut map = serde_json::Map::new();
    for (id, _, exe) in PROJECT_TARGETS {
        let icon = icons::icon_for_exe_path(exe);
        map.insert(
            id.to_string(),
            icon.map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null),
        );
    }
    serde_json::Value::Object(map)
}

/// 「我的项目」互通入口：启动同机部署的 AppDock / PictureButler / ComfyUI天问启动器 / 超级启动板。
/// 只认白名单里的固定目标，避免前端传入任意路径被当成启动命令执行。
#[tauri::command]
pub(crate) fn launch_project(target: String) -> Result<String, String> {
    let (name, exe) =
        project_target(&target).ok_or_else(|| format!("未知项目：{target}"))?;
    let path = std::path::Path::new(exe);
    if !path.exists() {
        return Err(format!("找不到 {name}：{exe}"));
    }
    let dir = path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    shell_execute("open", exe, "", &dir).map_err(|e| format!("启动 {name} 失败（{e}）"))?;
    log_line(&format!("[关联项目] 已启动 {name}（{exe}）"));
    Ok(name.to_string())
}
