//! 手机本地持久化：WebDAV 配置 + 便签全集（含墓碑），都放在应用私有目录。

use std::path::PathBuf;

use pchabit_notes_core::NoteRecord;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

const SETTINGS_FILE: &str = "settings.json";
const NOTES_FILE: &str = "notes-cache.json";

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub username: String,
    /// 单机私有目录保存；UI 不回显明文到日志。
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub last_sync: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            // 预填老板家里 NAS 的局域网地址与用户名，手机端只需输密码。
            url: "http://192.168.31.89:5005/PChabit".to_string(),
            username: "idleeyan".to_string(),
            password: String::new(),
            last_sync: None,
        }
    }
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("取不到应用数据目录：{e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("建数据目录失败：{e}"))?;
    Ok(dir)
}

pub fn load_settings(app: &AppHandle) -> Result<Settings, String> {
    let path = data_dir(app)?.join(SETTINGS_FILE);
    if !path.exists() {
        return Ok(Settings::default());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("读设置失败：{e}"))?;
    let mut cfg: Settings =
        serde_json::from_str(&raw).map_err(|e| format!("解析设置失败：{e}"))?;
    // 老配置缺字段时补默认（地址 / 用户名）。
    if cfg.url.trim().is_empty() {
        cfg.url = Settings::default().url;
    }
    if cfg.username.trim().is_empty() {
        cfg.username = Settings::default().username;
    }
    Ok(cfg)
}

pub fn save_settings(app: &AppHandle, cfg: &Settings) -> Result<(), String> {
    let path = data_dir(app)?.join(SETTINGS_FILE);
    let raw = serde_json::to_string_pretty(cfg).map_err(|e| format!("序列化设置失败：{e}"))?;
    std::fs::write(&path, raw).map_err(|e| format!("写设置失败：{e}"))
}

pub fn load_notes(app: &AppHandle) -> Result<Vec<NoteRecord>, String> {
    let path = data_dir(app)?.join(NOTES_FILE);
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = std::fs::read_to_string(&path).map_err(|e| format!("读便签缓存失败：{e}"))?;
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    // 本机缓存固定为全集数组（含墓碑）；远端交换才用 NotesDoc 包装。
    serde_json::from_str::<Vec<NoteRecord>>(&raw)
        .map_err(|e| format!("解析便签缓存失败：{e}"))
}

pub fn save_notes(app: &AppHandle, notes: &[NoteRecord]) -> Result<(), String> {
    let path = data_dir(app)?.join(NOTES_FILE);
    let raw = serde_json::to_string(notes).map_err(|e| format!("序列化便签失败：{e}"))?;
    std::fs::write(&path, raw).map_err(|e| format!("写便签缓存失败：{e}"))
}
