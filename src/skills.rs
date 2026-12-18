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
    let description = get("description").unwrap_or_default();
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

pub fn scan_skills(dir: &Path) -> Vec<Skill> {
    let mut out = Vec::new();
    let Ok(read) = fs::read_dir(dir) else { return out };
    for entry in read.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Some(slug) = path.file_stem().and_then(|s| s.to_str()) else { continue };
        if let Ok(content) = fs::read_to_string(&path) {
            out.push(parse_skill(&content, slug));
        }
    }
    out.sort_by(|a, b| a.slug.cmp(&b.slug));
    out
}

pub fn skill_path(dir: &Path, slug: &str) -> PathBuf {
    dir.join(format!("{slug}.md"))
}

pub fn save_skill(dir: &Path, skill: &Skill) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    fs::write(skill_path(dir, &skill.slug), render_skill(skill)).map_err(|e| e.to_string())
}

pub fn delete_skill(dir: &Path, slug: &str) -> Result<(), String> {
    fs::remove_file(skill_path(dir, slug)).map_err(|e| e.to_string())
}

pub fn unique_slug(dir: &Path, base: &str) -> String {
    let mut stem: String = base
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    while stem.contains("--") {
        stem = stem.replace("--", "-");
    }
    let stem = stem.trim_matches('-').to_string();
    let stem = if stem.is_empty() { "skill".to_string() } else { stem };
    let mut candidate = stem.clone();
    let mut n = 2;
    while skill_path(dir, &candidate).exists() {
        candidate = format!("{stem}-{n}");
        n += 1;
    }
    candidate
}

/// Concatenate enabled skill bodies for the AI system prompt.
pub fn skills_system_suffix(skills: &[Skill]) -> String {
    let mut out = String::new();
    for s in skills.iter().filter(|s| s.enabled) {
        out.push_str("\n\n---\n\n# Skill: ");
        out.push_str(&s.name);
        out.push('\n');
        out.push_str(&s.body);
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
}
