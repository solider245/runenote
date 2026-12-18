//! Vault scanning, note IO, frontmatter preservation, wikilinks, outline and backlinks.
//! Pure helpers live here so they are easy to unit test.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteMeta {
    pub rel: String,
    pub title: String,
}

impl NoteMeta {
    pub fn from_rel(rel: &str) -> Self {
        let title = Path::new(rel)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(rel)
            .to_string();
        Self { rel: rel.to_string(), title }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Vault {
    pub root: PathBuf,
    pub notes: Vec<NoteMeta>,
    pub dirs: Vec<String>,
    pub expanded_dirs: BTreeSet<String>,
}

pub fn is_ignored_component(comp: &str) -> bool {
    comp.starts_with('.') || comp == "node_modules"
}

/// Walk `root` collecting `.md` notes and directories (skipping `.obsidian`, `.trash`,
/// `.runenote`, `.git` and other dotted entries). Deterministic sorted order.
pub fn scan(root: &Path) -> (Vec<NoteMeta>, Vec<String>) {
    let mut notes = Vec::new();
    let mut dirs = Vec::new();
    walk(root, root, &mut notes, &mut dirs);
    notes.sort_by(|a, b| a.rel.cmp(&b.rel));
    dirs.sort();
    dirs.dedup();
    (notes, dirs)
}

fn walk(root: &Path, dir: &Path, notes: &mut Vec<NoteMeta>, dirs: &mut Vec<String>) {
    let Ok(read) = fs::read_dir(dir) else { return };
    for entry in read.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
        if is_ignored_component(name) {
            continue;
        }
        if path.is_dir() {
            if let Ok(rel) = path.strip_prefix(root) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if !rel.is_empty() {
                    dirs.push(rel);
                }
            }
            walk(root, &path, notes, dirs);
        } else if path.extension().and_then(|s| s.to_str()) == Some("md") {
            if let Ok(rel) = path.strip_prefix(root) {
                notes.push(NoteMeta::from_rel(&rel.to_string_lossy().replace('\\', "/")));
            }
        }
    }
}

pub fn safe_rel(rel: &str) -> Option<PathBuf> {
    let p = Path::new(rel);
    if p.is_absolute() {
        return None;
    }
    for c in p.components() {
        match c {
            Component::Normal(_) => {}
            _ => return None,
        }
    }
    Some(p.to_path_buf())
}

pub fn note_path(root: &Path, rel: &str) -> Option<PathBuf> {
    safe_rel(rel).map(|p| root.join(p))
}

pub fn read_note(root: &Path, rel: &str) -> std::io::Result<String> {
    let path = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    fs::read_to_string(path)
}

pub fn write_note(root: &Path, rel: &str, content: &str) -> std::io::Result<PathBuf> {
    let path = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, content)?;
    Ok(path)
}

/// Splits a note into its raw frontmatter prefix (including delimiters and trailing newline)
/// and body. Only recognizes a `---` block at the very beginning. Byte-exact prefix.
pub fn split_frontmatter(content: &str) -> (String, String) {
    let bytes = content.as_bytes();
    if !(bytes.starts_with(b"---\n") || bytes.starts_with(b"---\r\n")) {
        return (String::new(), content.to_string());
    }
    let first_nl = content.find('\n').unwrap();
    let mut pos = first_nl + 1;
    while pos <= bytes.len() {
        let line_end = content[pos..].find('\n').map(|i| pos + i).unwrap_or(bytes.len());
        let mut line = &content[pos..line_end];
        if line.ends_with('\r') {
            line = &line[..line.len() - 1];
        }
        if line == "---" {
            let end = if line_end < bytes.len() { line_end + 1 } else { line_end };
            return (content[..end].to_string(), content[end..].to_string());
        }
        if line_end >= bytes.len() {
            break;
        }
        pos = line_end + 1;
    }
    (String::new(), content.to_string())
}

/// Minimal frontmatter key/value extraction: top-level `key: value` pairs, with
/// YAML block scalars (`key: >` folded / `key: |` literal, optional `-`/`+` chomp)
/// collected into a single value. Plain multi-line continuations are folded with spaces.
pub fn parse_frontmatter_fields(content: &str) -> Vec<(String, String)> {
    let (fm, _) = split_frontmatter(content);
    if fm.is_empty() {
        return Vec::new();
    }
    let inner = fm
        .trim_start_matches("---")
        .trim_end_matches("---")
        .trim_matches(['\r', '\n']);
    let lines: Vec<&str> = inner.lines().map(|l| l.trim_end_matches('\r')).collect();
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let raw = lines[i];
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            i += 1;
            continue;
        }
        if raw.starts_with(' ') || raw.starts_with('\t') {
            // Continuation of a plain scalar: fold into the previous key.
            if let Some(last) = out.last_mut() {
                if !last.1.is_empty() {
                    last.1.push(' ');
                }
                last.1.push_str(trimmed);
            }
            i += 1;
            continue;
        }
        let Some((k, v)) = raw.split_once(':') else {
            i += 1;
            continue;
        };
        let key = k.trim().to_string();
        let val = v.trim();
        if matches!(val, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let folded = val.starts_with('>');
            let strip = val.ends_with('-');
            let mut block: Vec<&str> = Vec::new();
            i += 1;
            while i < lines.len() {
                let l = lines[i];
                if l.trim().is_empty() {
                    block.push("");
                    i += 1;
                } else if l.starts_with(' ') || l.starts_with('\t') {
                    block.push(l);
                    i += 1;
                } else {
                    break;
                }
            }
            let indent = block
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| l.len() - l.trim_start_matches([' ', '\t']).len())
                .min()
                .unwrap_or(0);
            let mut dedented: Vec<String> = block
                .iter()
                .map(|l| {
                    if l.len() >= indent {
                        l[indent..].trim_end().to_string()
                    } else {
                        String::new()
                    }
                })
                .collect();
            while dedented.last().is_some_and(|l| l.is_empty()) {
                dedented.pop();
            }
            let mut value = if folded {
                // Fold line breaks inside a paragraph to spaces; blank lines separate paragraphs.
                let mut parts: Vec<String> = Vec::new();
                let mut cur: Vec<&str> = Vec::new();
                for l in &dedented {
                    if l.is_empty() {
                        if !cur.is_empty() {
                            parts.push(cur.join(" "));
                            cur.clear();
                        }
                    } else {
                        cur.push(l.trim());
                    }
                }
                if !cur.is_empty() {
                    parts.push(cur.join(" "));
                }
                parts.join("\n")
            } else {
                dedented.join("\n")
            };
            if !strip && !value.is_empty() {
                value.push('\n');
            }
            out.push((key, value));
        } else {
            out.push((key, val.to_string()));
            i += 1;
        }
    }
    out
}

/// Extract wikilink targets from markdown body: text between `[[` and `]]`, taking the part
/// before `|` (alias) and before `#` (heading). Empty targets are skipped.
pub fn extract_wikilinks(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("]]") else { break };
        let raw = &after[..end];
        let target = raw.split('|').next().unwrap_or("").split('#').next().unwrap_or("").trim();
        if !target.is_empty() {
            out.push(target.to_string());
        }
        rest = &after[end + 2..];
    }
    out
}

/// Resolve a wikilink target against vault notes: exact relative path (with/without `.md`),
/// or basename/title, case-insensitive fallback.
pub fn resolve_wikilink(notes: &[NoteMeta], target: &str) -> Option<String> {
    let target = target.trim().trim_start_matches("./");
    let target_no_ext = target.strip_suffix(".md").unwrap_or(target);
    let lower = target_no_ext.to_lowercase();
    for n in notes {
        let rel_no_ext = n.rel.strip_suffix(".md").unwrap_or(&n.rel);
        if rel_no_ext == target_no_ext || n.title == target {
            return Some(n.rel.clone());
        }
    }
    for n in notes {
        let rel_no_ext = n.rel.strip_suffix(".md").unwrap_or(&n.rel);
        if rel_no_ext.to_lowercase() == lower || n.title.to_lowercase() == lower {
            return Some(n.rel.clone());
        }
    }
    None
}

/// Relative path for a newly created wikilink note. Rejects traversal.
pub fn wikilink_new_rel(target: &str) -> String {
    let target = target.trim().trim_start_matches("./");
    let base = target.strip_suffix(".md").unwrap_or(target);
    let mut clean: Vec<&str> = Vec::new();
    for part in base.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            continue;
        }
        clean.push(part);
    }
    let joined = if clean.is_empty() { "未命名".to_string() } else { clean.join("/") };
    if joined.ends_with(".md") { joined } else { format!("{joined}.md") }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    pub level: u8,
    pub text: String,
    pub line: usize,
}

/// Scan ATX headings (`#` to `######` followed by space).
pub fn outline(body: &str) -> Vec<OutlineItem> {
    let mut out = Vec::new();
    for (i, line) in body.lines().enumerate() {
        let hashes = line.chars().take_while(|c| *c == '#').count();
        if (1..=6).contains(&hashes) {
            let rest = &line[hashes..];
            if let Some(text) = rest.strip_prefix(' ') {
                let text = text.trim();
                if !text.is_empty() {
                    out.push(OutlineItem { level: hashes as u8, text: text.to_string(), line: i });
                }
            }
        }
    }
    out
}

/// Notes whose body contains a wikilink targeting `current_rel` (by title/basename or rel path).
pub fn backlinks(notes: &[NoteMeta], bodies: &[(String, String)], current_rel: &str) -> Vec<NoteMeta> {
    let current = Path::new(current_rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(current_rel)
        .to_lowercase();
    let current_no_ext = current_rel.strip_suffix(".md").unwrap_or(current_rel).to_lowercase();
    let mut out = Vec::new();
    for (rel, body) in bodies {
        if rel == current_rel {
            continue;
        }
        let hit = extract_wikilinks(body).into_iter().any(|t| {
            let tl = t.trim_start_matches("./").strip_suffix(".md").unwrap_or(t.trim_start_matches("./")).to_lowercase();
            tl == current
                || tl == current_no_ext
                || tl.rsplit('/').next().unwrap_or(&tl) == current
        });
        if hit {
            if let Some(meta) = notes.iter().find(|n| &n.rel == rel) {
                out.push(meta.clone());
            } else {
                out.push(NoteMeta::from_rel(rel));
            }
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    out
}

/// Move a note into `<root>/.trash/<rel>`. Returns the trash-relative path.
pub fn trash_note(root: &Path, rel: &str) -> std::io::Result<String> {
    let src = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    let dst = root.join(".trash").join(safe_rel(rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?);
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if dst.exists() {
        let _ = fs::remove_file(&dst);
    }
    fs::rename(&src, &dst)?;
    Ok(format!(".trash/{rel}"))
}

/// Rename a note within its directory. Ensures `.md` suffix. Returns the new rel path.
pub fn rename_note(root: &Path, rel: &str, new_name: &str) -> std::io::Result<String> {
    let src = note_path(root, rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    let new_name = new_name.trim();
    if new_name.is_empty() || new_name.contains('/') || new_name == "." || new_name == ".." {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid name"));
    }
    let file = if new_name.ends_with(".md") { new_name.to_string() } else { format!("{new_name}.md") };
    let parent = Path::new(rel).parent().map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_default();
    let new_rel = if parent.is_empty() { file } else { format!("{parent}/{file}") };
    let dst = note_path(root, &new_rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    fs::rename(src, dst)?;
    Ok(new_rel)
}

pub fn new_folder(root: &Path, rel: &str) -> std::io::Result<()> {
    let clean = safe_rel(rel).ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad path"))?;
    fs::create_dir_all(root.join(clean))
}

/// Rough word count: each CJK character counts as one, runs of other non-space chars as words.
pub fn count_words(text: &str) -> usize {
    let mut words = 0usize;
    let mut in_word = false;
    for c in text.chars() {
        if c.is_whitespace() {
            in_word = false;
        } else if is_cjk(c) {
            words += 1;
            in_word = false;
        } else if !in_word {
            words += 1;
            in_word = true;
        }
    }
    words
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF)
}

pub fn char_count(text: &str) -> usize {
    text.chars().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-vault-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn frontmatter_is_split_byte_exact() {
        let src = "---\ntitle: Hello\ntags: [a, b]\n---\n# Body\n\ntext\n";
        let (fm, body) = split_frontmatter(src);
        assert_eq!(fm, "---\ntitle: Hello\ntags: [a, b]\n---\n");
        assert_eq!(body, "# Body\n\ntext\n");
        assert_eq!(format!("{fm}{body}"), src);
    }

    #[test]
    fn frontmatter_absent_returns_empty_prefix() {
        let src = "# Just a note\n";
        let (fm, body) = split_frontmatter(src);
        assert!(fm.is_empty());
        assert_eq!(body, src);
    }

    #[test]
    fn frontmatter_fields_parse_simple_pairs() {
        let src = "---\nname: writer\ndescription: Helps rewrite\n---\nbody";
        let fields = parse_frontmatter_fields(src);
        assert!(fields.contains(&("name".into(), "writer".into())));
        assert!(fields.contains(&("description".into(), "Helps rewrite".into())));
    }

    #[test]
    fn frontmatter_fields_parse_block_scalars() {
        let src = "---\nname: demo\ndescription: >\n  First line\n  second line\n\n  New paragraph\nenabled: true\n---\nbody";
        let fields = parse_frontmatter_fields(src);
        let get = |k: &str| fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v.as_str());
        assert_eq!(get("name"), Some("demo"));
        assert_eq!(get("description"), Some("First line second line\nNew paragraph\n"));
        assert_eq!(get("enabled"), Some("true"));

        let literal = "---\ndescription: |-\n  line one\n  line two\n---\nbody";
        let fields = parse_frontmatter_fields(literal);
        let desc = fields.iter().find(|(k, _)| k == "description").map(|(_, v)| v.as_str());
        assert_eq!(desc, Some("line one\nline two"));
    }

    #[test]
    fn wikilinks_extract_alias_and_heading() {
        let body = "See [[使用说明]] and [[Note|alias]] and [[Target#Section]] and [[a#b|c]].";
        assert_eq!(extract_wikilinks(body), vec!["使用说明", "Note", "Target", "a"]);
    }

    #[test]
    fn wikilink_resolves_by_title_path_or_case() {
        let notes = vec![
            NoteMeta::from_rel("欢迎.md"),
            NoteMeta::from_rel("文件夹/嵌套.md"),
            NoteMeta::from_rel("使用说明.md"),
        ];
        assert_eq!(resolve_wikilink(&notes, "使用说明"), Some("使用说明.md".into()));
        assert_eq!(resolve_wikilink(&notes, "嵌套"), Some("文件夹/嵌套.md".into()));
        assert_eq!(resolve_wikilink(&notes, "文件夹/嵌套"), Some("文件夹/嵌套.md".into()));
        assert_eq!(resolve_wikilink(&notes, "missing"), None);
        assert_eq!(resolve_wikilink(&notes, "欢迎"), Some("欢迎.md".into()));
    }

    #[test]
    fn wikilink_new_rel_rejects_traversal() {
        assert_eq!(wikilink_new_rel("新笔记"), "新笔记.md");
        assert_eq!(wikilink_new_rel("目录/笔记"), "目录/笔记.md");
        assert_eq!(wikilink_new_rel("../../etc/passwd"), "etc/passwd.md");
    }

    #[test]
    fn outline_scans_heading_levels() {
        let body = "# One\n\ntext\n## Two\n###### Six\n####### Seven\n#NoSpace\n";
        let items = outline(body);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0], OutlineItem { level: 1, text: "One".into(), line: 0 });
        assert_eq!(items[1], OutlineItem { level: 2, text: "Two".into(), line: 3 });
        assert_eq!(items[2].level, 6);
    }

    #[test]
    fn backlinks_find_notes_linking_to_current() {
        let notes = vec![
            NoteMeta::from_rel("欢迎.md"),
            NoteMeta::from_rel("使用说明.md"),
            NoteMeta::from_rel("其他.md"),
        ];
        let bodies = vec![
            ("欢迎.md".to_string(), "link [[使用说明]]".to_string()),
            ("使用说明.md".to_string(), "self [[使用说明]]".to_string()),
            ("其他.md".to_string(), "[[使用说明|alias]]".to_string()),
        ];
        let found = backlinks(&notes, &bodies, "使用说明.md");
        assert_eq!(found.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["其他.md", "欢迎.md"]);
    }

    #[test]
    fn scan_skips_hidden_dirs_and_sorts() {
        let root = tmp("scan");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::create_dir_all(root.join(".obsidian")).unwrap();
        fs::write(root.join(".obsidian/app.json"), "{}").unwrap();
        fs::write(root.join("欢迎.md"), "hi").unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "nested").unwrap();
        fs::write(root.join("空.md"), "").unwrap();
        let (notes, dirs) = scan(&root);
        assert_eq!(notes.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(), vec!["文件夹/嵌套.md", "欢迎.md", "空.md"]);
        assert!(dirs.contains(&"文件夹".to_string()));
        assert!(!dirs.iter().any(|d| d.contains("obsidian")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn trash_moves_note_to_vault_trash_with_relative_path() {
        let root = tmp("trash");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "body").unwrap();
        let rel = trash_note(&root, "文件夹/嵌套.md").unwrap();
        assert_eq!(rel, ".trash/文件夹/嵌套.md");
        assert!(!root.join("文件夹/嵌套.md").exists());
        assert_eq!(fs::read_to_string(root.join(".trash/文件夹/嵌套.md")).unwrap(), "body");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_keeps_directory_and_adds_md() {
        let root = tmp("rename");
        fs::create_dir_all(root.join("文件夹")).unwrap();
        fs::write(root.join("文件夹/嵌套.md"), "x").unwrap();
        let new_rel = rename_note(&root, "文件夹/嵌套.md", "改名").unwrap();
        assert_eq!(new_rel, "文件夹/改名.md");
        assert!(root.join("文件夹/改名.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn save_and_read_note_roundtrip_creates_dirs() {
        let root = tmp("save");
        write_note(&root, "a/b/c.md", "hello").unwrap();
        assert_eq!(read_note(&root, "a/b/c.md").unwrap(), "hello");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn word_and_char_counts_handle_cjk() {
        assert_eq!(count_words("hello world 你好"), 4);
        assert_eq!(char_count("你好ab"), 4);
    }
}

/// Convert `[[wikilink]]` / `[[target|alias]]` occurrences into Markdown links that the
/// preview renderer can route back to the vault through the `runenote://wikilink/` scheme.
pub fn wikilinks_to_markdown(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(start) = rest.find("[[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        if let Some(end) = after.find("]]") {
            let inner = &after[..end];
            let (raw_target, alias) = match inner.split_once('|') {
                Some((t, a)) => (t, Some(a)),
                None => (inner, None),
            };
            let target = raw_target.split('#').next().unwrap_or(raw_target).trim();
            let label = alias.unwrap_or(raw_target).trim();
            if target.is_empty() {
                out.push_str(&rest[start..start + 2 + end + 2]);
            } else {
                out.push('[');
                out.push_str(label);
                out.push_str("](runenote://wikilink/");
                out.push_str(target);
                out.push(')');
            }
            rest = &after[end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod wikilink_md_tests {
    use super::*;

    #[test]
    fn converts_wikilinks_with_alias_and_anchor() {
        let md = wikilinks_to_markdown("见 [[使用说明]] 和 [[欢迎|首页]] 以及 [[目标#小节]]");
        assert_eq!(
            md,
            "见 [使用说明](runenote://wikilink/使用说明) 和 [首页](runenote://wikilink/欢迎) 以及 [目标#小节](runenote://wikilink/目标)"
        );
    }

    #[test]
    fn leaves_unclosed_brackets_untouched() {
        assert_eq!(wikilinks_to_markdown("a [[b"), "a [[b");
    }
}
