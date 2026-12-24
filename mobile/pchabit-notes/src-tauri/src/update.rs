//! 应用内升级：从同一个 WebDAV 目录读取更新清单，下载 APK 到应用缓存，
//! 校验大小 / SHA256 后通过系统安装器覆盖安装。
//!
//! 局域网自用场景，不做静默安装（Android 也不允许普通应用静默安装）；
//! 下载完成后由用户在系统弹窗里确认，并首次需允许「安装未知应用」。

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};

use crate::dav::Dav;
use crate::store;

/// NAS WebDAV 目录下的更新清单文件名（与便签文件同目录）。
pub const MANIFEST_FILE: &str = "pchabit-notes-update.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    /// 语义版本名，如 `1.1.0`。
    pub version: String,
    #[serde(default)]
    pub version_code: Option<i64>,
    /// WebDAV 目录下的 APK 文件名（仅文件名，不接受路径穿越）。
    pub apk: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub released_at: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub current: String,
    /// 仅当远端版本更高时为 Some。
    pub update: Option<UpdateInfo>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Progress {
    downloaded: u64,
    total: u64,
    percent: u8,
}

/// 按数字段比较版本（忽略非数字分隔与后缀），缺段视为 0。
fn cmp_version(remote: &str, current: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .filter_map(|p| p.parse().ok())
            .collect()
    };
    let a = parse(remote);
    let b = parse(current);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            std::cmp::Ordering::Equal => continue,
            other => return other,
        }
    }
    std::cmp::Ordering::Equal
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    cmp_version(remote, current) == std::cmp::Ordering::Greater
}

/// 清单中的 APK 必须只是 WebDAV 目录下的单个文件名，不允许路径分隔、`..` 或控制字符。
/// 清单虽来自自有 NAS，但属于可被改写的外部输入，不能直接拼进请求路径。
fn is_safe_apk_name(name: &str) -> bool {
    let n = name.trim();
    if n.is_empty() || n == "." || n == ".." {
        return false;
    }
    if n.contains('/') || n.contains('\\') || n.contains("..") {
        return false;
    }
    if n.chars().any(|c| c.is_control()) {
        return false;
    }
    true
}

pub fn check_blocking(app: &AppHandle) -> Result<CheckResult, String> {
    let current = env!("CARGO_PKG_VERSION").to_string();
    let cfg = store::load_settings(app)?;
    if cfg.url.trim().is_empty() {
        return Err("未配置 WebDAV 地址".to_string());
    }
    let dav = Dav::new(&cfg.url, &cfg.username, &cfg.password)?;

    let Some(bytes) = dav.get(MANIFEST_FILE)? else {
        return Ok(CheckResult { current, update: None });
    };
    if bytes.is_empty() {
        return Ok(CheckResult { current, update: None });
    }

    let info: UpdateInfo =
        serde_json::from_slice(&bytes).map_err(|e| format!("解析更新清单失败：{e}"))?;
    if info.version.trim().is_empty() || info.apk.trim().is_empty() {
        return Err("更新清单缺少 version / apk 字段".to_string());
    }
    if !is_safe_apk_name(&info.apk) {
        return Err("更新清单中的 apk 文件名非法（不允许包含路径或 ..）".to_string());
    }

    let update = if is_newer(&info.version, &current) {
        Some(info)
    } else {
        None
    };
    Ok(CheckResult { current, update })
}

fn cache_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| format!("取缓存目录失败：{e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("建缓存目录失败：{e}"))?;
    Ok(dir)
}

fn cache_apk_path(app: &AppHandle, version: &str) -> Result<PathBuf, String> {
    let safe: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    Ok(cache_dir(app)?.join(format!("pchabit-notes-{safe}.apk")))
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("回读安装包失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)
            .map_err(|e| format!("计算校验和失败：{e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub async fn download(app: AppHandle, info: UpdateInfo) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || download_blocking(&app, &info))
        .await
        .map_err(|e| format!("下载任务异常：{e}"))?
}

/// APK 本质是 ZIP，文件头必须是 `PK`；用于在缺少 SHA256 时也能挡住被当成包体的错误页。
fn verify_apk_magic(path: &Path) -> Result<(), String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("回读安装包失败：{e}"))?;
    let mut head = [0u8; 2];
    let n = f
        .read(&mut head)
        .map_err(|e| format!("读取安装包文件头失败：{e}"))?;
    if n < 2 || &head != b"PK" {
        return Err("下载内容不是有效的 APK（文件头错误），可能是服务器返回了错误页".to_string());
    }
    Ok(())
}

fn download_blocking(app: &AppHandle, info: &UpdateInfo) -> Result<String, String> {
    let cfg = store::load_settings(app)?;
    let dav = Dav::new(&cfg.url, &cfg.username, &cfg.password)?;
    let dest = cache_apk_path(app, &info.version)?;
    // 先写 .part，全部校验通过后再原子改名，避免安装路径上出现半成品 / 被污染的旧包。
    let file_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("update.apk");
    let part = dest.with_file_name(format!("{file_name}.part"));
    let _ = std::fs::remove_file(&part);

    // 进度按百分比变化推送（附带时间节流），避免事件风暴。
    let mut last_emit = Instant::now();
    let mut last_percent: u8 = u8::MAX;
    let found = dav.download_to_file(&info.apk, &part, |downloaded, total| {
        let percent = if total > 0 {
            ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as u8
        } else {
            0
        };
        if percent != last_percent || last_emit.elapsed().as_millis() > 400 {
            let _ = app.emit(
                "update-progress",
                Progress {
                    downloaded,
                    total,
                    percent,
                },
            );
            last_percent = percent;
            last_emit = Instant::now();
        }
    })?;

    if !found {
        let _ = std::fs::remove_file(&part);
        return Err("服务器上找不到该版本 APK（404）".to_string());
    }

    let actual_len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if let Some(want) = info.size {
        if want > 0 && actual_len != want {
            let _ = std::fs::remove_file(&part);
            return Err(format!("安装包大小不符：{actual_len}/{want} 字节"));
        }
    }
    if let Some(want) = info.sha256.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let got = sha256_of(&part)?;
        if !got.eq_ignore_ascii_case(want) {
            let _ = std::fs::remove_file(&part);
            return Err("安装包 SHA256 校验失败，已删除，请重试".to_string());
        }
    }
    if let Err(e) = verify_apk_magic(&part) {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }

    let _ = std::fs::remove_file(&dest);
    std::fs::rename(&part, &dest).map_err(|e| format!("保存安装包失败：{e}"))?;

    let _ = app.emit(
        "update-progress",
        Progress {
            downloaded: actual_len,
            total: actual_len,
            percent: 100,
        },
    );
    Ok(dest.to_string_lossy().to_string())
}

/// 调起系统包安装器。只允许打开本应用缓存目录内的 `.apk`。
pub fn install(app: &AppHandle, path: &str) -> Result<(), String> {
    let p = PathBuf::from(path);
    let cache = cache_dir(app)?;

    let pc = p
        .canonicalize()
        .map_err(|_| "安装包不存在".to_string())?;
    let cc = cache
        .canonicalize()
        .map_err(|e| format!("缓存目录不可用：{e}"))?;
    if !pc.starts_with(&cc)
        || p.extension()
            .and_then(|e| e.to_str())
            .map(|e| !e.eq_ignore_ascii_case("apk"))
            .unwrap_or(true)
    {
        return Err("安装包路径不合法".to_string());
    }

    #[cfg(target_os = "android")]
    {
        let _ = app;
        android_install_apk(&pc)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, &pc);
        Err("安装 APK 仅支持 Android 设备".to_string())
    }
}

/// Android：把 APK 放到框架内部 cacheDir 后经 FileProvider 授权，调起系统安装器。
///
/// 不能直接把应用私有路径传给 Intent：Android 7+ 会抛 FileUriExposedException，
/// 且系统安装器无权读取 `/data/data/<pkg>/cache`。
///
/// 这里不直接使用 Tauri 的 `app_cache_dir()`：它在不同版本可能解析为外部缓存
/// （`getExternalCacheDir`）或带 identifier 子目录，而 Rust `canonicalize()` 还会展开
/// `/data/data -> /data/user/0`、`/storage/emulated/0 -> /data/media/0` 等符号链接，
/// 容易与 `file_paths.xml` 中配置根的字符串前缀不一致，导致
/// `FileProvider.getUriForFile` 抛 "Failed to find configured root"。
/// 因此统一复制到 Android 框架 `Context.getCacheDir()` 下的固定文件，该目录与
/// `file_paths.xml` 的 `cache-path path="."` 严格同源。
#[cfg(target_os = "android")]
fn android_install_apk(file: &Path) -> Result<(), String> {
    use jni::objects::{JObject, JString, JValue};
    use jni::JavaVM;
    use std::mem::ManuallyDrop;

    let ctx = ndk_context::android_context();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) }
        .map_err(|e| format!("获取 JavaVM 失败：{e}"))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|e| format!("附着 JNI 线程失败：{e}"))?;

    // ndk-context 持有的是长期有效的 Activity 全局引用，这里只借用、不能让其 Drop 删除。
    let activity = ManuallyDrop::new(unsafe {
        JObject::from_raw(ctx.context() as jni::sys::jobject)
    });

    // 取出真实 Java 异常的 toString（异常类 + message），再清理 pending exception，
    // 避免前端只看到 jni 笼统的 "Java exception was thrown"。
    fn fail(env: &mut jni::JNIEnv, step: &str, e: jni::errors::Error) -> String {
        let mut detail = String::new();
        if let Ok(throwable) = env.exception_occurred() {
            let _ = env.exception_clear();
            // 必须先 clear 才能在该线程继续调用 throwable 的方法。
            if let Ok(value) = env.call_method(&throwable, "toString", "()Ljava/lang/String;", &[])
            {
                if let Ok(obj) = value.l() {
                    let js = JString::from(obj);
                    // 在 map 内把 JavaStr 消费成 owned String，避免借用跨局部 drop。
                    if let Ok(text) = env.get_string(&js).map(|s| String::from(s)) {
                        detail = text;
                    }
                }
            }
            let _ = env.exception_clear();
        }
        if detail.is_empty() {
            format!("{step}：{e}")
        } else {
            format!("{step}：{detail}")
        }
    }

    // 以框架内部 getCacheDir() 作为授权文件的权威目录。
    let cache_dir = env
        .call_method(&*activity, "getCacheDir", "()Ljava/io/File;", &[])
        .map_err(|e| fail(&mut env, "获取系统缓存目录失败", e))?
        .l()
        .map_err(|e| fail(&mut env, "读取系统缓存目录失败", e))?;
    let cache_path_obj = env
        .call_method(
            &cache_dir,
            "getAbsolutePath",
            "()Ljava/lang/String;",
            &[],
        )
        .map_err(|e| fail(&mut env, "解析系统缓存路径失败", e))?
        .l()
        .map_err(|e| fail(&mut env, "读取系统缓存绝对路径失败", e))?;
    let cache_path_j = JString::from(cache_path_obj);
    let cache_path: String = env
        .get_string(&cache_path_j)
        .map_err(|e| fail(&mut env, "解析系统缓存路径字符串失败", e))?
        .into();

    let dst = std::path::PathBuf::from(&cache_path).join("pchabit-update.apk");
    if dst != file {
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建安装缓存目录失败：{e}"))?;
        }
        std::fs::copy(file, &dst).map_err(|e| {
            format!(
                "复制安装包到系统缓存失败：{e}（{} -> {}）",
                file.display(),
                dst.display()
            )
        })?;
    }
    let path_str = dst.to_string_lossy().to_string();

    let jpath = env
        .new_string(&path_str)
        .map_err(|e| fail(&mut env, "创建路径字符串失败", e))?;
    let file_class = env
        .find_class("java/io/File")
        .map_err(|e| fail(&mut env, "查找 File 类失败", e))?;
    let file_obj = env
        .new_object(
            &file_class,
            "(Ljava/lang/String;)V",
            &[JValue::Object(jpath.as_ref())],
        )
        .map_err(|e| fail(&mut env, "创建 File 对象失败", e))?;

    let pkg = env
        .call_method(
            &*activity,
            "getPackageName",
            "()Ljava/lang/String;",
            &[],
        )
        .map_err(|e| fail(&mut env, "获取包名失败", e))?
        .l()
        .map_err(|e| fail(&mut env, "读取包名返回值失败", e))?;
    let pkg_j = JString::from(pkg);
    let pkg_rust: String = env
        .get_string(&pkg_j)
        .map_err(|e| fail(&mut env, "解析包名失败", e))?
        .into();
    let authority = env
        .new_string(format!("{pkg_rust}.fileprovider"))
        .map_err(|e| fail(&mut env, "创建 FileProvider authority 失败", e))?;

    let fp_class = env
        .find_class("androidx/core/content/FileProvider")
        .map_err(|e| fail(&mut env, "查找 FileProvider 类失败", e))?;
    let uri = env
        .call_static_method(
            &fp_class,
            "getUriForFile",
            "(Landroid/content/Context;Ljava/lang/String;Ljava/io/File;)Landroid/net/Uri;",
            &[
                JValue::Object(&*activity),
                JValue::Object(authority.as_ref()),
                JValue::Object(&file_obj),
            ],
        )
        .map_err(|e| {
            fail(
                &mut env,
                &format!("FileProvider 授权失败（文件：{path_str}）"),
                e,
            )
        })?
        .l()
        .map_err(|e| fail(&mut env, "读取 content URI 失败", e))?;

    let action = env
        .new_string("android.intent.action.VIEW")
        .map_err(|e| fail(&mut env, "创建 Intent action 失败", e))?;
    let intent_class = env
        .find_class("android/content/Intent")
        .map_err(|e| fail(&mut env, "查找 Intent 类失败", e))?;
    let intent = env
        .new_object(
            &intent_class,
            "(Ljava/lang/String;)V",
            &[JValue::Object(action.as_ref())],
        )
        .map_err(|e| fail(&mut env, "创建安装 Intent 失败", e))?;

    let mime = env
        .new_string("application/vnd.android.package-archive")
        .map_err(|e| fail(&mut env, "创建 MIME 失败", e))?;
    env.call_method(
        &intent,
        "setDataAndType",
        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue::Object(&uri), JValue::Object(mime.as_ref())],
    )
    .map_err(|e| fail(&mut env, "设置安装数据类型失败", e))?;

    // FLAG_GRANT_READ_URI_PERMISSION = 0x1
    // FLAG_ACTIVITY_NEW_TASK      = 0x10000000
    env.call_method(
        &intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(0x1000_0001u32 as i32)],
    )
    .map_err(|e| fail(&mut env, "设置 Intent 标志失败", e))?;

    env.call_method(
        &*activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[JValue::Object(&intent)],
    )
    .map_err(|e| {
        fail(
            &mut env,
            "调起系统安装器失败（若提示未知来源，请先在系统设置允许本应用安装应用后点重试）",
            e,
        )
    })?;

    Ok(())
}
