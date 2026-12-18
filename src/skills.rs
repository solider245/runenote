//! Markdown + frontmatter skill files under the app data directory.

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skill {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub body: String,
    pub enabled: bool,
}

impl Skill {
    pub fn template(slug: String) -> Self {
        Self {
            slug,
            name: "New Skill".into(),
            description: "Describe when this skill applies".into(),
            body: "Write the instructions here.\n".into(),
            enabled: false,
        }
    }
}

pub fn parse_skill(content: &str, fallback_slug: &str) -> Skill {
    let fields = crate::vault::parse_frontmatter_fields(content);
    let (_, body) = crate::vault::split_frontmatter(content);
    let get = |k: &str| fields.iter().find(|(fk, _)| fk == k).map(|(_, v)| v.clone());
    let name = get("name").filter(|v| !v.is_empty()).unwrap_or_else(|| fallback_slug.to_string());
    let description = get("description").map(|v| v.trim().to_string()).unwrap_or_default();
    let enabled = matches!(get("enabled").as_deref(), Some("true") | Some("True") | Some("1"));
    Skill {
        slug: fallback_slug.to_string(),
        name,
        description,
        body: body.trim_start_matches('\n').to_string(),
        enabled,
    }
}

pub fn render_skill(skill: &Skill) -> String {
    format!(
        "---\nname: {}\ndescription: {}\nenabled: {}\n---\n\n{}",
        skill.name.trim(),
        skill.description.trim(),
        if skill.enabled { "true" } else { "false" },
        skill.body
    )
}

/// Scan a skills directory. Supports both flat `skills/<slug>.md` files and the
/// common `skills/<slug>/SKILL.md` (or `skill.md`) layout used by Alma/Claude skills.
pub fn scan_skills(dir: &Path) -> Vec<Skill> {
    let mut out: Vec<Skill> = Vec::new();
    let Ok(read) = fs::read_dir(dir) else { return out };
    for entry in read.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') {
                continue;
            }
            let nested = [path.join("SKILL.md"), path.join("skill.md")]
                .into_iter()
                .find(|p| p.is_file());
            if let Some(p) = nested {
                if let Ok(content) = fs::read_to_string(&p) {
                    out.push(parse_skill(&content, &name));
                }
            }
            continue;
        }
        if path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Some(slug) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if let Ok(content) = fs::read_to_string(&path) {
            out.push(parse_skill(&content, slug));
        }
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    out.dedup_by(|a, b| a.slug == b.slug);
    sort_skills(&mut out);
    out
}

/// Enabled skills first (they are what the AI actually sees), then by slug.
pub fn sort_skills(skills: &mut [Skill]) {
    skills.sort_by(|a, b| b.enabled.cmp(&a.enabled).then_with(|| a.slug.cmp(&b.slug)));
}

/// Counts shown in the skill manager header.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkillStats {
    pub total: usize,
    pub enabled: usize,
    /// Characters of body text of the enabled skills (what lands in the system prompt).
    pub enabled_chars: usize,
    /// Characters of body text of every skill.
    pub total_chars: usize,
}

pub fn stats(skills: &[Skill]) -> SkillStats {
    let mut s = SkillStats { total: skills.len(), ..SkillStats::default() };
    for sk in skills {
        let chars = sk.body.chars().count();
        s.total_chars += chars;
        if sk.enabled {
            s.enabled += 1;
            s.enabled_chars += chars;
        }
    }
    s
}

/// First `limit` characters of `text`, with an ellipsis marker when it was cut.
pub fn preview_excerpt(text: &str, limit: usize) -> String {
    let mut out: String = text.chars().take(limit).collect();
    if text.chars().count() > limit {
        out.push('…');
    }
    out
}

/// Path to edit/delete an existing skill: nested `<slug>/SKILL.md` if present, else flat `<slug>.md`.
pub fn skill_path(dir: &Path, slug: &str) -> PathBuf {
    for nested in [dir.join(slug).join("SKILL.md"), dir.join(slug).join("skill.md")] {
        if nested.is_file() {
            return nested;
        }
    }
    dir.join(format!("{slug}.md"))
}

pub fn save_skill(dir: &Path, skill: &Skill) -> Result<(), String> {
    let path = skill_path(dir, &skill.slug);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&path, render_skill(skill)).map_err(|e| e.to_string())
}

pub fn delete_skill(dir: &Path, slug: &str) -> Result<(), String> {
    let path = skill_path(dir, slug);
    fs::remove_file(&path).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        if parent != dir && parent.file_name().and_then(|n| n.to_str()) == Some(slug) {
            let _ = fs::remove_dir(parent);
        }
    }
    Ok(())
}

/// 64-bit FNV-1a, used to keep a stable suffix for names with no ASCII alphanumerics (e.g. 中文).
fn fnv1a_64(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Turn a display name into a file-system friendly slug. Names that carry no ASCII alphanumerics
/// (「新建技能」) become `skill-<hash>` instead of all collapsing onto `skill` / `skill-2`.
pub fn slugify(base: &str) -> String {
    let mut stem: String = base
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while stem.contains("--") {
        stem = stem.replace("--", "-");
    }
    let stem = stem.trim_matches('-').to_string();
    if stem.is_empty() {
        // Keep the token stable for the same input so re-running gives the same base name.
        return format!("skill-{:08x}", fnv1a_64(base.trim()) & 0xffff_ffff);
    }
    stem
}

pub fn unique_slug(dir: &Path, base: &str) -> String {
    let stem = slugify(base);
    let mut candidate = stem.clone();
    let mut n = 2;
    while dir.join(format!("{candidate}.md")).exists() || dir.join(&candidate).exists() {
        candidate = format!("{stem}-{n}");
        n += 1;
    }
    candidate
}

/// Combined length cap for enabled skill bodies injected into the AI system prompt.
pub const SKILL_CHAR_LIMIT: usize = 20_000;

/// Rename a skill's slug: write the content to the new location, then delete the old one.
/// Blank names fall back to [`slugify`]; collisions with a different existing skill are refused.
pub fn rename_skill(dir: &Path, old_slug: &str, new_name: &str) -> Result<String, String> {
    let old_path = skill_path(dir, old_slug);
    if !old_path.is_file() {
        return Err(format!("找不到 skill 文件: {}", old_path.display()));
    }
    let new_slug = slugify(new_name);
    if new_slug == old_slug {
        return Ok(new_slug);
    }
    let taken = skill_path(dir, &new_slug).exists() || dir.join(&new_slug).exists();
    if taken {
        return Err(format!("slug 已存在: {new_slug}"));
    }
    let content = fs::read_to_string(&old_path).map_err(|e| e.to_string())?;
    // Preserve the layout: a nested `<slug>/SKILL.md` moves to `<new_slug>/SKILL.md`.
    let old_nested = old_path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("SKILL.md"));
    let new_path = if old_nested {
        dir.join(&new_slug).join("SKILL.md")
    } else {
        dir.join(format!("{new_slug}.md"))
    };
    if let Some(parent) = new_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(&new_path, content).map_err(|e| e.to_string())?;
    let _ = delete_skill(dir, old_slug);
    Ok(new_slug)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: usize,
    pub skipped: usize,
}

impl ImportReport {
    pub fn message(&self) -> String {
        format!("导入 {} 个 skill（跳过 {} 个重复）", self.imported, self.skipped)
    }
}

/// Recursively find `SKILL.md` (or `skill.md`) files under `src` and save each as a skill in
/// `dest`. Existing identical skills are skipped; slug clashes get a `-2`, `-3` … suffix.
pub fn import_dir(src: &Path, dest: &Path) -> Result<ImportReport, String> {
    if !src.is_dir() {
        return Err(format!("不是目录: {}", src.display()));
    }
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    collect_skill_files(src, &mut found, 0);
    found.sort_by(|a, b| a.1.cmp(&b.1));
    let mut seen = scan_skills(dest);
    let mut report = ImportReport::default();
    for (fallback_slug, path) in found {
        let Ok(content) = fs::read_to_string(&path) else { continue };
        let mut skill = parse_skill(&content, &fallback_slug);
        let duplicate = seen.iter().any(|e| {
            e.name == skill.name && e.description == skill.description && e.body == skill.body
        });
        if duplicate {
            report.skipped += 1;
            continue;
        }
        skill.slug = unique_slug(dest, &skill.slug);
        save_skill(dest, &skill)?;
        seen.push(skill);
        report.imported += 1;
    }
    Ok(report)
}

fn collect_skill_files(dir: &Path, out: &mut Vec<(String, PathBuf)>, depth: usize) {
    if depth > 8 {
        return;
    }
    let Ok(read) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = read.flatten().collect();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            let nested = [path.join("SKILL.md"), path.join("skill.md")]
                .into_iter()
                .find(|p| p.is_file());
            match nested {
                Some(p) => {
                    out.push((name.clone(), p));
                    continue;
                }
                None => collect_skill_files(&path, out, depth + 1),
            }
            continue;
        }
        if name.eq_ignore_ascii_case("SKILL.md") {
            let fallback = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "skill".into());
            out.push((fallback, path));
        }
    }
}

/// Concatenate enabled skill bodies for the AI system prompt, stopping at
/// [`SKILL_CHAR_LIMIT`] and noting the cut.
pub fn skills_system_suffix(skills: &[Skill]) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    let mut truncated = false;
    for s in skills.iter().filter(|s| s.enabled) {
        // "\n\n---\n\n# Skill: " (16) + name + "\n" (1) + body
        let block = 16 + s.name.chars().count() + 1 + s.body.chars().count();
        if used + block > SKILL_CHAR_LIMIT {
            truncated = true;
            break;
        }
        used += block;
        out.push_str("\n\n---\n\n# Skill: ");
        out.push_str(&s.name);
        out.push('\n');
        out.push_str(&s.body);
    }
    if truncated {
        out.push_str(&format!(
            "\n\n[已截断：启用的 skill 正文总长超过 {SKILL_CHAR_LIMIT} 字符，后面的 skill 未附上]"
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-skills-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn skill_roundtrip_preserves_name_description_body_enabled() {
        let dir = tmp("roundtrip");
        let skill = Skill {
            slug: "writer".into(),
            name: "Writer".into(),
            description: "Polish prose".into(),
            body: "# Rules\n- Be concise\n".into(),
            enabled: true,
        };
        save_skill(&dir, &skill).unwrap();
        let loaded = scan_skills(&dir);
        assert_eq!(loaded, vec![skill]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggling_enabled_persists_after_reload() {
        let dir = tmp("toggle");
        let mut skill = Skill::template("notes".into());
        save_skill(&dir, &skill).unwrap();
        assert!(!scan_skills(&dir)[0].enabled);
        skill.enabled = true;
        save_skill(&dir, &skill).unwrap();
        assert!(scan_skills(&dir)[0].enabled);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_removes_skill_file() {
        let dir = tmp("delete");
        save_skill(&dir, &Skill::template("gone".into())).unwrap();
        delete_skill(&dir, "gone").unwrap();
        assert!(!skill_path(&dir, "gone").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_slug_avoids_collisions() {
        let dir = tmp("slug");
        assert_eq!(unique_slug(&dir, "My Skill"), "my-skill");
        save_skill(&dir, &Skill::template("my-skill".into())).unwrap();
        assert_eq!(unique_slug(&dir, "My Skill"), "my-skill-2");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_suffix_includes_only_enabled_skills() {
        let skills = vec![
            Skill { slug: "a".into(), name: "Alpha".into(), description: "".into(), body: "AAA body".into(), enabled: true },
            Skill { slug: "b".into(), name: "Beta".into(), description: "".into(), body: "BBB body".into(), enabled: false },
        ];
        let suffix = skills_system_suffix(&skills);
        assert!(suffix.contains("# Skill: Alpha"));
        assert!(suffix.contains("AAA body"));
        assert!(!suffix.contains("BBB body"));
        assert!(suffix.starts_with("\n\n---\n\n"));
    }

    #[test]
    fn parse_without_enabled_defaults_false() {
        let s = parse_skill("---\nname: X\ndescription: Y\n---\n\nbody", "x");
        assert!(!s.enabled);
        assert_eq!(s.body, "body");
    }

    #[test]
    fn parses_multiline_description_block_scalar() {
        let src = "---\nname: Greeter\ndescription: >\n  Use when the user greets you\n  or asks for a friendly hello.\nenabled: true\n---\n\nSay hi.\n";
        let s = parse_skill(src, "greeter");
        assert_eq!(s.name, "Greeter");
        assert_eq!(s.description, "Use when the user greets you or asks for a friendly hello.");
        assert!(s.enabled);
    }

    #[test]
    fn scans_nested_skill_md_and_saves_back_in_place() {
        let dir = tmp("nested");
        let nested = dir.join("my-skill");
        fs::create_dir_all(&nested).unwrap();
        fs::write(
            nested.join("SKILL.md"),
            "---\nname: Nested Skill\ndescription: |\n  first\n  second\n---\n\nBody here\n",
        )
        .unwrap();
        let loaded = scan_skills(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].slug, "my-skill");
        assert_eq!(loaded[0].name, "Nested Skill");
        assert_eq!(loaded[0].description, "first\nsecond");
        assert_eq!(loaded[0].body, "Body here\n");
        // Editing a nested skill writes back to its SKILL.md, not a new flat file.
        let mut edited = loaded[0].clone();
        edited.enabled = true;
        save_skill(&dir, &edited).unwrap();
        assert!(nested.join("SKILL.md").is_file());
        assert!(!dir.join("my-skill.md").exists());
        assert!(scan_skills(&dir)[0].enabled);
        // Slug allocation avoids clashing with an existing nested directory.
        assert_eq!(unique_slug(&dir, "My Skill"), "my-skill-2");
        delete_skill(&dir, "my-skill").unwrap();
        assert!(!nested.join("SKILL.md").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enabled_skills_sort_first() {
        let dir = tmp("sort");
        let mut off = Skill::template("aaa".into());
        off.name = "Off".into();
        let mut on = Skill::template("zzz".into());
        on.name = "On".into();
        on.enabled = true;
        save_skill(&dir, &off).unwrap();
        save_skill(&dir, &on).unwrap();
        let loaded = scan_skills(&dir);
        assert_eq!(loaded[0].slug, "zzz", "enabled skill must come first");
        assert_eq!(loaded[1].slug, "aaa");
        // sort_skills is stable for consistent state updates as well.
        let mut list = vec![off.clone(), on.clone()];
        sort_skills(&mut list);
        assert_eq!(list[0].slug, "zzz");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_ascii_names_get_distinct_hashed_slugs() {
        let dir = tmp("cjk-slug");
        let a = unique_slug(&dir, "新建技能");
        let b = unique_slug(&dir, "写作助手");
        assert!(a.starts_with("skill-"), "got: {a}");
        assert!(b.starts_with("skill-"), "got: {b}");
        assert_ne!(a, b, "different Chinese names must not collapse onto one slug");
        // The hash is stable for the same input, and collisions still get a numeric suffix.
        assert_eq!(a, unique_slug(&dir, "新建技能"));
        save_skill(&dir, &Skill::template(a.clone())).unwrap();
        assert_eq!(unique_slug(&dir, "新建技能"), format!("{a}-2"));
        // ASCII names keep the readable slug.
        assert_eq!(slugify("My Skill!"), "my-skill");
        assert_eq!(slugify("  "), format!("skill-{:08x}", super::fnv1a_64("") & 0xffff_ffff));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_skill_writes_new_file_and_deletes_old() {
        let dir = tmp("rename");
        let mut sk = Skill::template("old-slug".into());
        sk.name = "Writer".into();
        sk.enabled = true;
        sk.body = "# Rules\n".into();
        save_skill(&dir, &sk).unwrap();

        let new_slug = rename_skill(&dir, "old-slug", "New Writer").unwrap();
        assert_eq!(new_slug, "new-writer");
        assert!(!dir.join("old-slug.md").exists());
        let loaded = scan_skills(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].slug, "new-writer");
        assert_eq!(loaded[0].name, "Writer");
        assert!(loaded[0].enabled);
        assert!(loaded[0].body.contains("# Rules"));

        // Renaming onto an existing slug is refused and leaves both files alone.
        save_skill(&dir, &Skill::template("other".into())).unwrap();
        assert!(rename_skill(&dir, "new-writer", "other").is_err());
        assert!(dir.join("new-writer.md").is_file());
        assert!(dir.join("other.md").is_file());
        // A slug that already matches is a no-op; a missing skill is an error.
        assert_eq!(rename_skill(&dir, "other", "Other").unwrap(), "other");
        assert!(rename_skill(&dir, "nope", "whatever").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rename_nested_skill_keeps_the_nested_layout() {
        let dir = tmp("rename-nested");
        let nested = dir.join("writer");
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("SKILL.md"), "---\nname: Writer\ndescription: d\nenabled: true\n---\n\nBody\n").unwrap();
        let new_slug = rename_skill(&dir, "writer", "prose").unwrap();
        assert_eq!(new_slug, "prose");
        assert!(dir.join("prose").join("SKILL.md").is_file());
        assert!(!nested.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_dir_recursively_finds_skill_md_and_skips_duplicates() {
        let src = tmp("import-src");
        let dest = tmp("import-dest");
        fs::create_dir_all(src.join("alpha")).unwrap();
        fs::write(src.join("alpha/SKILL.md"), "---\nname: Alpha\ndescription: first\nenabled: true\n---\n\nA body\n").unwrap();
        fs::create_dir_all(src.join("group/beta")).unwrap();
        fs::write(src.join("group/beta/SKILL.md"), "---\nname: Beta\ndescription: second\n---\n\nB body\n").unwrap();
        fs::write(src.join("loose.md"), "---\nname: Loose\n---\n\nnot a SKILL.md\n").unwrap();

        let report = import_dir(&src, &dest).unwrap();
        assert_eq!(report.imported, 2, "{:?}", scan_skills(&dest));
        assert_eq!(report.skipped, 0);
        let mut slugs: Vec<String> = scan_skills(&dest).into_iter().map(|s| s.slug).collect();
        slugs.sort();
        assert_eq!(slugs, vec!["alpha".to_string(), "beta".to_string()]);
        assert!(scan_skills(&dest).iter().any(|s| s.enabled && s.name == "Alpha"));
        assert!(report.message().contains("导入 2"));

        // Re-importing the same tree skips both.
        let again = import_dir(&src, &dest).unwrap();
        assert_eq!((again.imported, again.skipped), (0, 2));
        assert_eq!(scan_skills(&dest).len(), 2);

        // A different skill with the same dir name gets a suffixed slug.
        save_skill(&dest, &Skill { slug: "gamma".into(), name: "Gamma".into(), description: "x".into(), body: "G\n".into(), enabled: false }).unwrap();
        let src2 = tmp("import-src2");
        fs::create_dir_all(src2.join("gamma")).unwrap();
        fs::write(src2.join("gamma/SKILL.md"), "---\nname: Other\ndescription: y\n---\n\nOther body\n").unwrap();
        assert_eq!(import_dir(&src2, &dest).unwrap().imported, 1);
        assert!(dest.join("gamma-2.md").is_file());

        assert!(import_dir(&src.join("missing"), &dest).is_err());
        let _ = fs::remove_dir_all(&src);
        let _ = fs::remove_dir_all(&src2);
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn stats_count_enabled_skills_and_characters() {
        let skills = vec![
            Skill { slug: "a".into(), name: "A".into(), description: "".into(), body: "12345".into(), enabled: true },
            Skill { slug: "b".into(), name: "B".into(), description: "".into(), body: "abc".into(), enabled: false },
            Skill { slug: "c".into(), name: "C".into(), description: "".into(), body: "中文".into(), enabled: true },
        ];
        let st = stats(&skills);
        assert_eq!(st.total, 3);
        assert_eq!(st.enabled, 2);
        assert_eq!(st.enabled_chars, 7);
        assert_eq!(st.total_chars, 10);
        assert_eq!(stats(&[]), SkillStats::default());
    }

    #[test]
    fn preview_excerpt_cuts_on_char_boundaries() {
        let text = "abcdefghij";
        assert_eq!(preview_excerpt(text, 4), "abcd…");
        assert_eq!(preview_excerpt(text, 10), "abcdefghij");
        assert_eq!(preview_excerpt("中文测试内容", 2), "中文…");
    }
}
