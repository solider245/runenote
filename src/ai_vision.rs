//! # RuneNote Vision：本地图片 → OpenAI 兼容 chat content parts
//!
//! 纯函数、可离线测试的 vision 支持。从 vault 里读图片、生成 base64 data URI，
//! 并组装 `[{type:"text",text:...},{type:"image_url",image_url:{url:…}}, …]` 这样的
//! OpenAI 兼容 chat content 数组与请求体骨架。
//!
//! 本模块**不发送任何网络请求、不写磁盘**：只负责读取 + 校验 + 构造请求体；
//! 真正的发送由整合层在“发送前确认”之后通过 chat/completions 完成。
//!
//! ## 图片来源限制（本模块强制，整合层无需再校验）
//! - 只读取 `root`（vault 根）以内的**安全相对路径**：拒绝绝对路径、URL
//!   scheme（`http:`/`https:`/`file:`/`data:`/…）、反斜杠、隐藏目录（任何分段以
//!   `.` 开头）、`..` 穿越出根、不存在的文件、非普通文件，以及 canonicalize 后
//!   落在 vault 根外的文件（含越界 symlink）。
//! - 仅允许扩展名 `png/jpg/jpeg/gif/webp`（不区分大小写）；单张 ≤ 4 MiB；一次
//!   最多 2 张。通过文件头魔术数（magic bytes）再校验一遍，损坏或伪装的图片
//!   被拒绝。
//! - 所有错误均返回带中文可操作提示的 [`VisionError`]，可直接由 UI 层 toast。
//!
//! ## 显式调用约定（整合层必读）
//! - 仅在用户显式触发「让 AI 看这张图 / 图片转文字」等动作时调用 [`load_images`]；
//!   不在普通文本对话中悄悄附图，不自动关联笔记里的图片。
//! - `root` 必须是 vault 根目录，`rels` 必须是相对于 vault 的相对路径；路径
//!   合法性在读取前就被拒绝，整合层无需再做越界检查。
//! - [`content_parts`] / [`user_message`] 产出的内容可直接嵌入 user 消息的
//!   `content` 字段；system 提示与历史消息由整合层拼接（可参考
//!   `crate::ai::build_request` 的组装方式）。
//! - [`vision_request_body`] 只构造 `POST /chat/completions` 请求体骨架，不发送。
//!
//! 本模块的公共 API 供 Wave-2 整合层调用，并在下方单元测试中被覆盖；
//! `cargo check --bin` 不编译 `#[cfg(test)]` 代码，因此在此作用域内允许 dead_code，
//! 避免为“尚未被整合层引用”的纯 API 产生警告。
#![allow(dead_code)]

use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 允许的图片扩展名（不区分大小写）：png / jpg / jpeg / gif / webp。
pub const VISION_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];
/// 单张图片硬上限：4 MiB = 4_194_304 字节。
pub const MAX_IMAGE_BYTES: u64 = 4 * 1024 * 1024;
/// 一次请求最多附带的图片张数。
pub const MAX_IMAGE_COUNT: usize = 2;
/// 单条相对路径的最大长度，防止异常过长的输入。
const MAX_REL_LEN: usize = 4096;

/// 已读取并校验好的一张图片，可直接用于构造 content part。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreparedImage {
    /// 相对 vault 根的路径（正斜杠），用于错误提示与审计日志。
    pub rel: String,
    /// MIME 类型：`image/png` / `image/jpeg` / `image/gif` / `image/webp`。
    pub mime: String,
    /// 原始图片字节。
    pub bytes: Vec<u8>,
    /// data URI：`data:image/png;base64,……`，可直接填入 `image_url.url`。
    pub data_uri: String,
}

/// OpenAI 兼容 chat content 的一部分，序列化为：
/// - 文本：`{ "type": "text", "text": "..." }`
/// - 图片：`{ "type": "image_url", "image_url": { "url": "data:…;base64,…" } }`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    /// 文本部分。
    Text { text: String },
    /// 图片部分。
    ImageUrl { image_url: ImageUrlPart },
}

/// `image_url` 子对象。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageUrlPart {
    /// data URI，例如 `data:image/png;base64,iVBORw0KGgo…`。
    pub url: String,
    /// 可选的 `low` / `high`；整合层未指定时不序列化此字段。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 可操作的中文错误：UI 层可直接 toast，无需二次加工。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VisionError {
    /// 给定的图片数量超过上限。
    TooManyImages { given: usize, limit: usize },
    /// 扩展名不在允许列表里。
    UnsupportedExtension { ext: String, allowed: &'static [&'static str] },
    /// 不是 vault 内的安全相对路径（绝对路径 / URL scheme / 反斜杠）。
    PathNotRelative { rel: String },
    /// 相对路径会越出 vault 根（`..` 穿越或 canonicalize 后落在根外）。
    PathEscape { rel: String },
    /// 路径中含隐藏目录/文件（`.` 开头的分段）。
    HiddenSegment { rel: String },
    /// 文件不存在。
    NotFound { rel: String },
    /// 不是普通文件（目录、特殊文件等）。
    NotAFile { rel: String },
    /// 文件为空。
    EmptyImage { rel: String },
    /// 文件超过 4 MiB。
    TooLarge { rel: String, bytes: u64, limit: u64 },
    /// 文件头魔术数不匹配，当作坏图拒绝。
    NotAnImage { rel: String, mime: String },
    /// 读取时的 OS 错误。
    IoError { rel: String, os: String },
}

impl fmt::Display for VisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VisionError::TooManyImages { given, limit } => write!(
                f,
                "最多只能附 {limit} 张图片（已选 {given} 张）：请去掉多余的图片再发送。"
            ),
            VisionError::UnsupportedExtension { ext, allowed } => write!(
                f,
                "不支持的图片类型“{ext}”：只允许 {}，请换成支持的格式后再试。",
                allowed.join("/")
            ),
            VisionError::PathNotRelative { rel } => write!(
                f,
                "图片路径“{rel}”必须是 vault 内的相对路径：不支持绝对路径或网络地址，请在笔记里选本地图片。"
            ),
            VisionError::PathEscape { rel } => write!(
                f,
                "图片路径“{rel}”会越出 vault 根目录，出于安全考虑被拒绝：请使用不含 `..` 穿越的相对路径。"
            ),
            VisionError::HiddenSegment { rel } => write!(
                f,
                "图片路径“{rel}”包含隐藏目录（`.` 开头）：不允许读取，请改用非隐藏文件夹里的图片。"
            ),
            VisionError::NotFound { rel } => write!(
                f,
                "找不到图片“{rel}”：请确认文件在 vault 内，且路径拼写正确。"
            ),
            VisionError::NotAFile { rel } => write!(
                f,
                "“{rel}”不是普通图片文件：只能发送 png/jpg/jpeg/gif/webp 图片。"
            ),
            VisionError::EmptyImage { rel } => write!(
                f,
                "图片“{rel}”是空的：请换一张有效的图片再发送。"
            ),
            VisionError::TooLarge { rel, bytes, limit } => write!(
                f,
                "图片“{rel}”过大（{} 字节，上限 {} MiB）：请压缩后再选。",
                bytes,
                limit / 1_048_576
            ),
            VisionError::NotAnImage { rel, mime } => write!(
                f,
                "“{rel}”不是有效的 {mime} 图片：文件可能已损坏或后缀不对，请换一张完整的图片。"
            ),
            VisionError::IoError { rel, os } => write!(
                f,
                "读取图片“{rel}”失败：{os}，请检查文件权限后重试。"
            ),
        }
    }
}

impl std::error::Error for VisionError {}

/// 把扩展名（不带点，不区分大小写）映射到 MIME 类型；不在允许列表里返回 `None`。
pub fn mime_of(rel: &str) -> Option<&'static str> {
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())?;
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// base64 编码后的字节长度（RFC 4648，含 `=` 填充）。
fn base64_len(bytes: usize) -> usize {
    bytes.div_ceil(3) * 4
}

/// 把 `bytes` 的 base64 直接追加到 `out`，不产生中间字符串。
fn push_base64(out: &mut String, bytes: &[u8]) {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).map(|&b| b as u32).unwrap_or(0);
        let b2 = chunk.get(2).map(|&b| b as u32).unwrap_or(0);
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
}

/// 标准 base64 编码（RFC 4648，带 `=` 填充），不依赖外部 crate。
pub fn to_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(base64_len(bytes.len()));
    push_base64(&mut out, bytes);
    out
}

/// 标准 base64 解码（RFC 4648），供测试与整合层校验外部 data URI 复用。
pub fn from_base64(s: &str) -> Option<Vec<u8>> {
    if s.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    for chunk in s.as_bytes().chunks(4) {
        let [a, b, c, d] = chunk else { return None };
        let va = b64_val(*a)?;
        let vb = b64_val(*b)?;
        let mut triple = (va as u32) << 18 | (vb as u32) << 12;
        out.push((triple >> 16) as u8);
        if *c != b'=' {
            let vc = b64_val(*c)?;
            triple |= (vc as u32) << 6;
            out.push(((triple >> 8) & 0xFF) as u8);
            if *d != b'=' {
                let vd = b64_val(*d)?;
                triple |= vd as u32;
                out.push((triple & 0xFF) as u8);
            }
        }
    }
    Some(out)
}

fn b64_val(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// 解析 `data:image/<mime>;base64,<payload>` 为 `(mime, 解码后的字节)`；不匹配返回 `None`。
pub fn parse_data_uri(uri: &str) -> Option<(String, Vec<u8>)> {
    let rest = uri.strip_prefix("data:")?;
    let (mime, rest) = rest.split_once(';')?;
    let payload = rest.strip_prefix("base64,")?;
    let bytes = from_base64(payload)?;
    Some((mime.to_string(), bytes))
}

/// True 当 `src` 带有 URL scheme（`http:`/`https:`/`file:`/`data:`/`C:` 等）。
fn looks_like_url(src: &str) -> bool {
    let Some((scheme, _)) = src.split_once(':') else { return false };
    !scheme.is_empty()
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// 把 vault-relative 路径规范化为 vault 内的分段，并识别出越界/非法语法。
/// 返回的 `PathBuf` 仅含普通分段（正斜杠），可安全 `root.join(norm)`。
fn normalize_vision_rel(rel: &str) -> Result<PathBuf, VisionError> {
    let rel = rel.trim();
    if rel.is_empty() {
        return Err(VisionError::PathNotRelative {
            rel: rel.to_string(),
        });
    }
    if rel.len() > MAX_REL_LEN || rel.contains('\\') || looks_like_url(rel) {
        return Err(VisionError::PathNotRelative {
            rel: rel.to_string(),
        });
    }
    let mut parts: Vec<&str> = Vec::new();
    for comp in Path::new(rel).components() {
        match comp {
            Component::Normal(part) => {
                let part = part
                    .to_str()
                    .ok_or_else(|| VisionError::PathNotRelative {
                        rel: rel.to_string(),
                    })?;
                if part.starts_with('.') {
                    return Err(VisionError::HiddenSegment {
                        rel: rel.to_string(),
                    });
                }
                parts.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if parts.is_empty() {
                    return Err(VisionError::PathEscape {
                        rel: rel.to_string(),
                    });
                }
                parts.pop();
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(VisionError::PathNotRelative {
                    rel: rel.to_string(),
                });
            }
        }
    }
    if parts.is_empty() {
        return Err(VisionError::PathNotRelative {
            rel: rel.to_string(),
        });
    }
    Ok(parts.iter().collect())
}

/// 校验并定位单张图片：语法 → 存在性 → 普通文件 → 越界（canonicalize 前缀检查）。
/// 返回规范化路径与文件长度，调用方无需再次 `stat`。
fn resolve_image(root: &Path, rel: &str) -> Result<(PathBuf, u64), VisionError> {
    let norm = normalize_vision_rel(rel)?;
    let path = root.join(&norm);
    let meta = match fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(VisionError::NotFound {
                rel: rel.to_string(),
            })
        }
        Err(e) => {
            return Err(VisionError::IoError {
                rel: rel.to_string(),
                os: e.to_string(),
            })
        }
    };
    if !meta.is_file() {
        return Err(VisionError::NotAFile {
            rel: rel.to_string(),
        });
    }
    let root_canon = fs::canonicalize(root).map_err(|e| VisionError::IoError {
        rel: rel.to_string(),
        os: e.to_string(),
    })?;
    let file_canon = fs::canonicalize(&path).map_err(|e| VisionError::IoError {
        rel: rel.to_string(),
        os: e.to_string(),
    })?;
    if !file_canon.starts_with(&root_canon) {
        return Err(VisionError::PathEscape {
            rel: rel.to_string(),
        });
    }
    Ok((file_canon, meta.len()))
}

/// 文件头魔术数校验：损坏或伪装的图片（后缀对不上内容）会被拒绝。
fn matches_signature(bytes: &[u8], mime: &str) -> bool {
    match mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
        "image/gif" => bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "image/webp" => {
            bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP"
        }
        _ => false,
    }
}

/// 从 vault 里读取并校验 `rels` 中的图片，按给定顺序返回。
///
/// - `rels.len() > MAX_IMAGE_COUNT` 直接返回 `TooManyImages`，不再逐个读取。
/// - 每张图依次：拒绝非法路径 → 校验扩展名 → 存在性/普通文件/大小 → 读取 → 空
///   文件 → 超限 → 魔术数；任一失败立即返回中文可操作错误。
///
/// `root` 必须是 vault 根目录，`rels` 必须是相对于 vault 的相对路径；绝对路径、
/// 路径穿越、URL 等会被拒绝，不会读取 vault 外的任何文件。
pub fn load_images(root: &Path, rels: &[&str]) -> Result<Vec<PreparedImage>, VisionError> {
    if rels.len() > MAX_IMAGE_COUNT {
        return Err(VisionError::TooManyImages {
            given: rels.len(),
            limit: MAX_IMAGE_COUNT,
        });
    }
    let mut out = Vec::with_capacity(rels.len());
    for rel in rels {
        let rel = rel.trim();
        let mime = mime_of(rel).ok_or_else(|| {
            let ext = Path::new(rel)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{e}"))
                .unwrap_or_else(|| "(无扩展名)".to_string());
            VisionError::UnsupportedExtension {
                ext,
                allowed: VISION_EXTENSIONS,
            }
        })?;
        let (canon, len) = resolve_image(root, rel)?;
        if len > MAX_IMAGE_BYTES {
            return Err(VisionError::TooLarge {
                rel: rel.to_string(),
                bytes: len,
                limit: MAX_IMAGE_BYTES,
            });
        }
        let bytes = fs::read(&canon).map_err(|e| VisionError::IoError {
            rel: rel.to_string(),
            os: e.to_string(),
        })?;
        if bytes.is_empty() {
            return Err(VisionError::EmptyImage {
                rel: rel.to_string(),
            });
        }
        if (bytes.len() as u64) > MAX_IMAGE_BYTES {
            return Err(VisionError::TooLarge {
                rel: rel.to_string(),
                bytes: bytes.len() as u64,
                limit: MAX_IMAGE_BYTES,
            });
        }
        if !matches_signature(&bytes, mime) {
            return Err(VisionError::NotAnImage {
                rel: rel.to_string(),
                mime: mime.to_string(),
            });
        }
        // Build the data URI in one allocation: prefix + base64 written in place.
        // The old `format!(…, to_base64(&bytes))` held a full base64 copy plus
        // the formatted copy at the same time.
        let mut data_uri = String::with_capacity(
            "data:".len() + mime.len() + ";base64,".len() + base64_len(bytes.len()),
        );
        data_uri.push_str("data:");
        data_uri.push_str(mime);
        data_uri.push_str(";base64,");
        push_base64(&mut data_uri, &bytes);
        out.push(PreparedImage {
            rel: rel.to_string(),
            mime: mime.to_string(),
            bytes,
            data_uri,
        });
    }
    Ok(out)
}

/// 文本部分：`{ "type": "text", "text": text }`。
pub fn text_part(text: impl Into<String>) -> ContentPart {
    ContentPart::Text { text: text.into() }
}

/// 图片部分：`{ "type": "image_url", "image_url": { "url": data_uri } }`。
pub fn image_part(data_uri: &str) -> ContentPart {
    ContentPart::ImageUrl {
        image_url: ImageUrlPart {
            url: data_uri.to_string(),
            detail: None,
        },
    }
}

/// 把文本与图片合并成 chat content 数组：**文本在前，图片按 `images` 顺序附后**。
/// 空文本时不附 text part；`images` 为空且文本为空时返回空数组。
pub fn content_parts(text: &str, images: &[PreparedImage]) -> Vec<ContentPart> {
    let mut parts = Vec::with_capacity(images.len() + 1);
    let text = text.trim();
    if !text.is_empty() {
        parts.push(text_part(text));
    }
    for img in images {
        parts.push(image_part(&img.data_uri));
    }
    parts
}

/// 把一个已经拥有的 [`ContentPart`] 搬进 `Value`（字符串只移动，不重新序列化）。
fn part_into_value(part: ContentPart) -> Value {
    match part {
        ContentPart::Text { text } => {
            let mut obj = serde_json::Map::new();
            obj.insert("type".to_string(), Value::String("text".to_string()));
            obj.insert("text".to_string(), Value::String(text));
            Value::Object(obj)
        }
        ContentPart::ImageUrl { image_url } => {
            let mut inner = serde_json::Map::new();
            inner.insert("url".to_string(), Value::String(image_url.url));
            if let Some(detail) = image_url.detail {
                inner.insert("detail".to_string(), Value::String(detail));
            }
            let mut obj = serde_json::Map::new();
            obj.insert("type".to_string(), Value::String("image_url".to_string()));
            obj.insert("image_url".to_string(), Value::Object(inner));
            Value::Object(obj)
        }
    }
}

/// 把文本与图片合并成一个 user 消息：`{ "role": "user", "content": [...] }`。
/// 每个 data URI 只复制一次（`content_parts` 再 `to_value` 的路径会复制两次：
/// `json!` 对已是 `Value` 的表达式会重新序列化）。
pub fn user_message(text: &str, images: &[PreparedImage]) -> Value {
    let content: Vec<Value> = content_parts(text, images)
        .into_iter()
        .map(part_into_value)
        .collect();
    let mut msg = serde_json::Map::new();
    msg.insert("role".to_string(), Value::String("user".to_string()));
    msg.insert("content".to_string(), Value::Array(content));
    Value::Object(msg)
}

/// OpenAI 兼容 `POST /chat/completions` 请求体骨架（纯构造，不发送）：
/// `{ model, stream: true, max_tokens, temperature,
///   stream_options: { include_usage: true },
///   messages: [{ role: "user", content: parts }] }`。
/// system 提示与历史消息由整合层自行拼入 `messages`。
pub fn vision_request_body(
    model: &str,
    parts: &[ContentPart],
    max_tokens: u32,
    temperature: f32,
) -> Value {
    serde_json::json!({
        "model": model,
        "stream": true,
        "max_tokens": max_tokens,
        "temperature": temperature,
        "stream_options": { "include_usage": true },
        "messages": [
            { "role": "user", "content": parts }
        ]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    /// 临时测试目录（并行测试不冲突），测试结束会清理。
    fn tmp_dir(tag: &str) -> PathBuf {
        let id = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "runenote-ai-vision-{tag}-{id}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 在 root 下写入 rel（自动建父目录），返回完整路径。
    fn put(root: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
        let path = root.join(rel);
        if let Some(p) = path.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(&path, bytes).unwrap();
        path
    }

    fn cleanup(dir: &Path) {
        let _ = fs::remove_dir_all(dir);
    }

    const PNG_SIG: &[u8] = b"\x89PNG\r\n\x1a\n";
    const JPEG_SIG: &[u8] = b"\xFF\xD8\xFF";
    const GIF_SIG: &[u8] = b"GIF87a";
    const WEBP_SIG: &[u8] = b"RIFF----WEBP"; // RIFF + 占位大小 + WEBP，满足 magic bytes

    fn png(payload: &[u8]) -> Vec<u8> {
        let mut b = PNG_SIG.to_vec();
        b.extend_from_slice(payload);
        b
    }
    fn jpeg(payload: &[u8]) -> Vec<u8> {
        let mut b = JPEG_SIG.to_vec();
        b.extend_from_slice(payload);
        b
    }
    fn gif(payload: &[u8]) -> Vec<u8> {
        let mut b = GIF_SIG.to_vec();
        b.extend_from_slice(payload);
        b
    }
    fn webp(payload: &[u8]) -> Vec<u8> {
        let mut b = WEBP_SIG.to_vec();
        b.extend_from_slice(payload);
        b
    }

    // ──────── MIME / 扩展名 ────────

    #[test]
    fn mime_of_recognizes_allowed_extensions_case_insensitive() {
        assert_eq!(mime_of("a.png"), Some("image/png"));
        assert_eq!(mime_of("a.PNG"), Some("image/png"));
        assert_eq!(mime_of("a.jpg"), Some("image/jpeg"));
        assert_eq!(mime_of("a.JPEG"), Some("image/jpeg"));
        assert_eq!(mime_of("a.gif"), Some("image/gif"));
        assert_eq!(mime_of("a.webp"), Some("image/webp"));
        assert_eq!(mime_of("a.md"), None);
        assert_eq!(mime_of("a"), None);
        assert_eq!(mime_of("a."), None);
        assert_eq!(mime_of("dir/a.txt"), None);
    }

    #[test]
    fn load_images_accepts_png_jpeg_gif_webp() {
        let root = tmp_dir("accept-exts");
        put(&root, "a.png", &png(b"payload-png"));
        put(&root, "b.JPEG", &jpeg(b"payload-jpeg"));
        let imgs = load_images(&root, &["a.png", "b.JPEG"]).unwrap();
        assert_eq!(imgs.len(), 2);
        assert_eq!(imgs[0].rel, "a.png");
        assert_eq!(imgs[0].mime, "image/png");
        assert_eq!(imgs[1].rel, "b.JPEG");
        assert_eq!(imgs[1].mime, "image/jpeg");
        cleanup(&root);
    }

    // ──────── 大小边界：4 MiB ────────

    #[test]
    fn size_boundary_4mib_inclusive() {
        let root = tmp_dir("size-4mib");
        // 恰好 4 MiB：可接受。
        let mut exactly = png(b"sig");
        exactly.resize(MAX_IMAGE_BYTES as usize, 0);
        put(&root, "exact.png", &exactly);
        assert!(load_images(&root, &["exact.png"]).is_ok());
        // 4 MiB + 1：超限。
        let mut over = png(b"sig");
        over.resize((MAX_IMAGE_BYTES + 1) as usize, 0);
        put(&root, "over.png", &over);
        let err = load_images(&root, &["over.png"]).unwrap_err();
        assert!(matches!(err, VisionError::TooLarge { .. }), "{err:?}");
        let s = err.to_string();
        assert!(s.contains("4 MiB"), "{s}");
        assert!(s.contains(&(MAX_IMAGE_BYTES + 1).to_string()), "{s}");
        cleanup(&root);
    }

    // ──────── 最多 2 张 ────────

    #[test]
    fn max_two_images() {
        let root = tmp_dir("max-two");
        put(&root, "a.png", &png(b"a"));
        put(&root, "b.jpg", &jpeg(b"b"));
        put(&root, "c.gif", &gif(b"c"));
        // 数量先于内容校验：哪怕第 3 张在前不存在，也先报 TooManyImages。
        let err = load_images(&root, &["missing.png", "a.png", "b.jpg"]).unwrap_err();
        assert_eq!(
            err,
            VisionError::TooManyImages {
                given: 3,
                limit: MAX_IMAGE_COUNT
            },
            "{err:?}"
        );
        let imgs = load_images(&root, &["a.png", "b.jpg"]).unwrap();
        assert_eq!(imgs.len(), 2);
        cleanup(&root);
    }

    // ──────── 路径穿越 / 非法来源 ────────

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        let root = tmp_dir("traversal");
        put(&root, "inside.png", &png(b"ok"));

        let cases: Vec<(&str, bool)> = vec![
            ("../secret.png", false),       // 穿越出根（语法层）
            ("sub/../../inside.png", false), // 穿越出根
            ("inside.png", true),            // 正常相对路径
            ("./inside.png", true),          // 当前目录分段被忽略，仍在内
            ("a/../b/../inside.png", true),  // 抵消后仍在内
            ("/etc/passwd.png", false),      // 绝对路径
            ("C:/Windows/a.png", false),     // Windows 绝对路径（也被当作 URL scheme）
            ("http://example.com/a.png", false), // URL
            ("https://example.com/a.png", false), // URL
            ("file:///etc/passwd.png", false), // file scheme
            ("data:image/png;base64,AAAA", false), // data URI 不做为来源读取
            ("\\\\share\\pic.png", false),   // 反斜杠
            (".hidden/pic.png", false),      // 隐藏目录
            ("assets/.hidden/pic.png", false), // 隐藏子目录
        ];
        for (rel, ok) in cases {
            let res = load_images(&root, &[rel]);
            if ok {
                assert!(
                    res.is_ok(),
                    "{rel} 应该被接受，但得了：{res:?}"
                );
            } else {
                assert!(
                    res.is_err(),
                    "{rel} 应该被拒绝，但得了：{res:?}"
                );
                let err = res.unwrap_err();
                assert!(
                    !err.to_string().is_empty(),
                    "{rel} 的错误文案不应为空"
                );
            }
        }
        cleanup(&root);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escaping_vault_is_rejected() {
        let root = tmp_dir("symlink-root");
        let outside = tmp_dir("symlink-outside");
        put(&outside, "evil.png", &png(b"evil"));
        std::os::unix::fs::symlink(outside.join("evil.png"), root.join("link.png")).unwrap();
        let err = load_images(&root, &["link.png"]).unwrap_err();
        assert_eq!(
            err,
            VisionError::PathEscape {
                rel: "link.png".to_string()
            },
            "{err:?}"
        );
        cleanup(&root);
        cleanup(&outside);
    }

    // ──────── 空图 / 不支持类型 / 坏图 / 找不到 ────────

    #[test]
    fn empty_image_error() {
        let root = tmp_dir("empty");
        put(&root, "empty.png", &[]);
        let err = load_images(&root, &["empty.png"]).unwrap_err();
        assert_eq!(err, VisionError::EmptyImage { rel: "empty.png".to_string() });
        assert!(err.to_string().contains("空的"), "{err}");
        cleanup(&root);
    }

    #[test]
    fn unsupported_extension_error() {
        let root = tmp_dir("unsupported");
        put(&root, "note.md", &png(b"sig"));
        let err = load_images(&root, &["note.md"]).unwrap_err();
        assert!(matches!(err, VisionError::UnsupportedExtension { .. }), "{err:?}");
        let s = err.to_string();
        assert!(s.contains("不支持的图片类型"), "{s}");
        assert!(s.contains("png/jpg/jpeg/gif/webp"), "{s}");
        cleanup(&root);
    }

    #[test]
    fn no_extension_error() {
        let root = tmp_dir("noext");
        put(&root, "noext", &png(b"sig"));
        let err = load_images(&root, &["noext"]).unwrap_err();
        assert!(matches!(err, VisionError::UnsupportedExtension { .. }), "{err:?}");
        assert!(err.to_string().contains("(无扩展名)"), "{err}");
        cleanup(&root);
    }

    #[test]
    fn bad_image_rejected_by_magic_bytes() {
        let root = tmp_dir("bad-image");
        // 后缀是 .png，内容不是 PNG。
        put(&root, "fake.png", b"this is definitely not a png image");
        let err = load_images(&root, &["fake.png"]).unwrap_err();
        assert_eq!(
            err,
            VisionError::NotAnImage {
                rel: "fake.png".to_string(),
                mime: "image/png".to_string()
            },
            "{err:?}"
        );
        assert!(err.to_string().contains("image/png"), "{err}");
        // 内容与后缀不符也算坏图。
        put(&root, "wrong.png", &jpeg(b"jpeg-bytes"));
        let err = load_images(&root, &["wrong.png"]).unwrap_err();
        assert!(matches!(err, VisionError::NotAnImage { .. }), "{err:?}");
        cleanup(&root);
    }

    #[test]
    fn not_found_and_not_a_file() {
        let root = tmp_dir("missing");
        let err = load_images(&root, &["missing.png"]).unwrap_err();
        assert_eq!(
            err,
            VisionError::NotFound {
                rel: "missing.png".to_string()
            },
            "{err:?}"
        );
        assert!(err.to_string().contains("找不到图片"), "{err}");

        fs::create_dir_all(root.join("dir.png")).unwrap();
        let err = load_images(&root, &["dir.png"]).unwrap_err();
        assert_eq!(
            err,
            VisionError::NotAFile {
                rel: "dir.png".to_string()
            },
            "{err:?}"
        );
        cleanup(&root);
    }

    // ──────── data URI 前缀 + base64 可解码 ────────

    #[test]
    fn data_uri_prefix_and_base64_round_trip() {
        let root = tmp_dir("data-uri");
        put(&root, "photo.png", &png(b"photo-payload"));
        let imgs = load_images(&root, &["photo.png"]).unwrap();
        assert_eq!(imgs.len(), 1);
        let uri = &imgs[0].data_uri;
        assert!(
            uri.starts_with("data:image/png;base64,"),
            "data URI 前缀应为 data:image/png;base64,，实际：{uri}"
        );
        let (mime, bytes) = parse_data_uri(uri).expect("data URI 应该可解析");
        assert_eq!(mime, "image/png");
        assert_eq!(bytes, png(b"photo-payload"), "base64 往返应还原原始字节");
        cleanup(&root);
    }

    #[test]
    fn large_image_data_uri_round_trips() {
        let root = tmp_dir("data-uri-large");
        let mut payload = png(b"large");
        payload.resize(256 * 1024, 0xAB);
        put(&root, "large.png", &payload);
        let imgs = load_images(&root, &["large.png"]).unwrap();
        // 原始字节仍完整保留（bytes 字段语义不变）。
        assert_eq!(imgs[0].bytes, payload);
        let (mime, decoded) = parse_data_uri(&imgs[0].data_uri).unwrap();
        assert_eq!(mime, "image/png");
        assert_eq!(decoded, payload, "data URI 必须无损还原原始字节");
        cleanup(&root);
    }

    #[test]
    fn base64_codec_vectors() {
        assert_eq!(to_base64(b""), "");
        assert_eq!(to_base64(b"f"), "Zg==");
        assert_eq!(to_base64(b"fo"), "Zm8=");
        assert_eq!(to_base64(b"foo"), "Zm9v");
        assert_eq!(to_base64(b"foob"), "Zm9vYg==");
        assert_eq!(to_base64(b"fooba"), "Zm9vYmE=");
        assert_eq!(to_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(from_base64("Zm9vYmFy"), Some(b"foobar".to_vec()));
        assert_eq!(from_base64("Zg=="), Some(b"f".to_vec()));
        assert_eq!(from_base64("not-base64!!"), None);
        assert_eq!(from_base64("Zm9v"), Some(b"foo".to_vec())); // 长度是 4 的倍数，可完整解码
        assert_eq!(from_base64("Zm9v!!"), None); // 非法字符
        let (mime, bytes) = parse_data_uri("data:image/webp;base64,Zm9v").unwrap();
        assert_eq!(mime, "image/webp");
        assert_eq!(bytes, b"foo");
        assert_eq!(parse_data_uri("http://example.com"), None);
        assert_eq!(parse_data_uri("image/png;base64,Zm9v"), None); // 缺 data: 前缀
    }

    // ──────── content parts 结构 ────────

    #[test]
    fn content_parts_text_first_then_images() {
        let root = tmp_dir("parts");
        put(&root, "a.png", &png(b"a"));
        put(&root, "b.gif", &gif(b"b"));
        let imgs = load_images(&root, &["a.png", "b.gif"]).unwrap();

        let parts = content_parts("看这两张", &imgs);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], text_part("看这两张"));
        assert_eq!(
            parts[1],
            image_part(&imgs[0].data_uri)
        );
        assert_eq!(
            parts[2],
            image_part(&imgs[1].data_uri)
        );

        // 序列化后应是 OpenAI 兼容的 content 数组。
        let v = serde_json::to_value(&parts).unwrap();
        assert_eq!(
            v,
            serde_json::json!([
                { "type": "text", "text": "看这两张" },
                { "type": "image_url", "image_url": { "url": imgs[0].data_uri } },
                { "type": "image_url", "image_url": { "url": imgs[1].data_uri } }
            ])
        );

        // 空文本时不附 text part。
        let textless = content_parts("", &[imgs[0].clone()]);
        assert_eq!(textless.len(), 1);
        assert_eq!(textless[0], image_part(&imgs[0].data_uri));

        // 全空时返回空数组。
        let empty = content_parts("", &[]);
        assert!(empty.is_empty());

        cleanup(&root);
    }

    #[test]
    fn user_message_structure() {
        let root = tmp_dir("user-msg");
        put(&root, "x.png", &png(b"x"));
        let imgs = load_images(&root, &["x.png"]).unwrap();
        let msg = user_message("问题", &imgs);
        assert_eq!(msg["role"], "user");
        let content = &msg["content"];
        assert_eq!(content[0]["type"], "text");
        assert_eq!(content[0]["text"], "问题");
        assert_eq!(content[1]["type"], "image_url");
        assert!(
            content[1]["image_url"]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,"),
            "{:?}",
            content[1]
        );
        cleanup(&root);
    }

    #[test]
    fn user_message_matches_serialized_content_parts() {
        let images = vec![
            PreparedImage {
                rel: "a.png".into(),
                mime: "image/png".into(),
                bytes: vec![1],
                data_uri: "data:image/png;base64,AQ==".into(),
            },
            PreparedImage {
                rel: "b.jpg".into(),
                mime: "image/jpeg".into(),
                bytes: vec![2],
                data_uri: "data:image/jpeg;base64,Ag==".into(),
            },
        ];
        for text in ["hi", "  ", ""] {
            let expected = serde_json::json!({
                "role": "user",
                "content": serde_json::to_value(content_parts(text, &images)).unwrap(),
            });
            assert_eq!(user_message(text, &images), expected, "{text:?}");
        }

        // The `detail` hint survives the move-based conversion when present.
        let part = ContentPart::ImageUrl {
            image_url: ImageUrlPart {
                url: "data:image/png;base64,AQ==".into(),
                detail: Some("high".into()),
            },
        };
        assert_eq!(
            part_into_value(part),
            serde_json::json!({
                "type": "image_url",
                "image_url": { "url": "data:image/png;base64,AQ==", "detail": "high" }
            })
        );
    }

    #[test]
    fn vision_request_body_structure() {
        let parts = vec![
            text_part("总结这张图"),
            image_part("data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD"),
        ];
        let body = vision_request_body("mock-vision-model", &parts, 2048, 0.5);
        assert_eq!(body["model"], "mock-vision-model");
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_tokens"], 2048);
        assert_eq!(body["temperature"], 0.5);
        assert_eq!(body["stream_options"]["include_usage"], true);
        assert_eq!(body["messages"][0]["role"], "user");
        let content = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2);
        assert_eq!(content[0]["type"], "text");
        assert_eq!(content[0]["text"], "总结这张图");
        assert_eq!(content[1]["type"], "image_url");
        assert_eq!(
            content[1]["image_url"]["url"],
            "data:image/jpeg;base64,/9j/4AAQSkZJRgABAQAAAQABAAD"
        );
        // 不应把 key 或 secrets 带入请求体。
        let body_str = serde_json::to_string(&body).unwrap();
        assert!(!body_str.contains("key"));
        assert!(!body_str.contains("secret"));
    }

    // ──────── 错误文案（中文可操作） ────────

    #[test]
    fn error_messages_are_chinese_and_actionable() {
        let cases: Vec<VisionError> = vec![
            VisionError::TooManyImages { given: 3, limit: 2 },
            VisionError::UnsupportedExtension { ext: ".md".to_string(), allowed: VISION_EXTENSIONS },
            VisionError::PathNotRelative { rel: "/etc/passwd.png".to_string() },
            VisionError::PathEscape { rel: "../x.png".to_string() },
            VisionError::HiddenSegment { rel: ".hidden/x.png".to_string() },
            VisionError::NotFound { rel: "no.png".to_string() },
            VisionError::NotAFile { rel: "dir.png".to_string() },
            VisionError::EmptyImage { rel: "empty.png".to_string() },
            VisionError::TooLarge { rel: "big.png".to_string(), bytes: 5_000_000, limit: MAX_IMAGE_BYTES },
            VisionError::NotAnImage { rel: "fake.png".to_string(), mime: "image/png".to_string() },
            VisionError::IoError { rel: "x.png".to_string(), os: "Permission denied".to_string() },
        ];
        for e in cases {
            let s = e.to_string();
            assert!(!s.is_empty(), "{e:?}");
            // 断言文案里至少含一段中文，且不泄露路径穿越细节之外的提示。
            assert!(
                s.chars().any(|c| c.is_ascii_punctuation() == false && !c.is_ascii()),
                "错误文案应包含中文：{s}"
            );
        }
        let s = VisionError::TooManyImages { given: 5, limit: 2 }.to_string();
        assert!(s.contains("最多") && s.contains("2 张"), "{s}");
        let s = VisionError::TooLarge { rel: "r.png".to_string(), bytes: 5_000_000, limit: MAX_IMAGE_BYTES }.to_string();
        assert!(s.contains("4 MiB"), "{s}");
        let s = VisionError::PathEscape { rel: "../x.png".to_string() }.to_string();
        assert!(s.contains("越出 vault"), "{s}");
        let s = VisionError::UnsupportedExtension { ext: ".exe".to_string(), allowed: VISION_EXTENSIONS }.to_string();
        assert!(s.contains("png/jpg/jpeg/gif/webp"), "{s}");
    }

    #[test]
    fn error_display_impls_error_trait() {
        let e: &dyn std::error::Error = &VisionError::NotFound { rel: "a.png".to_string() };
        let _ = e.to_string();
    }
}
