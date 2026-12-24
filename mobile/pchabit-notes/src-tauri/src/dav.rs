//! 极简 WebDAV 客户端（GET / PUT），从桌面壳 `webdav.rs` 精简移植。
//!
//! 只支持 `http://` 明文：手机与家里 NAS（如 `http://192.168.x.x:5005`）
//! 在同一局域网使用。不引 reqwest/TLS，交叉编译到安卓零原生依赖。

use std::fs::File;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

pub struct Dav {
    host: String,
    port: u16,
    /// 形如 `/PChabit`（不带结尾斜杠）
    base: String,
    auth: Option<String>,
}

impl Dav {
    pub fn new(url: &str, user: &str, pass: &str) -> Result<Dav, String> {
        let url = url.trim();
        let rest = url
            .strip_prefix("http://")
            .ok_or_else(|| format!("目前只支持 http:// 的 WebDAV 地址（当前 {url}）"))?;
        let (hostport, path) = match rest.find('/') {
            Some(i) => (&rest[..i], &rest[i..]),
            None => (rest, "/"),
        };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse::<u16>().unwrap_or(80)),
            None => (hostport.to_string(), 80),
        };
        let base = path.trim_end_matches('/').to_string();
        let auth = if user.trim().is_empty() {
            None
        } else {
            Some(format!("Basic {}", base64(&format!("{user}:{pass}"))))
        };
        Ok(Dav { host, port, base, auth })
    }

    fn send(
        &self,
        method: &str,
        rel: &str,
        content_type: Option<&str>,
        body: Option<&[u8]>,
    ) -> Result<(u16, Vec<u8>), String> {
        let path = format!("{}/{}", self.base, rel.trim_start_matches('/'));
        let mut stream = TcpStream::connect((self.host.as_str(), self.port)).map_err(|e| {
            format!("连不上 {}:{}（{e}）。请确认手机与 NAS 在同一 WiFi、地址端口正确。", self.host, self.port)
        })?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nUser-Agent: PChabitNotesMobile/1.0\r\n",
            self.host, self.port
        );
        if let Some(a) = &self.auth {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        if let Some(ct) = content_type {
            req.push_str(&format!("Content-Type: {ct}\r\n"));
        }
        if let Some(b) = body {
            req.push_str(&format!("Content-Length: {}\r\n", b.len()));
        }
        req.push_str("\r\n");

        stream.write_all(req.as_bytes()).map_err(|e| format!("写请求失败：{e}"))?;
        if let Some(b) = body {
            stream.write_all(b).map_err(|e| format!("写请求体失败：{e}"))?;
        }

        let mut buf = Vec::new();
        stream.read_to_end(&mut buf).map_err(|e| format!("读响应失败：{e}"))?;
        parse_response(&buf)
    }

    /// 下载文件；404 / 4xx 视为不存在（None），网络 / 解析错误才是 Err。
    pub fn get(&self, rel: &str) -> Result<Option<Vec<u8>>, String> {
        let (code, body) = self.send("GET", rel, None, None)?;
        match code {
            200..=299 => Ok(Some(body)),
            401 | 403 => Err("WebDAV 用户名或密码错误（401/403）".to_string()),
            404 => Ok(None),
            other => Err(format!("下载返回 HTTP {other}")),
        }
    }

    /// 流式下载文件到本地（用于 APK 更新包），按已读字节回调进度。
    /// 404 返回 `Ok(false)`；成功 `Ok(true)`；认证 / 网络 / 不完整返回 `Err`。
    pub fn download_to_file<F>(
        &self,
        rel: &str,
        dest: &Path,
        mut on_progress: F,
    ) -> Result<bool, String>
    where
        F: FnMut(u64, u64),
    {
        let path = format!("{}/{}", self.base, rel.trim_start_matches('/'));
        let mut stream = TcpStream::connect((self.host.as_str(), self.port)).map_err(|e| {
            format!("连不上 {}:{}（{e}）。请确认手机与 NAS 在同一 WiFi。", self.host, self.port)
        })?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(120)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));

        let mut req = format!(
            "GET {path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\nUser-Agent: PChabitNotesMobile\r\n",
            self.host, self.port
        );
        if let Some(a) = &self.auth {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).map_err(|e| format!("写请求失败：{e}"))?;

        // 读到响应头结束（header 与首块 body 可能在同一次读取里）。
        let mut acc: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 16 * 1024];
        let header_end;
        loop {
            let n = stream.read(&mut tmp).map_err(|e| format!("读响应头失败：{e}"))?;
            if n == 0 {
                return Err("响应头不完整（连接提前关闭）".to_string());
            }
            acc.extend_from_slice(&tmp[..n]);
            if let Some(p) = acc.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = p;
                break;
            }
            if acc.len() > 65536 {
                return Err("响应头过大".to_string());
            }
        }

        let head = String::from_utf8_lossy(&acc[..header_end]).to_string();
        let code: u16 = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| "响应状态行读不出状态码".to_string())?;
        match code {
            200..=299 => {}
            401 | 403 => return Err("WebDAV 用户名或密码错误（401/403）".to_string()),
            404 => return Ok(false),
            other => return Err(format!("下载返回 HTTP {other}")),
        }

        let lower = head.to_ascii_lowercase();
        let chunked = lower.contains("transfer-encoding: chunked");
        let total = lower
            .lines()
            .find_map(|l| l.strip_prefix("content-length:"))
            .and_then(|v| v.trim().parse::<u64>().ok());

        let mut file = File::create(dest).map_err(|e| format!("创建本地文件失败：{e}"))?;
        let mut downloaded = 0u64;
        let prefix = acc[header_end + 4..].to_vec();

        if chunked {
            let mut all = prefix;
            stream.read_to_end(&mut all).map_err(|e| format!("读响应体失败：{e}"))?;
            let body = dechunk(&all);
            file.write_all(&body).map_err(|e| format!("写文件失败：{e}"))?;
            downloaded = body.len() as u64;
            on_progress(downloaded, downloaded);
        } else {
            if !prefix.is_empty() {
                file.write_all(&prefix).map_err(|e| format!("写文件失败：{e}"))?;
                downloaded += prefix.len() as u64;
                on_progress(downloaded, total.unwrap_or(downloaded));
            }
            loop {
                let n = stream.read(&mut tmp).map_err(|e| format!("读响应体失败：{e}"))?;
                if n == 0 {
                    break;
                }
                file.write_all(&tmp[..n]).map_err(|e| format!("写文件失败：{e}"))?;
                downloaded += n as u64;
                on_progress(downloaded, total.unwrap_or(downloaded));
            }
        }
        file.sync_all().ok();

        if let Some(t) = total {
            if downloaded != t {
                let _ = std::fs::remove_file(dest);
                return Err(format!("下载不完整：{downloaded}/{t} 字节"));
            }
        }
        Ok(true)
    }

    /// 上传（覆盖）文件。
    pub fn put(&self, rel: &str, bytes: &[u8]) -> Result<u16, String> {
        let (code, _) = self.send(
            "PUT",
            rel,
            Some("application/json; charset=utf-8"),
            Some(bytes),
        )?;
        if !(200..=299).contains(&code) {
            if code == 401 || code == 403 {
                return Err("WebDAV 用户名或密码错误（401/403）".to_string());
            }
            return Err(format!("上传返回 HTTP {code}"));
        }
        Ok(code)
    }
}

fn parse_response(buf: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let sep = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "响应没有头部结束标记".to_string())?;
    let head = String::from_utf8_lossy(&buf[..sep]).to_string();
    let mut body = buf[sep + 4..].to_vec();
    let code: u16 = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "响应状态行读不出状态码".to_string())?;
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body = dechunk(&body);
    }
    Ok((code, body))
}

fn dechunk(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut pos = 0;
    loop {
        let line_end = match raw[pos..].windows(2).position(|w| w == b"\r\n") {
            Some(i) => pos + i,
            None => break,
        };
        let size_txt = String::from_utf8_lossy(&raw[pos..line_end]);
        let size_txt = size_txt.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_txt, 16) else { break };
        if size == 0 {
            break;
        }
        let start = line_end + 2;
        let end = (start + size).min(raw.len());
        out.extend_from_slice(&raw[start..end]);
        pos = end + 2;
        if pos >= raw.len() {
            break;
        }
    }
    out
}

fn base64(input: &str) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = input.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(((b1 & 0x0F) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b2 & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}
