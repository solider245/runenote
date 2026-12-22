//! Filename filtering and full-text body search (pure functions).

use std::borrow::Cow;

use crate::vault::NoteMeta;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchHit {
    pub rel: String,
    pub title: String,
    pub line: usize,
    pub snippet: String,
}

/// Borrow `s` when the per-char lowercase mapping is exact, otherwise lowercase it.
/// `str::to_lowercase` is context-sensitive only for Greek capital sigma (final `ς`), so
/// text without `Σ` can be lowered lazily char by char with identical results.
fn lower_cow(s: &str) -> Cow<'_, str> {
    if s.contains('Σ') { Cow::Owned(s.to_lowercase()) } else { Cow::Borrowed(s) }
}

/// The query as the matchers consume it: trimmed, lowercased, whitespace-free. Built once
/// per call so scoring many candidates does not redo the work.
fn query_chars(query: &str) -> Vec<char> {
    let trimmed = query.trim();
    match lower_cow(trimmed) {
        Cow::Borrowed(s) => {
            s.chars().flat_map(char::to_lowercase).filter(|c| !c.is_whitespace()).collect()
        }
        Cow::Owned(s) => s.chars().filter(|c| !c.is_whitespace()).collect(),
    }
}

/// Subsequence match of `q` (already lowercased, whitespace-free) against `hay`, which must
/// yield the lowercased characters of the text in order. Returns the score or `None`.
///
/// This is the old `Vec<char>` algorithm without materialising either side: `hay` is
/// consumed lazily and the loop stops as soon as the last query char matches (nothing after
/// that point can change the score).
fn fuzzy_match<H: Iterator<Item = char>>(q: &[char], hay: H) -> Option<i64> {
    if q.is_empty() {
        return Some(0);
    }
    let mut qi = 0;
    let mut score = 0i64;
    let mut last: Option<usize> = None;
    let mut consecutive = 0i64;
    let mut prev: Option<char> = None;
    for (i, c) in hay.enumerate() {
        if c == q[qi] {
            let gap = last.map(|l| i.saturating_sub(l + 1)).unwrap_or(0) as i64;
            consecutive = if gap == 0 { consecutive + 1 } else { 0 };
            score += 10 + consecutive * 5 - gap.min(20);
            if last.is_none() || gap > 0 {
                if i == 0 || !prev.is_some_and(|p| p.is_alphanumeric()) {
                    score += 8;
                }
            }
            last = Some(i);
            qi += 1;
            if qi == q.len() {
                return Some(score);
            }
        }
        prev = Some(c);
    }
    None
}

/// Score `text` against an already-lowercased query. ASCII text (the common case for
/// paths and most titles) is matched byte-wise without allocating a lowercased copy;
/// non-ASCII text reuses `buf` instead of allocating a fresh `Vec<char>` per candidate.
fn fuzzy_score_chars(q: &[char], text: &str, buf: &mut Vec<char>) -> Option<i64> {
    if text.is_ascii() {
        // An ASCII haystack can only ever produce ASCII lowered chars.
        if q.iter().any(|c| !c.is_ascii()) {
            return None;
        }
        fuzzy_match(q, text.bytes().map(|b| b.to_ascii_lowercase() as char))
    } else {
        buf.clear();
        match lower_cow(text) {
            Cow::Borrowed(s) => buf.extend(s.chars().flat_map(char::to_lowercase)),
            Cow::Owned(s) => buf.extend(s.chars()),
        }
        fuzzy_match(q, buf.iter().copied())
    }
}

/// Subsequence fuzzy match score (higher is better); `None` when not a match.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i64> {
    let q = query_chars(query);
    let mut buf = Vec::new();
    fuzzy_score_chars(&q, text, &mut buf)
}

/// Filter notes by title/path fuzzy match, ranked best first. Equal scores break by
/// modification time (newest first), then by relative path. Empty query returns all notes.
pub fn filter_notes<'a>(notes: &'a [NoteMeta], query: &str) -> Vec<&'a NoteMeta> {
    if query.trim().is_empty() {
        return notes.iter().collect();
    }
    // Build the lowercase query once; the old code rebuilt it for every title and path.
    let q = query_chars(query);
    let mut buf = Vec::new();
    let mut scored: Vec<(i64, &NoteMeta)> = notes
        .iter()
        .filter_map(|n| {
            let s_title = fuzzy_score_chars(&q, &n.title, &mut buf);
            let s_rel = fuzzy_score_chars(&q, &n.rel, &mut buf);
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
pub(crate) fn query_terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(|t| t.to_lowercase()).filter(|t| !t.is_empty()).collect()
}

/// Boyer-Moore-Horspool shift table for a lowercase ASCII needle.
fn ascii_ci_skip(needle: &[u8]) -> [usize; 256] {
    let m = needle.len();
    let mut skip = [m; 256];
    for (i, &b) in needle.iter().enumerate().take(m.saturating_sub(1)) {
        skip[b.to_ascii_lowercase() as usize] = m - 1 - i;
    }
    skip
}

/// Case-insensitive ASCII substring search. `needle` must already be lowercase ASCII and
/// `skip` its [`ascii_ci_skip`] table. Skips ahead like Boyer-Moore-Horspool, so a rare
/// term costs far less than one comparison per byte of the line.
fn contains_ascii_ci(hay: &[u8], needle: &[u8], skip: &[usize; 256]) -> bool {
    let m = needle.len();
    if m == 0 {
        return true;
    }
    if m > hay.len() {
        return false;
    }
    let last = m - 1;
    let mut i = last;
    while i < hay.len() {
        let mut j = last;
        loop {
            if hay[i - (last - j)].to_ascii_lowercase() != needle[j] {
                break;
            }
            if j == 0 {
                return true;
            }
            j -= 1;
        }
        i += skip[hay[i].to_ascii_lowercase() as usize];
    }
    false
}

/// Case-insensitive substring search across note bodies. Multi-word queries require every
/// term to appear on the same line (AND). When that finds nothing, the query falls back to
/// OR matching: lines with any term are returned, ranked by how many terms they match, how
/// often, and whether the note title matches too (see [`search_body_any`]); a query that
/// does match under AND keeps exactly its old results. Bodies over
/// [`MAX_BODY_SEARCH_BYTES`] are skipped. Returns note/line/snippet hits, capped at
/// `max_hits` (clamped to `1..=MAX_HITS_LIMIT`).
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
    // Longest term first: every term must match anyway, but the longest one rejects a
    // line fastest, so most lines never get checked against the short terms.
    let mut match_terms: Vec<&str> = terms.iter().map(String::as_str).collect();
    match_terms.sort_by_key(|t| std::cmp::Reverse(t.len()));
    // ASCII terms get a Boyer-Moore-Horspool table; an ASCII line can only match when
    // every term is ASCII (lowercasing ASCII never produces non-ASCII).
    let ascii_matchers: Vec<(&str, [usize; 256])> = match_terms
        .iter()
        .copied()
        .filter(|t| t.is_ascii())
        .map(|t| (t, ascii_ci_skip(t.as_bytes())))
        .collect();
    let has_unicode_term = ascii_matchers.len() != match_terms.len();
    // Reused across lines so non-ASCII lines no longer allocate one String per line.
    let mut lower = String::new();
    let mut hits = Vec::new();
    'notes: for (rel, body) in bodies {
        let (rel, body) = (rel.as_ref(), body.as_ref());
        if !body_searchable(body.len()) {
            continue;
        }
        for (idx, line) in body.lines().enumerate() {
            let matched = if line.is_ascii() {
                // Lowercasing an ASCII line is 1:1, so a case-insensitive byte search is
                // exactly `line.to_lowercase().contains(term)` without the allocation.
                !has_unicode_term
                    && ascii_matchers
                        .iter()
                        .all(|(t, skip)| contains_ascii_ci(line.as_bytes(), t.as_bytes(), skip))
            } else {
                lower.clear();
                if line.contains('Σ') {
                    // Final sigma is context-sensitive in `str::to_lowercase`.
                    lower.push_str(&line.to_lowercase());
                } else {
                    for c in line.chars() {
                        if c.is_ascii() {
                            lower.push(c.to_ascii_lowercase());
                        } else {
                            lower.extend(c.to_lowercase());
                        }
                    }
                }
                match_terms.iter().all(|t| lower.contains(*t))
            };
            if !matched {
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
    // AND found nothing: retry with OR so a question whose terms live in different notes
    // still retrieves something. A single term is its own OR, so there is nothing to gain.
    if hits.is_empty() && terms.len() > 1 {
        return search_body_any(notes, bodies, &terms, max_hits);
    }
    hits
}

/// OR fallback for a multi-term body query whose AND pass found no line. Every line that
/// contains at least one term is a hit, weighted by how many distinct terms it matches,
/// how many occurrences it has, and a bonus when the note title contains query terms, so
/// the best candidate lines still come first. Capped at `max_hits` after ranking.
fn search_body_any<S, B>(notes: &[NoteMeta], bodies: &[(S, B)], terms: &[String], max_hits: usize) -> Vec<SearchHit>
where
    S: AsRef<str>,
    B: AsRef<str>,
{
    debug_assert!(!terms.is_empty());
    let mut titles: std::collections::HashMap<&str, &str> =
        std::collections::HashMap::with_capacity(notes.len());
    for n in notes {
        titles.entry(n.rel.as_str()).or_insert(n.title.as_str());
    }
    let mut lower = String::new();
    let mut scored: Vec<(i64, SearchHit)> = Vec::new();
    for (rel, body) in bodies {
        let (rel, body) = (rel.as_ref(), body.as_ref());
        if !body_searchable(body.len()) {
            continue;
        }
        let title_lower = titles.get(rel).map(|t| t.to_lowercase()).unwrap_or_default();
        let title_matched =
            terms.iter().filter(|t| title_lower.contains(t.as_str())).count() as i64;
        for (idx, line) in body.lines().enumerate() {
            lower.clear();
            if line.contains('Σ') {
                lower.push_str(&line.to_lowercase());
            } else {
                for c in line.chars() {
                    if c.is_ascii() {
                        lower.push(c.to_ascii_lowercase());
                    } else {
                        lower.extend(c.to_lowercase());
                    }
                }
            }
            let mut matched = 0i64;
            let mut occurrences = 0usize;
            let mut snippet_term: Option<&str> = None;
            for t in terms {
                let n = lower.matches(t.as_str()).count();
                if n > 0 {
                    matched += 1;
                    occurrences += n;
                    if snippet_term.is_none() {
                        snippet_term = Some(t);
                    }
                }
            }
            if matched == 0 {
                continue;
            }
            let score = matched * 100 + title_matched * 50 + occurrences.min(20) as i64;
            let title = titles
                .get(rel)
                .map(|t| (*t).to_string())
                .unwrap_or_else(|| NoteMeta::from_rel(rel).title);
            scored.push((
                score,
                SearchHit {
                    rel: rel.to_string(),
                    title,
                    line: idx + 1,
                    snippet: make_snippet(line, snippet_term.unwrap_or(&terms[0])),
                },
            ));
        }
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.rel.cmp(&b.1.rel))
            .then_with(|| a.1.line.cmp(&b.1.line))
    });
    scored.truncate(max_hits);
    scored.into_iter().map(|(_, hit)| hit).collect()
}

/// Clamp a snippet to ~120 chars, centred on the first query term so the match stays visible.
pub(crate) fn make_snippet(line: &str, term: &str) -> String {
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
    fn body_search_falls_back_to_any_term_when_and_has_no_hits() {
        let n = vec![NoteMeta::from_rel("a.md"), NoteMeta::from_rel("b.md")];
        let bodies = vec![
            ("a.md".to_string(), "alpha only\n".to_string()),
            ("b.md".to_string(), "beta only\n".to_string()),
        ];
        let hits = search_body(&n, &bodies, "alpha beta", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 2, "OR fallback returns both one-term lines: {hits:?}");
        let rels: Vec<&str> = hits.iter().map(|h| h.rel.as_str()).collect();
        assert_eq!(rels, vec!["a.md", "b.md"]);
    }

    #[test]
    fn body_search_keeps_and_semantics_when_a_line_matches_every_term() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let body = "alpha only\nalpha beta together\nbeta only\n".to_string();
        let hits = search_body(&n, &[("a.md".to_string(), body)], "alpha beta", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 1, "a successful AND pass must not widen to OR: {hits:?}");
        assert_eq!(hits[0].line, 2);
    }

    #[test]
    fn body_search_or_fallback_ranks_more_terms_and_title_matches_first() {
        let n = vec![
            NoteMeta::from_rel("alpha.md"),
            NoteMeta::from_rel("plain.md"),
            NoteMeta::from_rel("zzz.md"),
        ];
        let bodies = vec![
            ("alpha.md".to_string(), "alpha\n".to_string()),
            ("plain.md".to_string(), "alpha beta\n".to_string()),
            ("zzz.md".to_string(), "alpha\n".to_string()),
        ];
        // Three terms, none of the lines contains all of them -> AND misses, OR runs.
        let hits = search_body(&n, &bodies, "alpha beta gamma", DEFAULT_MAX_HITS);
        assert_eq!(hits.len(), 3, "{hits:?}");
        // Two matched terms beat a one-term line even when its title matches.
        assert_eq!(hits[0].rel, "plain.md");
        // Equal line content: the note whose title contains the term wins over one that doesn't.
        assert_eq!(hits[1].rel, "alpha.md");
        assert_eq!(hits[2].rel, "zzz.md");
    }

    #[test]
    fn body_search_or_fallback_respects_max_hits() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let body = "alpha\nbeta\nalpha beta\n".to_string();
        // No line has all three terms -> fallback; three lines match at least one term.
        let hits = search_body(&n, &[("a.md".to_string(), body)], "alpha beta gamma", 2);
        assert_eq!(hits.len(), 2);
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

    // ---- Differential tests: the optimised matchers must agree exactly with the old
    // implementations these tests keep verbatim as references. ----

    fn fuzzy_score_naive(query: &str, text: &str) -> Option<i64> {
        let q: Vec<char> =
            query.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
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

    fn filter_notes_naive<'a>(notes: &'a [NoteMeta], query: &str) -> Vec<&'a NoteMeta> {
        if query.trim().is_empty() {
            return notes.iter().collect();
        }
        let mut scored: Vec<(i64, &NoteMeta)> = notes
            .iter()
            .filter_map(|n| {
                let s_title = fuzzy_score_naive(query, &n.title);
                let s_rel = fuzzy_score_naive(query, &n.rel);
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

    fn search_body_naive(
        notes: &[NoteMeta],
        bodies: &[(String, String)],
        query: &str,
        max_hits: usize,
    ) -> Vec<SearchHit> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }
        let max_hits = max_hits.clamp(1, MAX_HITS_LIMIT);
        let mut titles: std::collections::HashMap<&str, &str> =
            std::collections::HashMap::with_capacity(notes.len());
        for n in notes {
            titles.entry(n.rel.as_str()).or_insert(n.title.as_str());
        }
        let mut hits = Vec::new();
        'notes: for (rel, body) in bodies {
            let (rel, body) = (rel.as_str(), body.as_str());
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

    const FUZZY_TEXTS: &[&str] = &[
        "",
        "hello world",
        "Hello World",
        "runeNote",
        "README.md",
        "src/search.rs",
        "欢迎",
        "使用说明",
        "文件夹/嵌套",
        "数据库 备份",
        "紫水晶 与 项目",
        "AI 数据库",
        "İstanbul",
        "ΣΟΦΟΣ",
        "ẞtraße",
        "STRASSE",
        "a-b-c",
        "a_b_c",
        "日本語のテキスト",
        "mixed 中文 and English",
        "😀 emoji",
        "İİİ",
        "K",
    ];

    const FUZZY_QUERIES: &[&str] = &[
        "",
        " ",
        "hy",
        "HY",
        "说明",
        "ai",
        "AI",
        "i",
        "İ",
        "i̇",
        "σ",
        "Σ",
        "ß",
        "ss",
        "a b",
        "  a   b  ",
        "nest",
        "qh",
        "数据库 备份",
        "zzz",
        "long-query-with-中文-and-english",
    ];

    #[test]
    fn fuzzy_score_matches_old_implementation_exactly() {
        for &text in FUZZY_TEXTS {
            for &query in FUZZY_QUERIES {
                assert_eq!(
                    fuzzy_score(query, text),
                    fuzzy_score_naive(query, text),
                    "query={query:?} text={text:?}"
                );
            }
        }
    }

    #[test]
    fn filter_notes_ranking_matches_old_implementation_exactly() {
        let notes: Vec<NoteMeta> = [
            "欢迎.md",
            "使用说明.md",
            "文件夹/嵌套.md",
            "src/search.rs",
            "README.md",
            "数据库/备份.md",
            "AI笔记.md",
            "İstanbul.md",
            "ΣΟΦΟΣ.md",
            "a-b-c.md",
        ]
        .iter()
        .enumerate()
        .map(|(i, rel)| NoteMeta::from_rel_mtime(rel, i as u128))
        .collect();
        for &q in FUZZY_QUERIES {
            let got: Vec<&str> = filter_notes(&notes, q).iter().map(|n| n.rel.as_str()).collect();
            let want: Vec<&str> =
                filter_notes_naive(&notes, q).iter().map(|n| n.rel.as_str()).collect();
            assert_eq!(got, want, "query={q:?}");
        }
    }

    fn body_corpus() -> (Vec<NoteMeta>, Vec<(String, String)>) {
        let notes = vec![
            NoteMeta::from_rel("欢迎.md"),
            NoteMeta::from_rel("使用说明.md"),
            NoteMeta::from_rel("文件夹/嵌套.md"),
        ];
        let bodies = vec![
            (
                "欢迎.md".to_string(),
                "# 欢迎\n\n这里提到 xyzzy 关键字。\n第二行 NEEDLE MixedCase\n\
                 İstanbul line\nΣΟΦΟΣ line\n"
                    .to_string(),
            ),
            (
                "使用说明.md".to_string(),
                "普通内容\nNEEDLE and 数据库\n备份 数据库\nneedle 数据库 备份 同线\n"
                    .to_string(),
            ),
            (
                "文件夹/嵌套.md".to_string(),
                "数据 库\n数据库 备份 同线\nno match here\n".to_string(),
            ),
            ("未登记.md".to_string(), "NEEDLE alone\n".to_string()),
        ];
        (notes, bodies)
    }

    #[test]
    fn body_search_matches_old_implementation_exactly() {
        let (notes, bodies) = body_corpus();
        let queries = [
            "needle", "NEEDLE", "Needle", "紫水晶", "数据库", "数据库 备份", "备份 数据库", "i",
            "İ", "i̇", "σ", "ΣΟΦΟΣ", "zzzz", "", "   ", "a b", "line", "混合 MixedCase",
        ];
        for q in queries {
            for max in [0usize, 1, 7, 100, 1000, usize::MAX] {
                let naive = search_body_naive(&notes, &bodies, q, max);
                let got = search_body(&notes, &bodies, q, max);
                // A multi-term query with no AND line now falls back to OR (v22); the old
                // implementation returned empty there, so only compare the AND path.
                if naive.is_empty() && q.split_whitespace().count() > 1 {
                    continue;
                }
                assert_eq!(got, naive, "query={q:?} max={max}");
            }
        }
    }

    #[test]
    fn ascii_ci_search_matches_lowercase_contains() {
        let needles = ["a", "ab", "aa", "needle", "zz", "abc"];
        let hays = [
            "",
            "a",
            "A",
            "aa",
            "AAAA",
            "aab",
            "xAbCx",
            "needle in a haystack",
            "NEEDLE",
            "abababab",
        ];
        for n in needles {
            let skip = ascii_ci_skip(n.as_bytes());
            for h in hays {
                assert_eq!(
                    contains_ascii_ci(h.as_bytes(), n.as_bytes(), &skip),
                    h.to_lowercase().contains(n),
                    "needle={n:?} hay={h:?}"
                );
            }
        }
    }

    #[test]
    fn body_search_case_and_unicode_semantics_are_locked() {
        let n = vec![NoteMeta::from_rel("a.md")];
        let body = "İstanbul\nΣΟΦΟΣ\n中文 Needle\n";
        // ASCII term matches through the ASCII fast path and through lowercase expansion.
        assert_eq!(search_body(&n, &[("a.md", body)], "NEEDLE", DEFAULT_MAX_HITS).len(), 1);
        assert_eq!(search_body(&n, &[("a.md", body)], "needle", DEFAULT_MAX_HITS).len(), 1);
        // 'İ' lowercases to "i\u{307}", so both "i" and "i̇" match that line.
        assert_eq!(search_body(&n, &[("a.md", body)], "i", DEFAULT_MAX_HITS).len(), 1);
        assert_eq!(search_body(&n, &[("a.md", body)], "i̇", DEFAULT_MAX_HITS).len(), 1);
        // Greek capital sigma lowercases to sigma.
        assert_eq!(search_body(&n, &[("a.md", body)], "σ", DEFAULT_MAX_HITS).len(), 1);
        // No hit, and a whitespace-only query stays empty.
        assert!(search_body(&n, &[("a.md", body)], "zzzz", DEFAULT_MAX_HITS).is_empty());
        assert!(search_body(&n, &[("a.md", body)], "   ", DEFAULT_MAX_HITS).is_empty());
    }
}
