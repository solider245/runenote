//! Pure link-graph logic: outgoing links, backlinks, unlinked mentions and
//! related-note merging.
//!
//! This module never touches the disk or the network and never mutates notes.
//! Callers pass a vault snapshot ([`NoteMeta`] list plus `(rel, body)` pairs,
//! usually straight from the body cache) and get plain data back.
//!
//! Build one [`LinkGraph`] per vault snapshot, cache it in the app state, and
//! query it per note with [`LinkGraph::links_for_current`]. Building indexes
//! every body once (O(total characters)); each per-note query afterwards is
//! O(links + mentions of that note) instead of rescanning every body.
//!
//! False-positive strategy for unlinked mentions (documented, tested):
//! - self mentions are skipped;
//! - a line that already contains an explicit link to the note is skipped;
//! - fenced code blocks and inline code spans are skipped;
//! - ASCII names only match at word boundaries (`Rust` does not match
//!   `Rustacean`), CJK names match as substrings (CJK has no word breaks);
//! - short names are ignored: CJK names need >= 2 chars, ASCII names >= 3;
//! - overlapping names on one line are deduped, keeping the longest match.
//! Common CJK titles can still be noisy; the caller can filter the returned
//! [`Mention`] list.

#![allow(dead_code)] // Wave 1 module: the integration lane consumes this API.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hasher};

/// Tiny non-cryptographic hasher for the character-transition maps in the trie.
/// SipHash (the std default) dominates the per-character cost on 8k-note vaults;
/// this FNV-ish mix is plenty for `char` keys and never sees untrusted input.
#[derive(Default)]
struct CharHasher(u64);

impl Hasher for CharHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = self.0;
        for &b in bytes {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        self.0 = h;
    }
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0 ^ u64::from(i)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
}

type CharMap<V> = HashMap<char, V, BuildHasherDefault<CharHasher>>;

use crate::vault::NoteMeta;

#[path = "links_cache.rs"]
pub mod links_cache;

/// Hard cap for unlinked mentions kept per note (UI safety).
pub const MAX_MENTIONS: usize = 50;
/// Hard cap for backlinks kept per note (UI safety).
pub const MAX_BACKLINKS: usize = 200;
/// Default number of related notes shown by the UI.
pub const DEFAULT_RELATED_LIMIT: usize = 10;
/// Hard cap accepted by [`related_candidates`] / [`LinkGraph::keyword_related`].
pub const MAX_RELATED: usize = 10;
/// Maximum characters in a snippet before it is truncated with `…`.
pub const SNIPPET_MAX_CHARS: usize = 160;
/// ASCII-only names shorter than this are ignored for unlinked mentions.
pub const MIN_ASCII_NAME_CHARS: usize = 3;
/// Names containing CJK only need this many characters.
pub const MIN_CJK_NAME_CHARS: usize = 2;

/// Where an outgoing link came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LinkKind {
    /// `[[target]]`, `[[target|alias]]` or `[[target#heading]]`.
    Wiki,
    /// Inline Markdown link `[text](relative/path.md)`.
    Markdown,
}

/// One outgoing link of a note, in first-occurrence order.
#[derive(
    Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub struct OutgoingLink {
    /// Target as written (wiki target without alias/anchor) or the normalized
    /// vault-relative path for Markdown links.
    pub target: String,
    /// Alias for wiki links, link text for Markdown links.
    pub display: String,
    pub kind: LinkKind,
    /// Known vault rel path, or `None` when the target is missing.
    pub resolved: Option<String>,
    /// 1-based line number of the first occurrence.
    pub line: usize,
}

impl OutgoingLink {
    /// True when the target does not match any known note. Missing targets are
    /// only reported, never created.
    pub fn is_missing(&self) -> bool {
        self.resolved.is_none()
    }
}

/// A note that links to the current note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backlink {
    /// Source note rel path.
    pub rel: String,
    /// Source note title (file stem).
    pub title: String,
    /// 1-based line of the first link to the current note.
    pub line: usize,
    /// Trimmed, character-safe excerpt of that line.
    pub snippet: String,
}

/// An unlinked mention of a note in another note's body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mention {
    /// Source note rel path.
    pub rel: String,
    /// Source note title (file stem).
    pub title: String,
    /// 1-based line of the mention.
    pub line: usize,
    /// Trimmed, character-safe excerpt of that line.
    pub snippet: String,
    /// The title/alias that matched (lowercased canonical name).
    pub matched: String,
}

/// Where a related-note candidate came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RelatedSource {
    /// Embedding similarity (computed by the integration layer).
    Semantic,
    /// Local keyword/link fallback.
    Keyword,
}

impl RelatedSource {
    pub fn label(self) -> &'static str {
        match self {
            RelatedSource::Semantic => "semantic",
            RelatedSource::Keyword => "keyword",
        }
    }
}

/// One related-note candidate. Higher `score` means more related.
#[derive(Clone, Debug, PartialEq)]
pub struct RelatedNote {
    pub rel: String,
    pub title: String,
    pub source: RelatedSource,
    pub score: f32,
}

impl RelatedNote {
    pub fn semantic(rel: impl Into<String>, title: impl Into<String>, score: f32) -> Self {
        Self {
            rel: rel.into(),
            title: title.into(),
            source: RelatedSource::Semantic,
            score,
        }
    }

    pub fn keyword(rel: impl Into<String>, title: impl Into<String>, score: f32) -> Self {
        Self {
            rel: rel.into(),
            title: title.into(),
            source: RelatedSource::Keyword,
            score,
        }
    }
}

/// The four link sections for one note (related notes are merged separately
/// because semantic scores come from the embedding layer).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CurrentLinks {
    pub rel: String,
    pub outgoing: Vec<OutgoingLink>,
    pub backlinks: Vec<Backlink>,
    pub unlinked_mentions: Vec<Mention>,
}

/// Indexed link graph for a whole vault snapshot.
///
/// Build once with [`LinkGraph::build`] (or [`build_link_graph`]) and reuse for
/// every note. Bodies are indexed in a single linear pass; queries clone only
/// the small per-note result lists.
#[derive(Clone, Debug, Default)]
pub struct LinkGraph {
    notes: Vec<NoteMeta>,
    aliases: Vec<Vec<String>>,
    outgoing: Vec<Vec<OutgoingLink>>,
    backlinks: Vec<Vec<Backlink>>,
    mentions: Vec<Vec<Mention>>,
    /// Lowercased rel path without `.md` -> note index.
    by_rel: HashMap<String, usize>,
    /// Lowercased title -> note index (first note wins on duplicate titles).
    by_title: HashMap<String, usize>,
}

/// Convenience wrapper around [`LinkGraph::build`].
pub fn build_link_graph(notes: &[NoteMeta], bodies: &[(String, String)]) -> LinkGraph {
    LinkGraph::build(notes, bodies)
}

/// Per-note indexing context: normalized notes, aliases, resolver maps and the
/// mention automaton. Shared by the full build and the incremental cache
/// (`links::links_cache`) so both produce byte-identical results.
struct ScanContext {
    metas: Vec<NoteMeta>,
    aliases: Vec<Vec<String>>,
    by_rel: HashMap<String, usize>,
    by_title: HashMap<String, usize>,
    trie: NameTrie,
}

/// One note's contribution to the graph, before the global backlink/mention
/// merge (cross-note dedupe and caps happen in [`assemble`]).
struct NoteScan {
    idx: usize,
    rel: String,
    title: String,
    aliases: Vec<String>,
    outgoing: Vec<OutgoingLink>,
    /// `(target index, line, snippet)` in first-occurrence order.
    backlinks: Vec<(usize, usize, String)>,
    /// `(target index, line, snippet, matched name)`.
    mentions: Vec<(usize, usize, String, String)>,
}

impl ScanContext {
    /// Normalize notes and bodies exactly like the full build always did:
    /// notes deduped by lowercase rel (first wins), bodies deduped (first wins),
    /// body-only rels become synthetic notes, and the indexing order is sorted
    /// by rel path (deterministic mention caps).
    fn prepare(notes: &[NoteMeta], bodies: &[(String, String)]) -> (Self, Vec<(usize, usize)>) {
        let mut metas: Vec<NoteMeta> = Vec::new();
        let mut by_rel_lower: HashMap<String, usize> = HashMap::new();
        for note in notes {
            let key = note.rel.to_lowercase();
            if !by_rel_lower.contains_key(&key) {
                by_rel_lower.insert(key, metas.len());
                metas.push(note.clone());
            }
        }

        let mut ordered: Vec<(usize, usize)> = Vec::new();
        let mut seen_bodies: HashSet<String> = HashSet::new();
        for (body_idx, (rel, _)) in bodies.iter().enumerate() {
            let key = rel.to_lowercase();
            if !seen_bodies.insert(key.clone()) {
                continue;
            }
            let idx = match by_rel_lower.get(&key) {
                Some(&idx) => idx,
                None => {
                    let idx = metas.len();
                    by_rel_lower.insert(key, idx);
                    metas.push(NoteMeta::from_rel(rel));
                    idx
                }
            };
            ordered.push((idx, body_idx));
        }
        ordered.sort_by(|a, b| metas[a.0].rel.cmp(&metas[b.0].rel));

        // Frontmatter aliases per note (first body entry wins). The prefix is
        // only borrowed: indexing must not copy each body twice.
        let mut aliases: Vec<Vec<String>> = vec![Vec::new(); metas.len()];
        for &(idx, body_idx) in &ordered {
            let body = &bodies[body_idx].1;
            let fm_len = frontmatter_len(body);
            aliases[idx] = parse_aliases_prefix(&body[..fm_len]);
        }

        (Self::from_parts(metas, aliases), ordered)
    }

    /// Resolver maps + mention automaton for an already-normalized note list.
    fn from_parts(metas: Vec<NoteMeta>, aliases: Vec<Vec<String>>) -> Self {
        let mut by_rel: HashMap<String, usize> = HashMap::new();
        let mut by_title: HashMap<String, usize> = HashMap::new();
        for (idx, note) in metas.iter().enumerate() {
            let rel_key = note
                .rel
                .strip_suffix(".md")
                .unwrap_or(&note.rel)
                .to_lowercase();
            by_rel.entry(rel_key).or_insert(idx);
            by_title.entry(note.title.to_lowercase()).or_insert(idx);
        }

        let mut trie = NameTrie::default();
        for (idx, note) in metas.iter().enumerate() {
            let mut seen: HashSet<String> = HashSet::new();
            for name in std::iter::once(&note.title).chain(aliases[idx].iter()) {
                let name = name.trim();
                if !name_meets_threshold(name) {
                    continue;
                }
                let lower = name.to_lowercase();
                if seen.insert(lower.clone()) {
                    trie.insert(&lower, idx);
                }
            }
        }
        trie.finish();

        Self {
            metas,
            aliases,
            by_rel,
            by_title,
            trie,
        }
    }

    fn resolve_target(&self, target: &str) -> Option<usize> {
        resolve_in(&self.by_rel, &self.by_title, target)
    }

    /// Index one note. Mentions are emitted uncapped: the global per-target cap
    /// is applied later by [`assemble`] in source order, which yields exactly
    /// the same survivors as capping during the scan.
    fn scan(&self, src: usize, body: &str) -> NoteScan {
        let src_rel = self.metas[src].rel.clone();
        let src_title = self.metas[src].title.clone();
        let mut outgoing: Vec<OutgoingLink> = Vec::new();
        let mut backlinks: Vec<(usize, usize, String)> = Vec::new();
        let mut mentions: Vec<(usize, usize, String, String)> = Vec::new();
        let mut outgoing_seen: HashSet<String> = HashSet::new();
        let mut backlink_seen: HashSet<usize> = HashSet::new();
        let fm_len = frontmatter_len(body);
        let frontmatter_lines = body[..fm_len].lines().count();
        let mut fence: Option<&str> = None;
        // Reused across every line to avoid millions of tiny HashMap allocations.
        let mut line_mentions: HashMap<usize, (usize, usize, usize)> = HashMap::new();

        // Skip the frontmatter by slicing, not by copying it out first.
        for (line_idx, line) in body[fm_len..].lines().enumerate() {
            let line_no = frontmatter_lines + line_idx + 1;
            let trimmed = line.trim_start();
            if let Some(marker) = fence {
                if trimmed.starts_with(marker) {
                    fence = None;
                }
                continue;
            }
            if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                fence = Some(if trimmed.starts_with("```") {
                    "```"
                } else {
                    "~~~"
                });
                continue;
            }
            let mut line_targets: Option<HashSet<usize>> = None;

            // Most lines contain no links at all: skip all parser/vec work.
            if line.contains("[[") || line.contains("](") {
                for parsed in parse_links_in_line(line, &src_rel) {
                    let resolved_idx = self.resolve_target(&parsed.target);
                    let resolved_rel = resolved_idx.map(|idx| self.metas[idx].rel.clone());
                    let key = match &resolved_rel {
                        Some(rel) => format!("r:{}", rel.to_lowercase()),
                        None => format!("m:{}", parsed.target.to_lowercase()),
                    };
                    if outgoing_seen.insert(key) {
                        outgoing.push(OutgoingLink {
                            target: parsed.target,
                            display: parsed.display,
                            kind: parsed.kind,
                            resolved: resolved_rel,
                            line: line_no,
                        });
                    }
                    if let Some(idx) = resolved_idx {
                        line_targets.get_or_insert_with(HashSet::new).insert(idx);
                        if idx != src && backlink_seen.insert(idx) {
                            backlinks.push((idx, line_no, snippet(line, SNIPPET_MAX_CHARS)));
                        }
                    }
                }
            }

            // Unlinked mentions: one trie walk per line, then filter.
            // Borrow the line unless it actually contains uppercase characters,
            // so the common no-allocation path avoids a String per line.
            let needs_lower = if line.is_ascii() {
                line.bytes().any(|b| b.is_ascii_uppercase())
            } else {
                line.chars().any(char::is_uppercase)
            };
            let lower: Cow<'_, str> = if needs_lower {
                Cow::Owned(line.to_lowercase())
            } else {
                Cow::Borrowed(line)
            };
            line_mentions.clear();
            self.trie.matches_in_line(&lower, &mut line_mentions);
            if !line_mentions.is_empty() {
                // Inline-code spans are computed once per line (only when the
                // line actually has a backtick) instead of rescanning the line
                // prefix for every match.
                let code_ranges = if lower.contains('`') {
                    inline_code_ranges(&lower)
                } else {
                    Vec::new()
                };
                // HashMap iteration order is random; sort so the emitted order
                // (and therefore the cap survivors) is reproducible across runs.
                let mut hits: Vec<(usize, (usize, usize, usize))> =
                    line_mentions.drain().collect();
                hits.sort_unstable_by_key(|(target, _)| *target);
                for (idx, (start, _, name_idx)) in hits {
                    if idx == src
                        || line_targets
                            .as_ref()
                            .is_some_and(|targets| targets.contains(&idx))
                    {
                        continue;
                    }
                    if !code_ranges.is_empty()
                        && code_ranges
                            .iter()
                            .any(|&(open, close)| start >= open && start < close)
                    {
                        continue;
                    }
                    mentions.push((
                        idx,
                        line_no,
                        snippet(line, SNIPPET_MAX_CHARS),
                        self.trie.name(name_idx).to_string(),
                    ));
                }
            }
        }

        NoteScan {
            idx: src,
            rel: src_rel,
            title: src_title,
            aliases: self.aliases[src].clone(),
            outgoing,
            backlinks,
            mentions,
        }
    }
}

/// Merge per-note scans into the final graph: outgoing lists concatenate,
/// backlinks dedupe per `(target, source)` and mentions honour the per-target
/// cap in source order, then both are sorted and truncated (the historical
/// full-build behaviour).
fn assemble(ctx: &ScanContext, scans: Vec<NoteScan>) -> LinkGraph {
    let note_count = ctx.metas.len();
    let mut graph = LinkGraph {
        notes: ctx.metas.clone(),
        aliases: ctx.aliases.clone(),
        outgoing: vec![Vec::new(); note_count],
        backlinks: vec![Vec::new(); note_count],
        mentions: vec![Vec::new(); note_count],
        by_rel: ctx.by_rel.clone(),
        by_title: ctx.by_title.clone(),
    };

    let mut backlink_seen: HashSet<(usize, usize)> = HashSet::new();
    let mut mention_counts: Vec<usize> = vec![0; note_count];
    for scan in scans {
        let src = scan.idx;
        graph.outgoing[src].extend(scan.outgoing);
        for (target, line, snippet) in scan.backlinks {
            if backlink_seen.insert((target, src)) {
                graph.backlinks[target].push(Backlink {
                    rel: scan.rel.clone(),
                    title: scan.title.clone(),
                    line,
                    snippet,
                });
            }
        }
        for (target, line, snippet, matched) in scan.mentions {
            if mention_counts[target] >= MAX_MENTIONS {
                continue;
            }
            mention_counts[target] += 1;
            graph.mentions[target].push(Mention {
                rel: scan.rel.clone(),
                title: scan.title.clone(),
                line,
                snippet,
                matched,
            });
        }
    }

    for list in &mut graph.backlinks {
        list.sort_by(|a, b| a.rel.cmp(&b.rel).then(a.line.cmp(&b.line)));
        list.truncate(MAX_BACKLINKS);
    }
    for list in &mut graph.mentions {
        list.sort_by(|a, b| {
            a.rel
                .cmp(&b.rel)
                .then(a.line.cmp(&b.line))
                .then(a.matched.cmp(&b.matched))
        });
        list.truncate(MAX_MENTIONS);
    }
    graph
}

impl LinkGraph {
    /// Index `notes` and their bodies. Body entries are deduped by rel path
    /// (first wins) and body-only rels are added as synthetic notes, so the
    /// graph is still usable when the notes list is partial.
    pub fn build(notes: &[NoteMeta], bodies: &[(String, String)]) -> Self {
        let (ctx, ordered) = ScanContext::prepare(notes, bodies);
        let scans: Vec<NoteScan> = ordered
            .iter()
            .map(|&(idx, body_idx)| ctx.scan(idx, &bodies[body_idx].1))
            .collect();
        assemble(&ctx, scans)
    }

    pub fn len(&self) -> usize {
        self.notes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    pub fn notes(&self) -> &[NoteMeta] {
        &self.notes
    }

    pub fn note(&self, rel: &str) -> Option<&NoteMeta> {
        self.index_of(rel).map(|idx| &self.notes[idx])
    }

    /// Frontmatter aliases discovered for a note (empty when unknown).
    pub fn aliases_for(&self, rel: &str) -> &[String] {
        self.index_of(rel)
            .map(|idx| self.aliases[idx].as_slice())
            .unwrap_or(&[])
    }

    /// Outgoing links of a note in first-occurrence order.
    pub fn outgoing_links(&self, rel: &str) -> &[OutgoingLink] {
        self.index_of(rel)
            .map(|idx| self.outgoing[idx].as_slice())
            .unwrap_or(&[])
    }

    /// Notes linking to `rel` (one entry per source note, sorted by rel path).
    pub fn backlinks_for(&self, rel: &str) -> &[Backlink] {
        self.index_of(rel)
            .map(|idx| self.backlinks[idx].as_slice())
            .unwrap_or(&[])
    }

    /// Unlinked mentions of `rel` (capped at [`MAX_MENTIONS`], sorted by rel/line).
    pub fn unlinked_mentions_for(&self, rel: &str) -> &[Mention] {
        self.index_of(rel)
            .map(|idx| self.mentions[idx].as_slice())
            .unwrap_or(&[])
    }

    /// All three computed sections for one note, ready for the links panel.
    pub fn links_for_current(&self, current_rel: &str) -> CurrentLinks {
        match self.index_of(current_rel) {
            Some(idx) => CurrentLinks {
                rel: self.notes[idx].rel.clone(),
                outgoing: self.outgoing[idx].clone(),
                backlinks: self.backlinks[idx].clone(),
                unlinked_mentions: self.mentions[idx].clone(),
            },
            None => CurrentLinks {
                rel: current_rel.to_string(),
                ..CurrentLinks::default()
            },
        }
    }

    /// Local keyword fallback for related notes: notes sharing outgoing
    /// targets with the current note and notes linking to the current note.
    /// Explicit neighbours are not repeated here; they already have their own
    /// outgoing/backlink sections.
    pub fn keyword_related(&self, current_rel: &str, limit: usize) -> Vec<RelatedNote> {
        let Some(current) = self.index_of(current_rel) else {
            return Vec::new();
        };
        if limit == 0 {
            return Vec::new();
        }
        let current_targets: HashSet<&str> = self.outgoing[current]
            .iter()
            .filter_map(|link| link.resolved.as_deref())
            .collect();
        let incoming: HashSet<&str> = self.backlinks[current]
            .iter()
            .map(|backlink| backlink.rel.as_str())
            .collect();

        let mut scored: Vec<(usize, f32)> = Vec::new();
        for idx in 0..self.notes.len() {
            if idx == current {
                continue;
            }
            let shared = self.outgoing[idx]
                .iter()
                .filter(|link| {
                    link.resolved
                        .as_deref()
                        .is_some_and(|target| current_targets.contains(target))
                })
                .count();
            let mut score = shared as f32;
            if incoming.contains(self.notes[idx].rel.as_str()) {
                score += 1.5;
            }
            if score > 0.0 {
                scored.push((idx, score));
            }
        }
        scored.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| self.notes[a.0].rel.cmp(&self.notes[b.0].rel))
        });
        scored.truncate(limit.min(MAX_RELATED));
        scored
            .into_iter()
            .map(|(idx, score)| {
                RelatedNote::keyword(
                    self.notes[idx].rel.clone(),
                    self.notes[idx].title.clone(),
                    score,
                )
            })
            .collect()
    }

    /// Merge semantic candidates with the local keyword fallback for one note.
    pub fn related_for_current(
        &self,
        current_rel: &str,
        semantic: &[RelatedNote],
        limit: usize,
    ) -> Vec<RelatedNote> {
        let fallback = self.keyword_related(current_rel, MAX_RELATED);
        related_candidates(semantic, &fallback, current_rel, limit)
    }

    fn index_of(&self, rel: &str) -> Option<usize> {
        let rel = rel.trim().replace('\\', "/");
        let key = rel.strip_suffix(".md").unwrap_or(&rel).to_lowercase();
        self.by_rel.get(&key).copied()
    }

    fn resolve_target(&self, target: &str) -> Option<usize> {
        resolve_in(&self.by_rel, &self.by_title, target)
    }
}

/// Shared target resolution: vault-relative path first, then note title.
fn resolve_in(
    by_rel: &HashMap<String, usize>,
    by_title: &HashMap<String, usize>,
    target: &str,
) -> Option<usize> {
    let target = target.trim().trim_start_matches("./");
    if target.is_empty() {
        return None;
    }
    let lower = target.to_lowercase();
    let key = lower.strip_suffix(".md").unwrap_or(&lower);
    by_rel.get(key).or_else(|| by_title.get(key)).copied()
}

/// Merge semantic and keyword related-note candidates.
///
/// Dedupes by rel path (case-insensitive), prefers a semantic entry over a
/// keyword one for the same note, drops `exclude_rel`, then sorts semantic
/// before keyword, higher score first, rel path as the deterministic tie-break.
/// `limit` is clamped to [`MAX_RELATED`]; `limit == 0` returns nothing.
pub fn related_candidates(
    query_related: &[RelatedNote],
    keyword_fallback: &[RelatedNote],
    exclude_rel: &str,
    limit: usize,
) -> Vec<RelatedNote> {
    if limit == 0 {
        return Vec::new();
    }
    let exclude = exclude_rel.trim().to_lowercase();
    let mut best: HashMap<String, RelatedNote> = HashMap::new();
    for item in query_related.iter().chain(keyword_fallback.iter()) {
        if item.rel.trim().is_empty() {
            continue;
        }
        let key = item.rel.to_lowercase();
        if !exclude.is_empty() && key == exclude {
            continue;
        }
        match best.get_mut(&key) {
            None => {
                best.insert(key, item.clone());
            }
            Some(previous) => {
                let replace = item.source < previous.source
                    || (item.source == previous.source
                        && item.score.total_cmp(&previous.score) == Ordering::Greater);
                if replace {
                    *previous = item.clone();
                }
            }
        }
    }
    let mut out: Vec<RelatedNote> = best.into_values().collect();
    out.sort_by(|a, b| {
        a.source
            .cmp(&b.source)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| a.rel.cmp(&b.rel))
    });
    out.truncate(limit.min(MAX_RELATED));
    out
}

/// Byte length of a leading `---` frontmatter block (delimiters included),
/// `0` when there is none or it is unterminated.
///
/// Borrowing twin of [`crate::vault::split_frontmatter`]: returns exactly the
/// length of the prefix that function would return as an owned `String`, so
/// callers can slice the content instead of copying it.
fn frontmatter_len(content: &str) -> usize {
    let bytes = content.as_bytes();
    if !(bytes.starts_with(b"---\n") || bytes.starts_with(b"---\r\n")) {
        return 0;
    }
    let first_nl = content.find('\n').unwrap();
    let mut pos = first_nl + 1;
    while pos <= bytes.len() {
        let line_end = content[pos..]
            .find('\n')
            .map(|i| pos + i)
            .unwrap_or(bytes.len());
        let mut line = &content[pos..line_end];
        if line.ends_with('\r') {
            line = &line[..line.len() - 1];
        }
        if line == "---" {
            return if line_end < bytes.len() { line_end + 1 } else { line_end };
        }
        if line_end >= bytes.len() {
            break;
        }
        pos = line_end + 1;
    }
    0
}

/// Extract `aliases` (or `alias`) from a note's YAML frontmatter.
///
/// Tolerant by design: supports block lists, inline lists (`[A, B]`) and plain
/// strings, quoted values, comma separators and CRLF. Malformed or missing
/// frontmatter simply yields an empty list; this function never panics.
pub fn parse_aliases(content: &str) -> Vec<String> {
    let len = frontmatter_len(content);
    parse_aliases_prefix(&content[..len])
}

/// Alias extraction over an already isolated frontmatter prefix.
fn parse_aliases_prefix(frontmatter: &str) -> Vec<String> {
    if frontmatter.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let mut collecting = false;
    for raw in frontmatter.lines() {
        let line = raw.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed.starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let list_item = trimmed.starts_with('-');
        if collecting && (indented || list_item) {
            push_aliases(&mut out, trimmed.trim_start_matches('-').trim());
            continue;
        }
        collecting = false;
        if indented {
            continue;
        }
        let Some((key, value)) = trimmed.split_once(':') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        if key == "aliases" || key == "alias" {
            collecting = true;
            push_aliases(&mut out, value.trim());
        }
    }
    out
}

fn push_aliases(out: &mut Vec<String>, raw: &str) {
    let raw = raw.trim();
    if raw.is_empty() || matches!(raw, "|" | ">" | "|-" | ">-" | "|+" | ">+") {
        return;
    }
    let raw = strip_yaml_comment(raw);
    let raw = raw.trim();
    if let Some(inner) = raw.strip_prefix('[') {
        let inner = inner.strip_suffix(']').unwrap_or(inner);
        for part in split_alias_list(inner) {
            push_alias(out, part);
        }
    } else if raw.contains(',') {
        // Tolerant: a plain string with commas is treated as a list.
        for part in split_alias_list(raw) {
            push_alias(out, part);
        }
    } else {
        push_alias(out, raw);
    }
}

fn split_alias_list(raw: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut quote: Option<char> = None;
    for (idx, ch) in raw.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch == ',' => {
                out.push(&raw[start..idx]);
                start = idx + 1;
            }
            None => {}
        }
    }
    out.push(&raw[start..]);
    out
}

fn strip_yaml_comment(raw: &str) -> &str {
    let mut quote: Option<char> = None;
    let bytes = raw.as_bytes();
    for (idx, ch) in raw.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '\'' || ch == '"' => quote = Some(ch),
            None if ch == '#' && (idx == 0 || bytes[idx - 1].is_ascii_whitespace()) => {
                return raw[..idx].trim_end();
            }
            None => {}
        }
    }
    raw
}

fn push_alias(out: &mut Vec<String>, raw: &str) {
    let value = raw.trim();
    let value = if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        &value[1..value.len() - 1]
    } else {
        value
    };
    let value = value.trim();
    if value.is_empty() || value == "~" || value.eq_ignore_ascii_case("null") {
        return;
    }
    if !out
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(value))
    {
        out.push(value.to_string());
    }
}

/// A parsed link from one line, before resolution.
struct ParsedLink {
    target: String,
    display: String,
    kind: LinkKind,
}

fn parse_links_in_line(line: &str, source_rel: &str) -> Vec<ParsedLink> {
    let mut out = Vec::new();

    // Wikilinks: [[target]], [[target|alias]], [[target#heading|alias]].
    let mut rest = 0;
    while let Some(open) = line[rest..].find("[[") {
        let open = rest + open;
        let after = &line[open + 2..];
        let Some(close) = after.find("]]") else { break };
        rest = open + 2 + close + 2;
        if in_inline_code(line, open) {
            continue;
        }
        let raw = &after[..close];
        let (left, alias) = match raw.split_once('|') {
            Some((left, alias)) => (left, Some(alias)),
            None => (raw, None),
        };
        let target = left.split('#').next().unwrap_or("").trim();
        if target.is_empty() {
            continue;
        }
        let display = alias
            .map(str::trim)
            .filter(|alias| !alias.is_empty())
            .unwrap_or(target)
            .to_string();
        out.push(ParsedLink {
            target: target.to_string(),
            display,
            kind: LinkKind::Wiki,
        });
    }

    // Inline Markdown links pointing at local `.md` files.
    for (open, text, destination) in parse_markdown_links(line) {
        if in_inline_code(line, open) {
            continue;
        }
        let target = normalize_rel(source_rel, &destination).unwrap_or_else(|| destination.clone());
        out.push(ParsedLink {
            target,
            display: text,
            kind: LinkKind::Markdown,
        });
    }
    out
}

/// Find inline Markdown links `[text](dest)` with a local `.md` destination.
/// Returns `(opening_bracket_byte, text, decoded_destination)`.
fn parse_markdown_links(line: &str) -> Vec<(usize, String, String)> {
    let mut out = Vec::new();
    let mut rest = 0;
    while let Some(found) = line[rest..].find("](") {
        let close = rest + found;
        rest = close + 2;
        let Some(open) = line[..close].rfind('[') else {
            continue;
        };
        if open > 0 && line.as_bytes()[open - 1] == b'!' {
            continue; // image, not a note link
        }
        let after = line[close + 2..].trim_start();
        let destination = if let Some(stripped) = after.strip_prefix('<') {
            let Some(end) = stripped.find('>') else {
                continue;
            };
            &stripped[..end]
        } else {
            let end = after
                .find(|ch: char| ch.is_whitespace() || ch == ')')
                .unwrap_or(after.len());
            &after[..end]
        };
        let destination = destination.trim();
        if destination.is_empty() {
            continue;
        }
        let path = destination.split('#').next().unwrap_or(destination);
        let path = path.split('?').next().unwrap_or(path);
        let decoded = percent_decode(path);
        if !decoded.to_ascii_lowercase().ends_with(".md") || !is_local_md_path(&decoded) {
            continue;
        }
        out.push((open, line[open + 1..close].to_string(), decoded));
    }
    out
}

fn is_local_md_path(path: &str) -> bool {
    let path = path.trim();
    if path.is_empty() || path.starts_with('/') || path.starts_with('\\') || path.starts_with('#') {
        return false;
    }
    if path.contains("://") {
        return false;
    }
    // Reject URL schemes and Windows drive letters (`mailto:`, `C:`).
    if let Some(colon) = path.find(':')
        && !path[..colon].contains('/')
    {
        return false;
    }
    true
}

/// Join `dest` onto the directory of `source_rel` and normalize `.` / `..`.
/// Returns `None` when the path escapes the vault root.
fn normalize_rel(source_rel: &str, dest: &str) -> Option<String> {
    let dest = dest.replace('\\', "/");
    let dest = dest.trim();
    if dest.is_empty() {
        return None;
    }
    let dir = source_rel
        .rsplit_once('/')
        .map(|(dir, _)| dir)
        .unwrap_or("");
    let combined = if dir.is_empty() {
        dest.to_string()
    } else {
        format!("{dir}/{dest}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in combined.split('/') {
        match part {
            "" | "." => continue,
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' && idx + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_value(bytes[idx + 1]), hex_value(bytes[idx + 2]))
            {
                out.push(high * 16 + low);
                idx += 3;
                continue;
            }
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn snippet(line: &str, max_chars: usize) -> String {
    let trimmed = line.trim();
    if max_chars == 0 {
        return String::new();
    }
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn in_inline_code(line: &str, byte_idx: usize) -> bool {
    let mut backticks = 0usize;
    let mut escaped = false;
    for ch in line[..byte_idx].chars() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '`' => backticks += 1,
            _ => {}
        }
    }
    backticks % 2 == 1
}

/// Byte ranges inside inline-code spans (between pairs of unescaped backticks),
/// matching [`in_inline_code`]'s odd-backtick parity rule.
fn inline_code_ranges(line: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut open: Option<usize> = None;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '`' => match open {
                Some(start) => {
                    out.push((start, idx));
                    open = None;
                }
                None => open = Some(idx),
            },
            _ => {}
        }
    }
    if let Some(start) = open {
        out.push((start, line.len()));
    }
    out
}

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn boundary_ok(haystack: &str, start: usize, end: usize, needle: &str) -> bool {
    if needle
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
        && haystack[..start]
            .chars()
            .next_back()
            .is_some_and(is_word_char)
    {
        return false;
    }
    if needle
        .chars()
        .last()
        .is_some_and(|ch| ch.is_ascii_alphanumeric())
        && haystack[end..].chars().next().is_some_and(is_word_char)
    {
        return false;
    }
    true
}

fn is_cjk(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
    )
}

fn name_meets_threshold(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    let chars = name.chars().count();
    if name.chars().any(is_cjk) {
        chars >= MIN_CJK_NAME_CHARS
    } else {
        chars >= MIN_ASCII_NAME_CHARS
    }
}

struct TrieNode {
    /// Fast hash transitions; linear scan here degenerated badly on large vaults.
    children: CharMap<usize>,
    /// Aho–Corasick failure link (longest proper suffix that is a trie prefix).
    fail: usize,
    /// Nearest failure-state ancestor that has terminals (0 when none).
    out_link: usize,
    /// Indices into [`NameTrie::names`] whose name ends at this node.
    terminals: Vec<usize>,
}

impl Default for TrieNode {
    fn default() -> Self {
        Self {
            children: CharMap::default(),
            fail: 0,
            out_link: 0,
            terminals: Vec::new(),
        }
    }
}

/// Aho–Corasick automaton of lowercased mention names: one linear pass per line
/// (amortized O(line length + matches)) regardless of how many notes exist.
struct NameTrie {
    nodes: Vec<TrieNode>,
    /// `(lowercased name, note index)`.
    names: Vec<(String, usize)>,
}

impl Default for NameTrie {
    fn default() -> Self {
        Self {
            nodes: vec![TrieNode::default()],
            names: Vec::new(),
        }
    }
}

impl NameTrie {
    fn insert(&mut self, name: &str, note: usize) {
        let mut node = 0;
        for ch in name.chars() {
            let existing = self.nodes[node].children.get(&ch).copied();
            node = match existing {
                Some(next) => next,
                None => {
                    let next = self.nodes.len();
                    self.nodes.push(TrieNode::default());
                    self.nodes[node].children.insert(ch, next);
                    next
                }
            };
        }
        let name_idx = self.names.len();
        self.names.push((name.to_string(), note));
        self.nodes[node].terminals.push(name_idx);
    }

    fn name(&self, idx: usize) -> &str {
        &self.names[idx].0
    }

    /// Build failure links and output links (BFS).
    fn finish(&mut self) {
        let mut queue: VecDeque<usize> = VecDeque::new();
        let root_children: Vec<usize> = self.nodes[0].children.values().copied().collect();
        for child in root_children {
            self.nodes[child].fail = 0;
            self.nodes[child].out_link = 0;
            queue.push_back(child);
        }
        while let Some(v) = queue.pop_front() {
            let children: Vec<(char, usize)> = self.nodes[v]
                .children
                .iter()
                .map(|(&ch, &node)| (ch, node))
                .collect();
            for (ch, u) in children {
                let mut f = self.nodes[v].fail;
                while f != 0 && !self.nodes[f].children.contains_key(&ch) {
                    f = self.nodes[f].fail;
                }
                let fail = self.nodes[f].children.get(&ch).copied().unwrap_or(0);
                self.nodes[u].fail = fail;
                self.nodes[u].out_link = if !self.nodes[fail].terminals.is_empty() {
                    fail
                } else {
                    self.nodes[fail].out_link
                };
                queue.push_back(u);
            }
        }
    }

    /// Collect the longest match per note on one lowercased line:
    /// note index -> `(start byte, match length, name index)`.
    fn matches_in_line(&self, line: &str, out: &mut HashMap<usize, (usize, usize, usize)>) {
        let mut state = 0usize;
        for (idx, ch) in line.char_indices() {
            while state != 0 && !self.nodes[state].children.contains_key(&ch) {
                state = self.nodes[state].fail;
            }
            state = self.nodes[state].children.get(&ch).copied().unwrap_or(0);
            let end = idx + ch.len_utf8();
            let mut matched = if self.nodes[state].terminals.is_empty() {
                self.nodes[state].out_link
            } else {
                state
            };
            while matched != 0 {
                for &name_idx in &self.nodes[matched].terminals {
                    let (needle, note) = &self.names[name_idx];
                    let start = end - needle.len();
                    if !boundary_ok(line, start, end, needle) {
                        continue;
                    }
                    let len = end - start;
                    let entry = out.entry(*note).or_insert((start, len, name_idx));
                    if len > entry.1 {
                        *entry = (start, len, name_idx);
                    }
                }
                matched = self.nodes[matched].out_link;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(rel: &str) -> NoteMeta {
        NoteMeta::from_rel(rel)
    }

    fn body(rel: &str, text: &str) -> (String, String) {
        (rel.to_string(), text.to_string())
    }

    fn graph(notes: &[&str], bodies: &[(&str, &str)]) -> LinkGraph {
        let notes: Vec<NoteMeta> = notes.iter().map(|rel| meta(rel)).collect();
        let bodies: Vec<(String, String)> =
            bodies.iter().map(|(rel, text)| body(rel, text)).collect();
        LinkGraph::build(&notes, &bodies)
    }

    #[test]
    fn outgoing_parses_wikilinks_aliases_missing_and_dedupes() {
        let g = graph(
            &["Alpha.md", "Folder/Beta.md"],
            &[(
                "Current.md",
                "[[Alpha]]\n[[Alpha|alias again]]\n[[Missing Note]]\n[[#local heading]]\n[[Folder/Beta#Part|B]]\n",
            )],
        );
        let out = g.outgoing_links("Current.md");
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].target, "Alpha");
        assert_eq!(out[0].display, "Alpha");
        assert_eq!(out[0].kind, LinkKind::Wiki);
        assert_eq!(out[0].resolved.as_deref(), Some("Alpha.md"));
        assert_eq!(out[0].line, 1);
        assert!(out[1].is_missing());
        assert_eq!(out[1].target, "Missing Note");
        assert_eq!(out[1].line, 3);
        assert_eq!(out[2].resolved.as_deref(), Some("Folder/Beta.md"));
        assert_eq!(out[2].display, "B");
        assert_eq!(out[2].line, 5);
    }

    #[test]
    fn outgoing_parses_relative_markdown_links() {
        let g = graph(
            &[
                "dir/Current.md",
                "dir/Target.md",
                "Other.md",
                "dir/My Note.md",
            ],
            &[(
                "dir/Current.md",
                "[a](./Target.md)\n[b](../Other.md#top)\n[c](https://example.com/x.md)\n[d](Missing.md)\n[e](pic.png)\n[f](My%20Note.md)\n`[g](Target.md)`\n",
            )],
        );
        let out = g.outgoing_links("dir/Current.md");
        let got: Vec<(&str, Option<&str>, usize)> = out
            .iter()
            .map(|link| (link.target.as_str(), link.resolved.as_deref(), link.line))
            .collect();
        assert_eq!(
            got,
            vec![
                ("dir/Target.md", Some("dir/Target.md"), 1),
                ("Other.md", Some("Other.md"), 2),
                ("dir/Missing.md", None, 4),
                ("dir/My Note.md", Some("dir/My Note.md"), 6),
            ]
        );
        assert_eq!(out[0].display, "a");
        assert_eq!(out[0].kind, LinkKind::Markdown);
        assert!(out[2].is_missing());
    }

    #[test]
    fn outgoing_ignores_frontmatter_and_code_fences() {
        let g = graph(
            &["B.md"],
            &[(
                "A.md",
                "---\nlink: \"[[B]]\"\n---\n```\n[[B]]\n```\n[[B]]\n",
            )],
        );
        let out = g.outgoing_links("A.md");
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].line, 7);
        assert_eq!(out[0].resolved.as_deref(), Some("B.md"));
    }

    #[test]
    fn backlinks_report_source_title_line_and_snippet() {
        let g = graph(
            &["A.md", "B.md", "C.md", "Current.md"],
            &[
                ("A.md", "intro\nsee [[Current|target]] now\n"),
                ("B.md", "x [c](Current.md)\n"),
                ("C.md", "nothing here\n"),
                ("Current.md", "[[Current]] self\n"),
            ],
        );
        let backlinks = g.backlinks_for("Current.md");
        assert_eq!(
            backlinks
                .iter()
                .map(|item| item.rel.as_str())
                .collect::<Vec<_>>(),
            vec!["A.md", "B.md"]
        );
        assert_eq!(backlinks[0].title, "A");
        assert_eq!(backlinks[0].line, 2);
        assert!(backlinks[0].snippet.contains("[[Current|target]]"));
        assert_eq!(backlinks[1].line, 1);
    }

    #[test]
    fn mentions_match_title_alias_and_are_case_insensitive() {
        let g = graph(
            &["Notes/Ideas.md", "Other.md"],
            &[
                (
                    "Notes/Ideas.md",
                    "---\naliases:\n  - Brainstorm\n  - 灵感\n---\nBrainstorm here\n",
                ),
                ("Other.md", "front\nA BRAINSTORM appears\n使用灵感的时候\n"),
            ],
        );
        let mentions = g.unlinked_mentions_for("Notes/Ideas.md");
        assert_eq!(mentions.len(), 2);
        assert_eq!(mentions[0].rel, "Other.md");
        assert_eq!(mentions[0].line, 2);
        assert_eq!(mentions[0].matched, "brainstorm");
        assert_eq!(mentions[1].line, 3);
        assert_eq!(mentions[1].matched, "灵感");
    }

    #[test]
    fn mentions_apply_thresholds_and_ascii_word_boundaries() {
        let g = graph(
            &["AI.md", "Rust.md", "笔记.md", "日.md"],
            &[(
                "Other.md",
                "AI is short\nrUsT here and Rustacean\n我的笔记很好\n今日\n",
            )],
        );
        assert!(
            g.unlinked_mentions_for("AI.md").is_empty(),
            "2 ASCII chars are too short"
        );
        let rust = g.unlinked_mentions_for("Rust.md");
        assert_eq!(rust.len(), 1, "Rust must not match inside Rustacean");
        assert_eq!(rust[0].line, 2);
        let cjk = g.unlinked_mentions_for("笔记.md");
        assert_eq!(cjk.len(), 1);
        assert_eq!(cjk[0].line, 3);
        assert!(
            g.unlinked_mentions_for("日.md").is_empty(),
            "1 CJK char is too short"
        );
    }

    #[test]
    fn mentions_exclude_self_linked_lines_and_code() {
        let g = graph(
            &["Current.md", "Other.md"],
            &[
                ("Current.md", "Current talks about Current\n"),
                ("Other.md", "[[Current]]\nCurrent appears\n`Current` code\n"),
            ],
        );
        let mentions = g.unlinked_mentions_for("Current.md");
        assert_eq!(mentions.len(), 1);
        assert_eq!(mentions[0].rel, "Other.md");
        assert_eq!(mentions[0].line, 2);
    }

    #[test]
    fn aliases_parse_list_string_and_tolerate_bad_frontmatter() {
        assert_eq!(
            parse_aliases("---\naliases:\n  - Foo\n  - \"Bar Baz\"\n---\n"),
            vec!["Foo", "Bar Baz"]
        );
        assert_eq!(
            parse_aliases("---\naliases: [One, Two]\n---\n"),
            vec!["One", "Two"]
        );
        assert_eq!(parse_aliases("---\naliases: Solo\n---\n"), vec!["Solo"]);
        assert_eq!(
            parse_aliases("---\nalias: 'Nick, Name'\n---\n"),
            vec!["Nick, Name"]
        );
        assert_eq!(parse_aliases("---\naliases: [A, A]\n---\n"), vec!["A"]);
        assert_eq!(
            parse_aliases("---\naliases: [unterminated\n---\n"),
            vec!["unterminated"]
        );
        assert!(parse_aliases("no frontmatter\naliases: X\n").is_empty());
        assert!(
            parse_aliases("---\naliases: Foo\n").is_empty(),
            "unterminated frontmatter"
        );
        assert!(parse_aliases("---\n: : :\n---\n").is_empty());
    }

    #[test]
    fn related_merges_dedupes_sorts_and_limits() {
        let semantic = vec![
            RelatedNote::semantic("A.md", "A", 0.9),
            RelatedNote::semantic("B.md", "B", 0.5),
        ];
        let keyword = vec![
            RelatedNote::keyword("B.md", "B", 9.0),
            RelatedNote::keyword("C.md", "C", 0.7),
            RelatedNote::keyword("C.md", "C", 0.1),
        ];
        let out = related_candidates(&semantic, &keyword, "A.md", 10);
        assert_eq!(
            out.iter().map(|item| item.rel.as_str()).collect::<Vec<_>>(),
            vec!["B.md", "C.md"]
        );
        assert_eq!(out[0].source, RelatedSource::Semantic);
        assert_eq!(
            out[0].score, 0.5,
            "semantic entry wins over a higher keyword score"
        );
        assert_eq!(out[1].source, RelatedSource::Keyword);
        assert_eq!(
            out[1].score, 0.7,
            "duplicate keyword entries keep the best score"
        );

        assert_eq!(related_candidates(&semantic, &keyword, "", 1).len(), 1);
        assert!(related_candidates(&semantic, &keyword, "", 0).is_empty());
        let without_b = related_candidates(&semantic, &keyword, "B.md", 10);
        assert_eq!(
            without_b
                .iter()
                .map(|item| item.rel.as_str())
                .collect::<Vec<_>>(),
            vec!["A.md", "C.md"]
        );

        let many: Vec<RelatedNote> = (0..15)
            .map(|i| RelatedNote::keyword(format!("{i}.md"), format!("{i}"), i as f32))
            .collect();
        assert_eq!(related_candidates(&[], &many, "", 100).len(), MAX_RELATED);
    }

    #[test]
    fn keyword_related_uses_shared_targets_and_incoming_links() {
        let g = graph(
            &["A.md", "B.md", "C.md", "D.md", "X.md"],
            &[
                ("A.md", "[[X]]\n"),
                ("B.md", "[[X]]\n"),
                ("C.md", "[[A]]\n"),
                ("D.md", "unrelated\n"),
                ("X.md", "hub\n"),
            ],
        );
        let related = g.keyword_related("A.md", 10);
        assert_eq!(
            related
                .iter()
                .map(|item| item.rel.as_str())
                .collect::<Vec<_>>(),
            vec!["C.md", "B.md"]
        );
        assert!(
            related
                .iter()
                .all(|item| item.source == RelatedSource::Keyword)
        );
        assert_eq!(related[0].score, 1.5);
        assert_eq!(related[1].score, 1.0);
    }

    #[test]
    fn empty_and_unknown_inputs_are_safe() {
        let g = LinkGraph::build(&[], &[]);
        assert!(g.is_empty());
        assert_eq!(g.len(), 0);
        let current = g.links_for_current("Nope.md");
        assert_eq!(current.rel, "Nope.md");
        assert!(current.outgoing.is_empty());
        assert!(current.backlinks.is_empty());
        assert!(current.unlinked_mentions.is_empty());
        assert!(g.outgoing_links("Nope.md").is_empty());
        assert!(g.backlinks_for("Nope.md").is_empty());
        assert!(g.unlinked_mentions_for("Nope.md").is_empty());
        assert!(g.keyword_related("Nope.md", 10).is_empty());

        let g = LinkGraph::build(&[], &[body("Solo.md", "[[Missing]] and Solo text")]);
        assert_eq!(g.len(), 1);
        assert_eq!(g.outgoing_links("Solo.md").len(), 1);
        assert!(g.outgoing_links("Solo.md")[0].is_missing());
        assert!(
            g.unlinked_mentions_for("Solo.md").is_empty(),
            "self mentions are excluded"
        );
    }

    #[test]
    fn bad_frontmatter_never_panics() {
        let cases = [
            "---\naliases: [unterminated\n---\nbody",
            "---\n: : :\n---\nbody",
            "---\n",
            "---\r\naliases:\r\n  - X\r\n---\r\nbody",
        ];
        for text in cases {
            let g = LinkGraph::build(&[meta("A.md"), meta("X.md")], &[body("A.md", text)]);
            let _ = g.links_for_current("A.md");
            let _ = g.unlinked_mentions_for("X.md");
            let _ = g.keyword_related("A.md", 10);
        }
    }

    #[test]
    fn snippets_truncate_on_char_boundaries() {
        let long = "汉".repeat(400);
        let short = snippet(&long, 20);
        assert_eq!(short.chars().count(), 20);
        assert!(short.ends_with('…'));
        assert_eq!(snippet("  hello  ", 20), "hello");
        assert_eq!(snippet("anything", 0), "");
    }

    #[test]
    fn eight_thousand_note_build_is_linear_enough() {
        let mut notes = Vec::with_capacity(8000);
        let mut bodies = Vec::with_capacity(8000);
        for i in 0..8000 {
            let rel = format!("folder/note-{i:04}.md");
            notes.push(NoteMeta::from_rel(&rel));
            bodies.push(body(
                &rel,
                &format!(
                    "# Note {i}\n\nSee [[folder/note-{:04}]] and a mention of Target Note.\n中文内容 filler line for width.\n",
                    (i + 1) % 8000
                ),
            ));
        }
        let start = std::time::Instant::now();
        let g = LinkGraph::build(&notes, &bodies);
        let elapsed = start.elapsed();
        assert_eq!(g.len(), 8000);
        assert!(
            elapsed < std::time::Duration::from_secs(20),
            "build took {elapsed:?}"
        );

        let current = g.links_for_current("folder/note-0000.md");
        assert_eq!(current.outgoing.len(), 1);
        assert_eq!(
            current.outgoing[0].resolved.as_deref(),
            Some("folder/note-0001.md")
        );

        // Best of 3: a loaded machine can preempt a single run past the budget even
        // though the lookup itself is O(1)-ish; the minimum is the honest estimate.
        let mut best = std::time::Duration::MAX;
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let _ = g.links_for_current("folder/note-4000.md");
            best = best.min(start.elapsed());
        }
        let budget = if cfg!(debug_assertions) { 500 } else { 100 };
        assert!(
            best < std::time::Duration::from_millis(budget),
            "lookup best of 3 took {best:?} (budget {budget}ms)"
        );
    }

    // ──────── 借用式 frontmatter 差分 / 性能探针 ────────

    fn next_u64(state: &mut u64) -> u64 {
        let mut x = *state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *state = x;
        x
    }

    /// `frontmatter_len` 必须与 owned 的 `split_frontmatter().0.len()` 逐字节一致。
    #[test]
    fn frontmatter_len_matches_split_frontmatter() {
        use crate::vault::split_frontmatter;
        let cases = [
            "",
            "body",
            "---\n---\n",
            "---\na: b\n---\nbody",
            "---\r\na: b\r\n---\r\nbody",
            "---\nunterminated\nbody",
            "---\n---",
            "---\n---\n---\n",
            "----\nnot frontmatter\n",
            "---\n",
            "---\r\n",
            "x\n---\na\n---\n",
            "---\n---\r\nbody",
            "---\n```\n---\n```\n",
        ];
        for case in cases {
            assert_eq!(
                frontmatter_len(case),
                split_frontmatter(case).0.len(),
                "{case:?}"
            );
        }

        // 随机拼接（含 CRLF、未闭合、伪分隔线）也保持一致。
        let alphabet = [
            "---",
            "\n",
            "\r\n",
            "a: b",
            "x",
            "-",
            " ",
            "---\n",
            "```",
            "aliases: [A]",
        ];
        let mut state = 0x1234_5678_9ABC_DEF0u64;
        for _ in 0..3000 {
            let mut text = String::new();
            let parts = (next_u64(&mut state) % 9) as usize;
            for _ in 0..parts {
                text.push_str(alphabet[(next_u64(&mut state) as usize) % alphabet.len()]);
            }
            assert_eq!(
                frontmatter_len(&text),
                split_frontmatter(&text).0.len(),
                "{text:?}"
            );
        }
    }

    /// 借用解析与「先 owned 切分、再解析」的旧组合结果完全一致。
    #[test]
    fn parse_aliases_matches_owned_frontmatter_reference() {
        use crate::vault::split_frontmatter;
        fn reference(content: &str) -> Vec<String> {
            let (frontmatter, _) = split_frontmatter(content);
            parse_aliases_prefix(&frontmatter)
        }
        let fragments = [
            "---\n",
            "---\r\n",
            "aliases:\n",
            "alias: [One, Two]\n",
            "  - Foo\n",
            "  - \"Bar Baz\"\n",
            "aliases: Solo # comment\n",
            "tags: [x]\n",
            "body text\n",
            "```\n",
            "---",
            "\n",
            "\r\n",
        ];
        let mut state = 0xFEED_FACE_0000_0001u64;
        for _ in 0..3000 {
            let mut text = String::new();
            let parts = (next_u64(&mut state) % 10) as usize;
            for _ in 0..parts {
                text.push_str(fragments[(next_u64(&mut state) as usize) % fragments.len()]);
            }
            assert_eq!(parse_aliases(&text), reference(&text), "{text:?}");
        }
    }

    /// 8k 篇 × ~4 KB 正文：建图耗时与旧路径两次 owned 切分的额外成本。
    /// 运行：`cargo test --release --bin runenote links::tests::perf_probe -- --ignored --nocapture`
    #[test]
    #[ignore = "性能探针，需要 --release --ignored --nocapture"]
    fn perf_probe_frontmatter_copy_8k() {
        use crate::vault::split_frontmatter;
        let filler = "中文正文 filler line for width and allocation pressure.\n";
        let mut notes = Vec::with_capacity(8000);
        let mut bodies = Vec::with_capacity(8000);
        for i in 0..8000 {
            let rel = format!("folder/note-{i:04}.md");
            notes.push(NoteMeta::from_rel(&rel));
            let mut text = String::with_capacity(4096);
            text.push_str("---\ntags: [perf]\naliases:\n  - Alias 目标\n---\n");
            text.push_str(&format!(
                "# Note {i}\n\nSee [[folder/note-{:04}]] and Target Note.\n",
                (i + 1) % 8000
            ));
            while text.len() < 4096 {
                text.push_str(filler);
            }
            bodies.push((rel, text));
        }
        let total: usize = bodies.iter().map(|(_, b)| b.len()).sum();

        let mut builds: Vec<std::time::Duration> = Vec::new();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let g = LinkGraph::build(&notes, &bodies);
            builds.push(start.elapsed());
            assert_eq!(g.len(), 8000);
        }
        let build = builds.iter().min().copied().unwrap();

        // 旧路径每篇正文被 owned 切分两次：parse_aliases 内一次 + 主循环一次。
        let start = std::time::Instant::now();
        let mut copied = 0usize;
        for (_, body) in &bodies {
            let (fm, rest) = split_frontmatter(body);
            copied += fm.len() + rest.len();
            std::hint::black_box(fm.lines().count());
            let (fm, rest) = split_frontmatter(body);
            copied += fm.len() + rest.len();
            std::hint::black_box(fm.lines().count());
        }
        let old_extra = start.elapsed();
        eprintln!(
            "B2LINKS perf: notes=8000 body_bytes={total} build={build:?} \
             old_two_owned_splits={old_extra:?} copied_bytes={copied}"
        );
    }
}
