//! 超级启动板（代理内核）快捷入口。
//!
//! 从 `main.rs` 原样搬出，纯搬移不改行为。

use std::path::PathBuf;

use crate::config::log_line;

/// 超级启动板 CLI 位置：允许用环境变量覆盖，默认取面板发布目录。
pub(crate) fn sl_cli_path() -> PathBuf {
    std::env::var_os("PCHABIT_SLCLI")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(r"E:\Proxy\publish\rust-win-x64\sl-cli.exe"))
}

pub(crate) fn run_sl_cli(args: &[&str]) -> Result<std::process::Output, String> {
    let cli = sl_cli_path();
    if !cli.is_file() {
        return Err(format!("找不到超级启动板命令行：{}", cli.display()));
    }
    let mut command = std::process::Command::new(&cli);
    command.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
        .output()
        .map_err(|e| format!("调用超级启动板失败：{e}"))
}

/// 列出可选的代理内核（id / 名称 / 是否运行 / 是否可用），供顶栏下拉选择。
#[tauri::command]
pub(crate) async fn proxy_cores() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let out = run_sl_cli(&["cores"])?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if stderr.is_empty() {
                format!("读取内核列表失败（exit {:?}）", out.status.code())
            } else {
                stderr
            });
        }
        serde_json::from_str(stdout.trim()).map_err(|e| format!("解析内核列表失败：{e}"))
    })
    .await
    .unwrap_or_else(|e| Err(format!("读取内核列表线程异常：{e}")))
}

/// 一键启动代理：调用超级启动板的 `sl-cli up [--core <id>]`，后台启动后在按钮上返回结果。
/// 不打开面板；更新 IP / DNS / 分流等仍走超级启动板。
#[tauri::command]
pub(crate) async fn start_proxy(core: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let cid = core.as_deref().map(str::trim).unwrap_or("");
        let mut args: Vec<&str> = vec!["up"];
        if !cid.is_empty() {
            args.push("--core");
            args.push(cid);
        }
        let out = run_sl_cli(&args)?;
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if out.status.success() {
            let msg = if stdout.is_empty() {
                "代理已启动".to_string()
            } else {
                stdout
            };
            log_line(&format!("[代理] {msg}"));
            Ok(msg)
        } else {
            let msg = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                format!("启动代理失败（exit {:?}）", out.status.code())
            };
            log_line(&format!("[代理] 失败：{msg}"));
            Err(msg)
        }
    })
    .await
    .unwrap_or_else(|e| Err(format!("启动代理线程异常：{e}")))
}

/// 一键结束代理：调用超级启动板的 `sl-cli down`，停掉当前运行的内核。
/// 没有运行中的内核也返回成功，按钮可重复点击；PAC 还原等清理由面板同一套 stop 逻辑负责。
#[tauri::command]
pub(crate) async fn stop_proxy() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let out = run_sl_cli(&["down"])?;
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if out.status.success() {
            let msg = if stdout.is_empty() {
                "代理已停止".to_string()
            } else {
                stdout
            };
            log_line(&format!("[代理] {msg}"));
            Ok(msg)
        } else {
            let msg = if !stderr.is_empty() {
                stderr
            } else if !stdout.is_empty() {
                stdout
            } else {
                format!("结束代理失败（exit {:?}）", out.status.code())
            };
            log_line(&format!("[代理] 结束失败：{msg}"));
            Err(msg)
        }
    })
    .await
    .unwrap_or_else(|e| Err(format!("结束代理线程异常：{e}")))
}
