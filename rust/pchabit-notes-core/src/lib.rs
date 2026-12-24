//! PChabit 便签多端同步核心（桌面 Rust 壳 / 安卓 Tauri 端共用）。
//!
//! # 远端文件 `pchabit_notes.json` 协议
//!
//! ```json
//! {
//!   "version": 2,
//!   "count": 2,
//!   "items": [
//!     {"id":"...","color":"yellow","content":"...","pinned":false,
//!      "archived":false,"createdAt":"...","updatedAt":"..."}
//!   ],
//!   "tombstones": [
//!     {"id":"...","deletedAt":"...","updatedAt":"..."}
//!   ]
//! }
//! ```
//!
//! - `items` 只放**未删除**便签；删除通过 `tombstones` 传播，避免“手机删了、
//!   电脑旧全集又把它传回复活”。
//! - 冲突按 `updatedAt`（删除记录用 `deletedAt`，PC 软删除时两者同时刷新）
//!   最后写入获胜（LWW）。时间戳是固定宽度 `yyyy-MM-dd HH:mm:ss.fffffff`，
//!   字典序与时间序一致，可直接字符串比较。
//! - 旧版（version 缺省、无 tombstones / archived）文档可正常解析：
//!   缺字段按 `false` / 空处理，且“远端没提到的 id”绝不视为删除。

use serde::{Deserialize, Serialize};

/// 协议版本（写入新生成的文档）。
pub const PROTOCOL_VERSION: u32 = 2;

/// 与桌面端一致的合法色板；非法值回落 yellow。
pub const NOTE_COLORS: &[&str] = &["yellow", "green", "pink", "blue", "purple"];

/// 一条便签的同步状态（活动或已删除）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NoteRecord {
    pub id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub archived: bool,
    /// 是否软删除。序列化时始终带出（活动为 false），方便强类型端处理。
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
}

fn default_color() -> String {
    "yellow".to_string()
}

/// 删除墓碑：只需要 id 与删除时间。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Tombstone {
    pub id: String,
    #[serde(default)]
    pub deleted_at: String,
    /// 旧实现可能只刷 UpdatedAt；缺省时与 deletedAt 互为兜底。
    #[serde(default)]
    pub updated_at: String,
}

/// 远端 / 本地交换文档。`count` 仅为人类可读冗余，合并以数组为准。
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NotesDoc {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(default)]
    pub items: Vec<NoteRecord>,
    #[serde(default)]
    pub tombstones: Vec<Tombstone>,
}

/// 合并结果：调用方需要落库 / 落盘的远端新状态，以及变更条数。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MergeOutcome {
    /// 需要 upsert 的记录（含应软删除的墓碑记录）。
    pub upserts: Vec<NoteRecord>,
    /// `upserts.len()`，便于日志 / 返回值直接使用。
    pub changed: usize,
}

impl NoteRecord {
    /// 该记录用于 LWW 比较的版本时间：删除态优先取 deletedAt。
    pub fn version_time(&self) -> &str {
        if self.deleted {
            if let Some(d) = &self.deleted_at {
                if !d.is_empty() {
                    return d.as_str();
                }
            }
        }
        &self.updated_at
    }
}

impl Tombstone {
    fn version_time(&self) -> &str {
        if !self.deleted_at.is_empty() {
            &self.deleted_at
        } else {
            &self.updated_at
        }
    }

    fn into_record(self) -> NoteRecord {
        let when = if !self.deleted_at.is_empty() {
            self.deleted_at.clone()
        } else {
            self.updated_at.clone()
        };
        NoteRecord {
            id: self.id,
            content: String::new(),
            color: default_color(),
            pinned: false,
            archived: false,
            deleted: true,
            created_at: String::new(),
            updated_at: if self.updated_at.is_empty() {
                when.clone()
            } else {
                self.updated_at
            },
            deleted_at: Some(when),
        }
    }
}

/// 规范化颜色（非法 / 空值回落 yellow）。
pub fn normalize_color(color: &str) -> String {
    let c = color.trim().to_lowercase();
    NOTE_COLORS
        .iter()
        .find(|x| **x == c)
        .map(|x| x.to_string())
        .unwrap_or_else(default_color)
}

/// 把一批本地记录打包成可上传 / 可写盘的文档（活动 items + 删除 tombstones）。
///
/// 排序与桌面端一致：置顶优先，其次更新时间倒序；墓碑按删除时间倒序。
pub fn dump(records: &[NoteRecord]) -> NotesDoc {
    let mut items: Vec<NoteRecord> = records
        .iter()
        .filter(|r| !r.deleted)
        .cloned()
        .collect();
    items.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut tombstones: Vec<Tombstone> = records
        .iter()
        .filter(|r| r.deleted)
        .map(|r| Tombstone {
            id: r.id.clone(),
            deleted_at: r
                .deleted_at
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| r.updated_at.clone()),
            updated_at: r.updated_at.clone(),
        })
        .collect();
    tombstones.sort_by(|a, b| b.version_time().cmp(a.version_time()));

    NotesDoc {
        version: Some(PROTOCOL_VERSION),
        count: Some(items.len()),
        items,
        tombstones,
    }
}

/// 合并远端文档到本地状态。
///
/// 只产出“远端比本地新”的 upsert；本地较新的记录不在结果里，调用方保留即可，
/// 随后用 [`dump`] 重新导出全集上传，从而把本地新状态回传。
/// 远端未提及的本地 id 一律保留（删除只能靠墓碑，不能靠“数组里缺失”）。
pub fn merge(local: &[NoteRecord], remote: &NotesDoc) -> MergeOutcome {
    let known: std::collections::HashMap<&str, &NoteRecord> =
        local.iter().map(|r| (r.id.as_str(), r)).collect();

    let mut candidates: Vec<NoteRecord> = Vec::new();

    for item in &remote.items {
        if item.id.trim().is_empty() {
            continue;
        }
        let mut rec = item.clone();
        rec.color = normalize_color(&rec.color);
        // 活动数组里的记录一律视为未删除；未来若显式带 deleted=true 也尊重。
        if rec.deleted {
            if rec.deleted_at.is_none() {
                rec.deleted_at = Some(rec.updated_at.clone());
            }
        } else {
            rec.deleted_at = None;
        }
        if rec.created_at.is_empty() && !rec.updated_at.is_empty() {
            rec.created_at = rec.updated_at.clone();
        }
        candidates.push(rec);
    }

    for t in &remote.tombstones {
        if t.id.trim().is_empty() {
            continue;
        }
        // 若同一 id 同时出现在 items 与 tombstones（异常文档），以版本时间更新者为准：
        // 先放墓碑，后面用 items 同 id 比较时由 LWW 决定，因此这里直接转记录，
        // 与 items 一起按时间归并。
        candidates.push(t.clone().into_record());
    }

    // 同一文档内若 id 重复（items 与墓碑 / 重复项），先按版本时间取最新。
    let mut newest: std::collections::HashMap<String, NoteRecord> = std::collections::HashMap::new();
    for rec in candidates {
        match newest.get(&rec.id) {
            Some(prev) if prev.version_time() >= rec.version_time() => {}
            _ => {
                newest.insert(rec.id.clone(), rec);
            }
        }
    }

    let mut upserts = Vec::new();
    for (id, remote_rec) in newest {
        let apply = match known.get(id.as_str()) {
            None => true,
            Some(local_rec) => remote_rec.version_time() > local_rec.version_time(),
        };
        if apply {
            upserts.push(remote_rec);
        }
    }

    // 稳定顺序，便于测试与日志。
    upserts.sort_by(|a, b| a.id.cmp(&b.id));
    let changed = upserts.len();
    MergeOutcome { upserts, changed }
}

/// 当前时间戳：`yyyy-MM-dd HH:mm:ss.fffffff`（固定 UTC+8，毫秒精度后补 4 个 0）。
///
/// 与桌面 `pchabit-datad::now_stamp` 逐字节同格式，保证字符串 LWW 可比。
pub fn now_stamp() -> String {
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let local = ms + 8 * 3_600_000;
    let days = local.div_euclid(86_400_000);
    let rem = local.rem_euclid(86_400_000);
    let h = rem / 3_600_000;
    let m = (rem / 60_000) % 60;
    let s = (rem / 1000) % 60;
    let frac = (rem % 1000) * 10_000;
    format!("{} {h:02}:{m:02}:{s:02}.{frac:07}", civil_from_days(days))
}

/// 生成 GUID 形状的随机 Id（不引 uuid：纳秒 + 进程 id 做种子的 xorshift）。
pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut seed = nanos ^ ((std::process::id() as u128) << 64) ^ 0x9e37_79b9_7f4a_7c15;
    let mut hex = String::with_capacity(32);
    for _ in 0..32 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        hex.push(std::char::from_digit((seed % 16) as u32, 16).unwrap_or('0'));
    }
    format!(
        "{}-{}-4{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[13..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// Howard Hinnant 的 days-since-epoch → `yyyy-MM-dd`（UTC+8 已在调用前偏移）。
fn civil_from_days(z: i64) -> String {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active(id: &str, content: &str, updated: &str) -> NoteRecord {
        NoteRecord {
            id: id.into(),
            content: content.into(),
            color: "yellow".into(),
            pinned: false,
            archived: false,
            deleted: false,
            created_at: updated.into(),
            updated_at: updated.into(),
            deleted_at: None,
        }
    }

    fn doc_with(items: Vec<NoteRecord>, tombstones: Vec<Tombstone>) -> NotesDoc {
        NotesDoc { version: Some(2), count: None, items, tombstones }
    }

    #[test]
    fn new_remote_note_is_inserted() {
        let local = vec![];
        let remote = doc_with(vec![active("a", "你好", "2026-12-17 01:00:00.0000000")], vec![]);
        let out = merge(&local, &remote);
        assert_eq!(out.changed, 1);
        assert_eq!(out.upserts[0].content, "你好");
        assert!(!out.upserts[0].deleted);
    }

    #[test]
    fn newer_remote_content_overwrites() {
        let local = vec![active("a", "旧", "2026-12-17 01:00:00.0000000")];
        let remote = doc_with(
            vec![active("a", "新", "2026-12-17 02:00:00.0000000")],
            vec![],
        );
        let out = merge(&local, &remote);
        assert_eq!(out.changed, 1);
        assert_eq!(out.upserts[0].content, "新");
    }

    #[test]
    fn older_remote_does_not_overwrite_local() {
        let local = vec![active("a", "本地新", "2026-12-17 03:00:00.0000000")];
        let remote = doc_with(
            vec![active("a", "远端旧", "2026-12-17 02:00:00.0000000")],
            vec![],
        );
        let out = merge(&local, &remote);
        assert_eq!(out.changed, 0);
    }

    #[test]
    fn tombstone_deletes_active_note() {
        let local = vec![active("a", "内容", "2026-12-17 01:00:00.0000000")];
        let remote = doc_with(
            vec![],
            vec![Tombstone {
                id: "a".into(),
                deleted_at: "2026-12-17 04:00:00.0000000".into(),
                updated_at: "2026-12-17 04:00:00.0000000".into(),
            }],
        );
        let out = merge(&local, &remote);
        assert_eq!(out.changed, 1);
        assert!(out.upserts[0].deleted);
        assert_eq!(
            out.upserts[0].deleted_at.as_deref(),
            Some("2026-12-17 04:00:00.0000000")
        );
    }

    #[test]
    fn stale_tombstone_does_not_resurrect_deleted_local() {
        // 本地删除时间更晚，远端旧墓碑 / 旧活动都不能回退它。
        let mut local = active("a", "", "2026-12-17 05:00:00.0000000");
        local.deleted = true;
        local.deleted_at = Some("2026-12-17 05:00:00.0000000".into());

        let remote_old_active = doc_with(
            vec![active("a", "旧内容", "2026-12-17 02:00:00.0000000")],
            vec![],
        );
        assert_eq!(merge(&[local.clone()], &remote_old_active).changed, 0);

        let remote_old_tomb = doc_with(
            vec![],
            vec![Tombstone {
                id: "a".into(),
                deleted_at: "2026-12-17 03:00:00.0000000".into(),
                updated_at: "2026-12-17 03:00:00.0000000".into(),
            }],
        );
        assert_eq!(merge(&[local], &remote_old_tomb).changed, 0);
    }

    #[test]
    fn archived_and_pinned_roundtrip() {
        let mut n = active("a", "x", "2026-12-17 01:00:00.0000000");
        n.archived = true;
        n.pinned = true;
        let doc = dump(&[n]);
        let json = serde_json::to_string(&doc).unwrap();
        let back: NotesDoc = serde_json::from_str(&json).unwrap();
        assert_eq!(back.items[0].archived, true);
        assert_eq!(back.items[0].pinned, true);
        assert_eq!(back.version, Some(PROTOCOL_VERSION));
    }

    #[test]
    fn legacy_doc_without_tombstones_and_archived_parses() {
        let raw = r#"{"count":1,"items":[
          {"id":"x","content":"老格式","color":"blue","pinned":false,
           "createdAt":"2026-11-01 00:00:00.0000000",
           "updatedAt":"2026-11-01 00:00:00.0000000"}]}"#;
        let doc: NotesDoc = serde_json::from_str(raw).unwrap();
        assert_eq!(doc.version, None);
        assert_eq!(doc.tombstones.len(), 0);
        assert_eq!(doc.items[0].archived, false);
        assert_eq!(doc.items[0].color, "blue");

        // 老文档里没提到的本地 id 不能被当成删除。
        let local = vec![active("keep", "保留", "2026-12-01 00:00:00.0000000")];
        let out = merge(&local, &doc);
        assert!(out.upserts.iter().all(|r| r.id != "keep"));
        assert_eq!(out.changed, 1); // 仅 x 新增
    }

    #[test]
    fn dump_separates_items_and_tombstones() {
        let mut alive = active("a", "活", "2026-12-17 01:00:00.0000000");
        alive.pinned = true;
        let mut dead = active("b", "", "2026-12-17 02:00:00.0000000");
        dead.deleted = true;
        dead.deleted_at = Some("2026-12-17 02:00:00.0000000".into());

        let doc = dump(&[dead, alive]);
        assert_eq!(doc.items.len(), 1);
        assert_eq!(doc.items[0].id, "a"); // 置顶排前
        assert_eq!(doc.tombstones.len(), 1);
        assert_eq!(doc.tombstones[0].id, "b");
    }

    #[test]
    fn stamp_format_is_fixed_width_and_comparable() {
        let s = now_stamp();
        assert_eq!(s.len(), 27, "格式 yyyy-MM-dd HH:mm:ss.fffffff 共 27 字符: {s}");
        assert!(s.starts_with("20"));
    }

    #[test]
    fn id_is_guid_shape() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(id.chars().filter(|c| *c == '-').count(), 4);
    }

    #[test]
    fn invalid_color_falls_back() {
        assert_eq!(normalize_color("purple"), "purple");
        assert_eq!(normalize_color("RED"), "yellow");
        assert_eq!(normalize_color("  "), "yellow");
    }
}
