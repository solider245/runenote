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

/// Filter notes by title/path fuzzy match, ranked best first. Equal scores break by
/// modification time (newest first), then by relative path. Empty query returns all notes.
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
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.mtime.cmp(&a.1.mtime))
            .then_with(|| a.1.rel.cmp(&b.1.rel))
    });
    scored.into_iter().map(|(_, n)| n).collect()
}

/// Default cap on body-search hits so a very common word cannot stall the UI.
pub const DEFAULT_MAX_HITS: usize = 100;

/// Upper bound for the configurable body-search hit cap (`search.max_hits`).
pub const MAX_HITS_LIMIT: usize = 1000;

/// Notes larger than this are skipped by body search (#64); title/path search still sees
/// them because it never reads the body.
pub const MAX_BODY_SEARCH_BYTES: usize = 1_048_576;

/// Whether a body of `len` bytes is small enough to scan for search hits.
pub fn body_searchable(len: usize) -> bool {
    len <= MAX_BODY_SEARCH_BYTES
}

/// Split a body query into whitespace-separated terms (all must match: AND).
fn query_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(|t| t.to_lowercase()).filter(|t| !t.is_empty()).collect()
}

/// Case-insensitive substring search across note bodies. Multi-word queries require every
/// term to appear on the same line (AND). Bodies over [`MAX_BODY_SEARCH_BYTES`] are skipped.
/// Returns note/line/snippet hits, capped at `max_hits` (clamped to `1..=MAX_HITS_LIMIT`).
///
/// `bodies` is generic over its pair types so callers can pass owned `(String, String)`
/// pairs or borrowed `(&str, &str)` views of a body cache without copying the bodies.
pub fn search_body<S, B>(
    notes: &[NoteMeta],
    bodies: &[(S, B)],
    query: &str,
    max_hits: usize,
) -> Vec<SearchHit>
where
    S: AsRef<str>,
    B: AsRef<str>,
{
    let terms = query_terms(query);
    if terms.is_empty() {
        return Vec::new();
    }
    let max_hits = max_hits.clamp(1, MAX_HITS_LIMIT);
    // One title lookup per note instead of scanning `notes` for every body (O(n^2)).
    // `or_insert` keeps the first entry, matching the old `find` on duplicate rels.
    let mut titles: std::collections::HashMap<&str, &str> =
        std::collections::HashMap::with_capacity(notes.len());
    for n in notes {
        titles.entry(n.rel.as_str()).or_insert(n.title.as_str());
    }
    let mut hits = Vec::new();
    'notes: for (rel, body) in bodies {
        let (rel, body) = (rel.as_ref(), body.as_ref());
        if !body_searchable(body.len()) {
            continue;
        }
        for (idx, line) in body.lines().enumerate() {
            let lower = line.to_lowercase();
            if !terms.iter().all(|t| lower.contains(t.as_str())) {
                continue;
            }
            let title = titles
                .get(rel)
                .map(|t| (*t).to_string())
                .unwrap_or_else(|| NoteMeta::from_rel(rel).title);
            hits.push(SearchHit {
                rel: rel.to_string(),
                title,
                line: idx + 1,
                snippet: make_snippet(line, &terms[0]),
            });
            if hits.len() >= max_hits {
                break 'notes;
            }
        }
    }
    hits.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.line.cmp(&b.line)));
    hits
}

/// Clamp a snippet to ~120 chars, centred on the first query term so the match stays visible.
fn make_snippet(line: &str, term: &str) -> String {
    let trimmed = line.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 120 {
        return trimmed.to_string();
    }
    let lower: Vec<char> = trimmed.to_lowercase().chars().collect();
    let qchars: Vec<char> = term.chars().collect();
    let pos = if qchars.is_empty() || qchars.len() > lower.len() {
        0
    } else {
        lower.windows(qchars.len()).position(|w| w == qchars.as_slice()).unwrap_or(0)
    };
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
        let hits = search_body(&n, &bodies, "XYZZY", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rel, "欢迎.md");
        assert_eq!(hits[0].line, 3);
        assert!(hits[0].snippet.contains("xyzzy"));
        assert_eq!(hits[0].title, "欢迎");
    }

    #[test]
    fn body_search_empty_query_no_hits() {
        let n = notes();
        assert!(search_body(&n, &[] as &[(String, String)], "  ", DEFAULT_MAX_HITS).is_empty());
    }

    #[test]
    fn body_search_long_line_snippet_is_clamped() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let long = format!("{} needle {}", "x".repeat(200), "y".repeat(200));
        let hits = search_body(&n, &[("a.md".to_string(), long)], "needle", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.chars().count() <= 121);
    }

    #[test]
    fn title_search_ties_break_by_newest_mtime() {
        let notes = vec![
            NoteMeta::from_rel_mtime("a/alpha.md", 100),
            NoteMeta::from_rel_mtime("b/alpha.md", 300),
            NoteMeta::from_rel_mtime("c/alpha.md", 200),
        ];
        let out = filter_notes(&notes, "alpha");
        assert_eq!(
            out.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(),
            vec!["b/alpha.md", "c/alpha.md", "a/alpha.md"]
        );
    }

    #[test]
    fn title_search_score_still_beats_mtime() {
        let notes = vec![
            NoteMeta::from_rel_mtime("说明.md", 1),
            NoteMeta::from_rel_mtime("说-明.md", 999),
        ];
        let out = filter_notes(&notes, "说明");
        assert_eq!(
            out.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(),
            vec!["说明.md", "说-明.md"]
        );
    }

    #[test]
    fn body_search_requires_every_term_on_the_same_line() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let body = "alpha here\nbeta there\nalpha and beta together\n".to_string();
        let hits = search_body(&n, &[("a.md".to_string(), body.clone())], "alpha beta", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].line, 3);
        // single term still matches both lines
        assert_eq!(search_body(&n, &[("a.md".to_string(), body)], "alpha", DEFAULT_MAX_HITS).len(), 2);
    }

    #[test]
    fn body_search_caps_hits_at_max_and_stops_early() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let body: String = (0..2500).map(|i| format!("needle line {i}\n")).collect();
        let hits = search_body(&n, &[("a.md".to_string(), body.clone())], "needle", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 100);
        // The cap is configurable and clamped to the documented 1..=MAX_HITS_LIMIT range.
        assert_eq!(search_body(&n, &[("a.md".to_string(), body.clone())], "needle", 7).len(), 7);
        assert_eq!(search_body(&n, &[("a.md".to_string(), body.clone())], "needle", 0).len(), 1);
        assert_eq!(search_body(&n, &[("a.md".to_string(), body)], "needle", usize::MAX).len(), MAX_HITS_LIMIT);
    }

    #[test]
    fn body_search_skips_files_over_one_megabyte_but_titles_still_match() {
        assert!(body_searchable(MAX_BODY_SEARCH_BYTES));
        assert!(!body_searchable(MAX_BODY_SEARCH_BYTES + 1));

        let n = vec![NoteMeta::from_rel("big.md")];
        let mut big = String::from("needle at the top\n");
        while big.len() <= MAX_BODY_SEARCH_BYTES {
            big.push_str("padding padding padding padding padding padding\n");
        }
        assert!(big.len() > MAX_BODY_SEARCH_BYTES);
        assert!(search_body(&n, &[("big.md".to_string(), big)], "needle", DEFAULT_MAX_HITS).is_empty());
        // Title/path search never reads the body, so the note is still findable.
        assert_eq!(filter_notes(&n, "big").len(), 1);
    }

    #[test]
    fn body_search_borrowed_and_owned_bodies_agree() {
        let n = vec![NoteMeta::from_rel("a.md"), NoteMeta::from_rel("b.md")];
        let owned = vec![
            ("a.md".to_string(), "alpha\nbeta gamma\n".to_string()),
            ("b.md".to_string(), "beta\n".to_string()),
        ];
        let borrowed: Vec<(&str, &str)> =
            owned.iter().map(|(rel, body)| (rel.as_str(), body.as_str())).collect();
        // The state layer now passes borrowed cache views; results must stay identical.
        for q in ["beta", "alpha beta", "BETA", ""] {
            assert_eq!(
                search_body(&n, &owned, q, DEFAULT_MAX_HITS),
                search_body(&n, &borrowed, q, DEFAULT_MAX_HITS),
                "query {q:?}"
            );
        }
    }

    #[test]
    fn body_search_chinese_multi_term_requires_same_line() {
        let n = vec![NoteMeta::from_rel("笔记.md")];
        let body = "第一行：紫水晶\n第二行：紫水晶 与 项目\n第三行：项目\n";
        let hits = search_body(&n, &[("笔记.md", body)], "紫水晶 项目", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(hits[0].line, 2);
    }

    #[test]
    fn body_search_falls_back_to_rel_title_when_note_missing() {
        let hits = search_body(&[], &[("目录/未知笔记.md", "needle\n")], "needle", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "未知笔记");
    }

    #[test]
    fn body_search_snippet_is_centred_on_the_first_term() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let line = format!("{} needle {}", "x".repeat(300), "y".repeat(300));
        let hits = search_body(&n, &[("a.md".to_string(), line)], "needle", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("needle"), "{}", hits[0].snippet);
        assert!(hits[0].snippet.chars().count() <= 121);
    }
}
