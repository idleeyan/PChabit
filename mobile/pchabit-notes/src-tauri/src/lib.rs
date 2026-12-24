//! PChabit 便签安卓端：本地缓存 + WebDAV 双向同步。
//!
//! 同步协议 / LWW / 墓碑全部来自 `pchabit-notes-core`，与桌面壳
//! （`pchabit-shell::backup::notes_sync`）保持同一套语义。

mod dav;
mod store;
mod update;

use std::collections::HashMap;

use pchabit_notes_core::{
    dump, merge, new_id, normalize_color, now_stamp, NoteRecord, NotesDoc,
};
use serde::Serialize;
use tauri::AppHandle;

use crate::dav::Dav;
use crate::store::Settings;

const REMOTE_FILE: &str = "pchabit_notes.json";

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct SyncReport {
    /// 本次从远端应用的变更条数。
    pulled: usize,
    /// 同步后活动便签数。
    active: usize,
    /// 上传的墓碑条数。
    tombstones: usize,
    last_sync: String,
}

#[tauri::command]
fn app_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[tauri::command]
fn get_config(app: AppHandle) -> Result<Settings, String> {
    store::load_settings(&app)
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    url: String,
    username: String,
    password: String,
) -> Result<Settings, String> {
    let mut cfg = store::load_settings(&app)?;
    cfg.url = url.trim().to_string();
    cfg.username = username.trim().to_string();
    // 密码框留空表示不修改已存密码（设置页不强制重输）。
    if !password.is_empty() {
        cfg.password = password;
    }
    store::save_settings(&app, &cfg)?;
    Ok(cfg)
}

#[tauri::command]
fn list_notes(app: AppHandle) -> Result<Vec<NoteRecord>, String> {
    let all = store::load_notes(&app)?;
    Ok(dump(&all).items)
}

#[tauri::command]
fn save_note(
    app: AppHandle,
    id: Option<String>,
    content: String,
    color: Option<String>,
    pinned: Option<bool>,
) -> Result<NoteRecord, String> {
    // 新建和编辑都不允许空白内容落库（清空后想移除应走显式删除，避免产生空卡片）。
    if content.trim().is_empty() {
        return Err("便签内容不能为空".to_string());
    }

    let mut records = store::load_notes(&app)?;
    let stamp = now_stamp();

    let saved = match id.filter(|s| !s.is_empty()) {
        Some(id) => {
            let pos = records
                .iter()
                .position(|r| r.id == id)
                .ok_or_else(|| "便签不存在或已删除".to_string())?;
            let rec = &mut records[pos];
            if rec.deleted {
                return Err("便签已删除".to_string());
            }
            rec.content = content;
            if let Some(c) = color {
                rec.color = normalize_color(&c);
            }
            if let Some(p) = pinned {
                rec.pinned = p;
            }
            rec.updated_at = stamp;
            rec.clone()
        }
        None => {
            let rec = NoteRecord {
                id: new_id(),
                content,
                color: normalize_color(&color.unwrap_or_default()),
                pinned: pinned.unwrap_or(false),
                archived: false,
                deleted: false,
                created_at: stamp.clone(),
                updated_at: stamp,
                deleted_at: None,
            };
            records.push(rec.clone());
            rec
        }
    };

    store::save_notes(&app, &records)?;
    Ok(saved)
}

#[tauri::command]
fn set_pinned(app: AppHandle, id: String, pinned: bool) -> Result<(), String> {
    let mut records = store::load_notes(&app)?;
    let stamp = now_stamp();
    let pos = records
        .iter()
        .position(|r| r.id == id && !r.deleted)
        .ok_or_else(|| "便签不存在或已删除".to_string())?;
    records[pos].pinned = pinned;
    records[pos].updated_at = stamp;
    store::save_notes(&app, &records)
}

#[tauri::command]
fn delete_note(app: AppHandle, id: String) -> Result<(), String> {
    let mut records = store::load_notes(&app)?;
    let stamp = now_stamp();
    // 幂等：找不到（含已是墓碑）也视为删除成功。
    if let Some(pos) = records.iter().position(|r| r.id == id) {
        if !records[pos].deleted {
            records[pos].deleted = true;
            records[pos].deleted_at = Some(stamp.clone());
            records[pos].updated_at = stamp;
            store::save_notes(&app, &records)?;
        }
    }
    Ok(())
}

#[tauri::command]
async fn sync_now(app: AppHandle) -> Result<SyncReport, String> {
    tauri::async_runtime::spawn_blocking(move || sync_blocking(&app))
        .await
        .map_err(|e| format!("同步任务异常：{e}"))?
}

fn sync_blocking(app: &AppHandle) -> Result<SyncReport, String> {
    let cfg = store::load_settings(app)?;
    if cfg.url.trim().is_empty() {
        return Err("未配置 WebDAV 地址".to_string());
    }
    let dav = Dav::new(&cfg.url, &cfg.username, &cfg.password)?;
    let mut records = store::load_notes(app)?;

    // 1) 拉远端并按 LWW + 墓碑合并到本地全集。
    let mut pulled = 0usize;
    if let Some(bytes) = dav.get(REMOTE_FILE)? {
        if !bytes.is_empty() {
            let remote: NotesDoc = serde_json::from_slice(&bytes)
                .map_err(|e| format!("解析远端便签失败：{e}"))?;
            let outcome = merge(&records, &remote);
            pulled = outcome.changed;

            let mut map: HashMap<String, NoteRecord> =
                records.into_iter().map(|r| (r.id.clone(), r)).collect();
            for rec in outcome.upserts {
                map.insert(rec.id.clone(), rec);
            }
            records = map.into_values().collect();
        }
    }

    // 2) 合并后导出全集（活动 + 墓碑）回传，把本地较新状态也带上去。
    let doc = dump(&records);
    let body = serde_json::to_vec(&doc).map_err(|e| format!("序列化同步文档失败：{e}"))?;
    dav.put(REMOTE_FILE, &body)?;

    store::save_notes(app, &records)?;

    let stamp = now_stamp();
    let mut new_cfg = cfg;
    new_cfg.last_sync = Some(stamp.clone());
    store::save_settings(app, &new_cfg)?;

    Ok(SyncReport {
        pulled,
        active: doc.count.unwrap_or(0),
        tombstones: doc.tombstones.len(),
        last_sync: stamp,
    })
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<update::CheckResult, String> {
    tauri::async_runtime::spawn_blocking(move || update::check_blocking(&app))
        .await
        .map_err(|e| format!("检查更新任务异常：{e}"))?
}

#[tauri::command]
async fn download_update(app: AppHandle, info: update::UpdateInfo) -> Result<String, String> {
    update::download(app, info).await
}

#[tauri::command]
fn install_update(app: AppHandle, path: String) -> Result<(), String> {
    update::install(&app, &path)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            app_version,
            get_config,
            save_config,
            list_notes,
            save_note,
            set_pinned,
            delete_note,
            sync_now,
            check_update,
            download_update,
            install_update
        ])
        .run(tauri::generate_context!())
        .expect("启动 PChabit 便签失败");
}
