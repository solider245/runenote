//! Filename filtering and full-text body search (pure functions).

use crate::vault::NoteMeta;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub rel: String,
    pub title: String,
    pub line: usize,
    pub snippet: String,
}

/// Subsequence fuzzy match score (higher is better); `None` when not a match.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i64> {
    let q: Vec<char> = query.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let hay: Vec<char> = text.to_lowercase().chars().collect();
    let mut qi = 0;
    let mut score = 0i64;
    let mut last: Option<usize> = None;
    let mut consecutive = 0i64;
    for (i, c) in hay.iter().enumerate() {
        if qi < q.len() && *c == q[qi] {
            let gap = last.map(|l| i.saturating_sub(l + 1)).unwrap_or(0) as i64;
            consecutive = if gap == 0 { consecutive + 1 } else { 0 };
            score += 10 + consecutive * 5 - gap.min(20);
            if last.is_none() || gap > 0 {
                if i == 0 || !hay[i - 1].is_alphanumeric() {
                    score += 8;
                }
            }
            last = Some(i);
            qi += 1;
        }
    }
    if qi == q.len() { Some(score) } else { None }
}

/// Filter notes by title/path fuzzy match, ranked best first. Empty query returns all notes.
pub fn filter_notes<'a>(notes: &'a [NoteMeta], query: &str) -> Vec<&'a NoteMeta> {
    if query.trim().is_empty() {
        return notes.iter().collect();
    }
    let mut scored: Vec<(i64, &NoteMeta)> = notes
        .iter()
        .filter_map(|n| {
            let s_title = fuzzy_score(query, &n.title);
            let s_rel = fuzzy_score(query, &n.rel);
            match (s_title, s_rel) {
                (Some(a), Some(b)) => Some((a.max(b) + 5, n)),
                (Some(a), None) => Some((a + 5, n)),
                (None, Some(b)) => Some((b, n)),
                (None, None) => None,
            }
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.rel.cmp(&b.1.rel)));
    scored.into_iter().map(|(_, n)| n).collect()
}

/// Case-insensitive substring search across note bodies. Returns note/line/snippet hits.
pub fn search_body(notes: &[NoteMeta], bodies: &[(String, String)], query: &str) -> Vec<SearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    for (rel, body) in bodies {
        let title = notes
            .iter()
            .find(|n| &n.rel == rel)
            .map(|n| n.title.clone())
            .unwrap_or_else(|| NoteMeta::from_rel(rel).title);
        for (idx, line) in body.lines().enumerate() {
            if line.to_lowercase().contains(&q) {
                hits.push(SearchHit {
                    rel: rel.clone(),
                    title: title.clone(),
                    line: idx + 1,
                    snippet: make_snippet(line, &q),
                });
            }
        }
    }
    hits.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.line.cmp(&b.line)));
    hits
}

fn make_snippet(line: &str, lower_query: &str) -> String {
    let trimmed = line.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 120 {
        return trimmed.to_string();
    }
    let lower: Vec<char> = trimmed.to_lowercase().chars().collect();
    let qchars: Vec<char> = lower_query.chars().collect();
    let pos = lower.windows(qchars.len().max(1)).position(|w| w == qchars.as_slice()).unwrap_or(0);
    let start = pos.saturating_sub(40);
    let end = (start + 120).min(chars.len());
    let mut s: String = chars[start..end].iter().collect();
    if end < chars.len() {
        s.push('…');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn notes() -> Vec<NoteMeta> {
        vec![
            NoteMeta::from_rel("欢迎.md"),
            NoteMeta::from_rel("使用说明.md"),
            NoteMeta::from_rel("文件夹/嵌套.md"),
        ]
    }

    #[test]
    fn fuzzy_matches_subsequence_and_rejects() {
        assert!(fuzzy_score("hy", "欢迎").is_some() || fuzzy_score("hy", "huanying").is_some());
        assert!(fuzzy_score("nest", "文件夹/嵌套").is_none());
        assert!(fuzzy_score("qh", "欢迎 hello").is_none());
        assert!(fuzzy_score("wel", "欢迎 welcome").is_some());
    }

    #[test]
    fn filter_ranks_title_match_first() {
        let n = notes();
        let out = filter_notes(&n, "说明");
        assert_eq!(out[0].rel, "使用说明.md");
    }

    #[test]
    fn filter_empty_query_returns_all() {
        let n = notes();
        assert_eq!(filter_notes(&n, "").len(), 3);
    }

    #[test]
    fn body_search_finds_word_only_in_body_with_line_number() {
        let n = notes();
        let bodies = vec![
            ("欢迎.md".to_string(), "# 欢迎\n\n这里提到 xyzzy 关键字。\n第二行\n".to_string()),
            ("使用说明.md".to_string(), "# 使用说明\n\n普通内容\n".to_string()),
        ];
        let hits = search_body(&n, &bodies, "XYZZY");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "欢迎.md");
        assert_eq!(hits[0].line, 3);
        assert!(hits[0].snippet.contains("xyzzy"));
        assert_eq!(hits[0].title, "欢迎");
    }

    #[test]
    fn body_search_empty_query_no_hits() {
        let n = notes();
        assert!(search_body(&n, &[], "  ").is_empty());
    }

    #[test]
    fn body_search_long_line_snippet_is_clamped() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let long = format!("{} needle {}", "x".repeat(200), "y".repeat(200));
        let hits = search_body(&n, &[("a.md".into(), long)], "needle");
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.chars().count() <= 121);
    }
}
