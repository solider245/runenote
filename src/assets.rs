//! Image assets: pasted clipboard screenshots and Markdown preview resolution.
//!
//! Pasted images are plain files under `<vault>/assets/` referenced with standard
//! relative Markdown, so a vault stays portable (no base64, `file://` or private
//! schemes). The preview only ever reads local relative raster images inside the
//! vault: no network, no absolute paths, no `..` escape, no hidden directories.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Largest pasted image accepted (8 MiB), matching the attachment-sync contract.
pub const MAX_PASTED_IMAGE_BYTES: usize = 8 * 1024 * 1024;

/// Vault-relative directory holding pasted images.
pub const ASSETS_DIR: &str = "assets";

/// Image extensions the Markdown preview may load.
pub const PREVIEW_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp"];

/// The 8-byte PNG file signature.
pub const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// How many `-2`, `-3`, … names a single paste may try before giving up.
const MAX_NAME_ATTEMPTS: u32 = 10_000;

/// True when `bytes` starts with the PNG signature (the only container we accept).
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_SIGNATURE.len() && &bytes[..PNG_SIGNATURE.len()] == PNG_SIGNATURE
}

/// File name for `attempt`: `pasted-<stamp>.png`, then `-2`, `-3`, …
pub fn pasted_file_name(stamp: &str, attempt: u32) -> String {
    if attempt == 0 {
        format!("pasted-{stamp}.png")
    } else {
        format!("pasted-{stamp}-{}.png", attempt + 1)
    }
}

/// Save a pasted PNG as `<root>/assets/pasted-YYYYMMDD-HHMMSS.png`, appending `-2`,
/// `-3`, … on name conflicts. `now` is injectable so tests are deterministic.
///
/// Validates the PNG signature and the 8 MiB limit, refuses to write outside the
/// vault (an `assets` symlink pointing elsewhere is an error), reserves the target
/// name with `create_new` and writes it atomically through [`crate::vault::write_file_atomic`].
/// Returns the vault-relative path (`assets/pasted-….png`).
pub fn save_pasted_png(
    root: &Path,
    png: &[u8],
    now: chrono::DateTime<chrono::Local>,
) -> io::Result<String> {
    if png.len() > MAX_PASTED_IMAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("图片超过 {} MiB", MAX_PASTED_IMAGE_BYTES / (1024 * 1024)),
        ));
    }
    if !is_png(png) {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "不是 PNG 图片"));
    }
    let assets = root.join(ASSETS_DIR);
    fs::create_dir_all(&assets)?;
    ensure_dir_inside(root, &assets)?;
    let stamp = now.format("%Y%m%d-%H%M%S").to_string();
    for attempt in 0..MAX_NAME_ATTEMPTS {
        let name = pasted_file_name(&stamp, attempt);
        let rel = format!("{ASSETS_DIR}/{name}");
        let path = root.join(&rel);
        // Reserve the name: two pastes in the same second must never overwrite each other.
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(reserved) => {
                drop(reserved);
                if let Err(e) = crate::vault::write_file_atomic(&path, png) {
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(rel);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "无法为粘贴图片找到空闲文件名",
    ))
}

/// Reject a directory that resolves outside `root` (e.g. `assets -> /tmp/elsewhere`).
fn ensure_dir_inside(root: &Path, dir: &Path) -> io::Result<()> {
    let root = fs::canonicalize(root)?;
    let dir = fs::canonicalize(dir)?;
    if !dir.starts_with(&root) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "assets 目录越出 vault",
        ));
    }
    Ok(())
}

/// Path written into the note: `asset_rel` relative to the directory of `note_rel`.
///
/// Root note + `assets/x.png` → `assets/x.png`; `sub/note.md` → `../assets/x.png`;
/// `a/b/note.md` → `../../assets/x.png`. Always forward slashes.
pub fn note_relative_path(note_rel: &str, asset_rel: &str) -> String {
    let note_dir: Vec<&str> = Path::new(note_rel)
        .parent()
        .map(|p| {
            p.components()
                .filter_map(|c| match c {
                    Component::Normal(s) => s.to_str(),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let asset: Vec<&str> = Path::new(asset_rel)
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    let common = note_dir
        .iter()
        .zip(asset.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts: Vec<&str> = Vec::new();
    parts.extend(std::iter::repeat_n("..", note_dir.len() - common));
    parts.extend(asset[common..].iter().copied());
    parts.join("/")
}

/// Standard Markdown reference inserted for a pasted image.
pub fn image_markdown(note_rel: &str, asset_rel: &str) -> String {
    format!("![pasted image]({})", note_relative_path(note_rel, asset_rel))
}

/// True for an allowed preview extension (case-insensitive).
pub fn is_preview_extension(ext: &str) -> bool {
    PREVIEW_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e))
}

fn has_preview_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(is_preview_extension)
}

/// True when `src` starts with a URL scheme (`http:`, `https:`, `file:`, `data:`,
/// `C:` …): such sources are never read from disk.
fn looks_like_url(src: &str) -> bool {
    let Some((scheme, _)) = src.split_once(':') else { return false };
    !scheme.is_empty()
        && scheme.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Normalize a note-relative path: `.` is dropped, `..` pops one segment (and fails at
/// the vault root), absolute/prefix components and hidden segments are rejected.
fn normalize_rel(joined: &Path) -> Option<PathBuf> {
    let mut parts: Vec<&str> = Vec::new();
    for comp in joined.components() {
        match comp {
            Component::Normal(part) => {
                let part = part.to_str()?;
                if part.starts_with('.') {
                    return None;
                }
                parts.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if parts.is_empty() { None } else { Some(parts.iter().collect()) }
}

/// Resolve an image source written in note `note_rel` to an existing, readable local
/// file inside `root`.
///
/// Only relative `png/jpg/jpeg/gif/webp` paths are accepted. Absolute paths, URLs
/// (`http`, `https`, `file`, `data`, …), backslashes, hidden directories, `..` that
/// escapes the vault, missing files, directories and symlinks that resolve outside
/// the vault all return `None` (the preview then draws its missing-image glyph).
pub fn resolve_preview_image(root: &Path, note_rel: &str, src: &str) -> Option<PathBuf> {
    let src = src.trim();
    if src.is_empty() || src.len() > 4096 || src.contains('\\') || looks_like_url(src) {
        return None;
    }
    let note_dir = Path::new(note_rel).parent().unwrap_or_else(|| Path::new(""));
    let rel = normalize_rel(&note_dir.join(src))?;
    if !has_preview_extension(&rel) {
        return None;
    }
    let path = root.join(&rel);
    let root_canon = fs::canonicalize(root).ok()?;
    let file_canon = fs::canonicalize(&path).ok()?;
    if !file_canon.starts_with(&root_canon) {
        return None;
    }
    let meta = fs::metadata(&file_canon).ok()?;
    if !meta.is_file() {
        return None;
    }
    // Must be readable, not merely present.
    fs::File::open(&file_canon).ok()?;
    Some(file_canon)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn tmp(name: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "runenote-assets-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> chrono::DateTime<chrono::Local> {
        chrono::Local.with_ymd_and_hms(y, mo, d, h, mi, s).unwrap()
    }

    fn png(tail: &[u8]) -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(tail);
        bytes
    }

    #[test]
    fn png_signature_is_required_and_exact() {
        assert!(is_png(&png(b"body")));
        assert!(is_png(PNG_SIGNATURE));
        assert!(!is_png(b""));
        assert!(!is_png(b"\x89PN"));
        assert!(!is_png(b"GIF89a.."));
        assert!(!is_png(b"\x89PNG\r\n\x1a\x0b"));
    }

    #[test]
    fn pasted_names_use_the_stamp_then_numeric_suffixes() {
        assert_eq!(pasted_file_name("20261220-101112", 0), "pasted-20261220-101112.png");
        assert_eq!(pasted_file_name("20261220-101112", 1), "pasted-20261220-101112-2.png");
        assert_eq!(pasted_file_name("20261220-101112", 2), "pasted-20261220-101112-3.png");
    }

    #[test]
    fn save_writes_the_expected_name_and_bytes() {
        let root = tmp("save");
        let data = png(b"hello");
        let rel = save_pasted_png(&root, &data, at(2026, 12, 20, 10, 11, 12)).unwrap();
        assert_eq!(rel, "assets/pasted-20261220-101112.png");
        assert_eq!(fs::read(root.join(&rel)).unwrap(), data);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_conflicts_append_2_then_3_without_overwriting() {
        let root = tmp("conflict");
        let now = at(2026, 12, 20, 10, 11, 12);
        let first = save_pasted_png(&root, &png(b"one"), now).unwrap();
        let second = save_pasted_png(&root, &png(b"two"), now).unwrap();
        let third = save_pasted_png(&root, &png(b"three"), now).unwrap();
        assert_eq!(first, "assets/pasted-20261220-101112.png");
        assert_eq!(second, "assets/pasted-20261220-101112-2.png");
        assert_eq!(third, "assets/pasted-20261220-101112-3.png");
        assert_eq!(fs::read(root.join(&first)).unwrap(), png(b"one"));
        assert_eq!(fs::read(root.join(&second)).unwrap(), png(b"two"));
        assert_eq!(fs::read(root.join(&third)).unwrap(), png(b"three"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_rejects_non_png_and_empty_input() {
        let root = tmp("not-png");
        for bad in [&b""[..], b"GIF89a....", b"\x89PNG"] {
            let err = save_pasted_png(&root, bad, at(2026, 1, 1, 0, 0, 0)).unwrap_err();
            assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{bad:?}");
            assert!(err.to_string().contains("PNG"), "{err}");
        }
        assert!(!root.join(ASSETS_DIR).exists(), "rejected input writes nothing");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_enforces_the_8mib_limit_exactly() {
        let root = tmp("limit");
        let now = at(2026, 1, 1, 0, 0, 0);
        let mut over = vec![0u8; MAX_PASTED_IMAGE_BYTES + 1];
        over[..8].copy_from_slice(PNG_SIGNATURE);
        let err = save_pasted_png(&root, &over, now).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(err.to_string().contains("8 MiB"), "{err}");

        let mut exact = vec![0u8; MAX_PASTED_IMAGE_BYTES];
        exact[..8].copy_from_slice(PNG_SIGNATURE);
        let rel = save_pasted_png(&root, &exact, now).unwrap();
        assert_eq!(fs::metadata(root.join(rel)).unwrap().len(), MAX_PASTED_IMAGE_BYTES as u64);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_fails_cleanly_when_assets_is_not_a_directory() {
        let root = tmp("assets-file");
        fs::write(root.join(ASSETS_DIR), b"not a dir").unwrap();
        let err = save_pasted_png(&root, &png(b"x"), at(2026, 1, 1, 0, 0, 0)).unwrap_err();
        assert!(err.kind() != io::ErrorKind::InvalidData, "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn save_refuses_an_assets_symlink_outside_the_vault() {
        let root = tmp("save-escape");
        let outside = tmp("save-outside");
        std::os::unix::fs::symlink(&outside, root.join(ASSETS_DIR)).unwrap();
        let err = save_pasted_png(&root, &png(b"x"), at(2026, 1, 1, 0, 0, 0)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied, "{err}");
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn note_relative_paths_walk_up_from_the_note_directory() {
        assert_eq!(note_relative_path("note.md", "assets/x.png"), "assets/x.png");
        assert_eq!(note_relative_path("sub/note.md", "assets/x.png"), "../assets/x.png");
        assert_eq!(note_relative_path("a/b/note.md", "assets/x.png"), "../../assets/x.png");
        assert_eq!(note_relative_path("assets/note.md", "assets/x.png"), "x.png");
        assert_eq!(note_relative_path("a/note.md", "a/x.png"), "x.png");
    }

    #[test]
    fn image_markdown_is_standard_relative_markdown() {
        assert_eq!(image_markdown("note.md", "assets/x.png"), "![pasted image](assets/x.png)");
        assert_eq!(image_markdown("sub/note.md", "assets/x.png"), "![pasted image](../assets/x.png)");
        assert!(!image_markdown("note.md", "assets/x.png").contains("file://"));
    }

    #[test]
    fn preview_extensions_are_case_insensitive_and_raster_only() {
        for ok in ["png", "PNG", "jpg", "Jpeg", "gif", "webp"] {
            assert!(is_preview_extension(ok), "{ok}");
        }
        for bad in ["md", "svg", "pdf", "bmp", ""] {
            assert!(!is_preview_extension(bad), "{bad}");
        }
    }

    #[test]
    fn resolve_reads_local_relative_images_from_any_note_depth() {
        let root = tmp("resolve");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::create_dir_all(root.join("sub/deep")).unwrap();
        fs::write(root.join("assets/pic.png"), b"x").unwrap();
        fs::write(root.join("assets/upper.PNG"), b"x").unwrap();
        let canon = fs::canonicalize(&root).unwrap();

        let got = resolve_preview_image(&root, "note.md", "assets/pic.png").unwrap();
        assert_eq!(got, canon.join("assets/pic.png"));
        assert_eq!(
            resolve_preview_image(&root, "sub/note.md", "../assets/pic.png").unwrap(),
            canon.join("assets/pic.png")
        );
        assert_eq!(
            resolve_preview_image(&root, "sub/deep/note.md", "../../assets/pic.png").unwrap(),
            canon.join("assets/pic.png")
        );
        // `.` and redundant `..` inside the vault normalize fine; extensions are case-insensitive.
        assert!(resolve_preview_image(&root, "note.md", "./assets/../assets/pic.png").is_some());
        assert!(resolve_preview_image(&root, "note.md", "assets/upper.PNG").is_some());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_rejects_urls_absolute_paths_and_escapes() {
        let root = tmp("resolve-bad");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(root.join("assets/pic.png"), b"x").unwrap();
        fs::write(root.join("note.md"), b"x").unwrap();
        let outside = tmp("resolve-outside");
        fs::write(outside.join("evil.png"), b"x").unwrap();

        for bad in [
            "http://example.com/a.png",
            "https://example.com/a.png",
            "file:///etc/passwd.png",
            "data:image/png;base64,AAAA",
            "/etc/passwd.png",
            "C:/Windows/a.png",
            "assets\\pic.png",
            "../assets/pic.png",          // escapes from the vault root
            "sub/../../assets/pic.png",   // pops past the root
            ".hidden/pic.png",
            "assets/.hidden/pic.png",
            "assets/missing.png",
            "assets/pic.md",
            "assets",
            "",
            "https://example.com/a.PNG",
        ] {
            assert_eq!(resolve_preview_image(&root, "note.md", bad), None, "{bad}");
        }
        // A sibling outside the vault is not reachable even by a plausible name.
        assert_eq!(
            resolve_preview_image(&root, "note.md", &format!("../{}/evil.png", outside.file_name().unwrap().to_string_lossy())),
            None
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_refuses_symlinks_that_leave_the_vault() {
        let root = tmp("resolve-link");
        let outside = tmp("resolve-link-outside");
        fs::create_dir_all(root.join("assets")).unwrap();
        fs::write(outside.join("evil.png"), b"x").unwrap();
        std::os::unix::fs::symlink(outside.join("evil.png"), root.join("assets/evil.png")).unwrap();
        assert_eq!(resolve_preview_image(&root, "note.md", "assets/evil.png"), None);
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }
}
