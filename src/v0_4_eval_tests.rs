//! Independent v0.4.0 evaluation tests (Wave 3 `evaluator`).
//!
//! Black-box / negative tests over the v0.4.0 surface: AI three-slot config,
//! double confirmation, links, embedding / vision, layout / views and the
//! shell defaults. Deliberately does not restate the module unit tests; it
//! exercises contracts from the outside (public APIs, state methods, UI keys).
#![cfg(test)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::ai::AiMessage;
use crate::ai_config::{
    AiConfig, AiRole, DisabledReason, FieldSource, MIXED_EXAMPLE, ONE_ADDRESS_EXAMPLE,
    THREE_ADDRESSES_EXAMPLE,
};
use crate::ai_confirm::{
    ApplyKind, ApplyPreview, DiffKind, PendingAction, PendingKind, PendingScope, insert_link,
    redact_secrets, replace_range, sanitize_base_url,
};
use crate::links::{LinkGraph, RelatedNote, related_candidates};
use crate::state::{AppState, Config, EditorMode};
use crate::vault::NoteMeta;
use rune::{Env, Runtime};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn tmp_dir(name: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "runenote-eval-{name}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn meta(rel: &str) -> NoteMeta {
    NoteMeta::from_rel(rel)
}

fn bodies(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items.iter().map(|(rel, body)| (rel.to_string(), body.to_string())).collect()
}

fn app_state(app_dir: &Path, vault: &Path, cfg: &Config) -> AppState {
    crate::state::save_config(app_dir, cfg).unwrap();
    AppState::setup(app_dir.to_path_buf(), Some(vault.to_path_buf()))
}

fn runtime_for(app_dir: &Path, vault: &Path, cfg: &Config) -> Runtime<AppState> {
    let state = app_state(app_dir, vault, cfg);
    let mut rt = Runtime::new(state, crate::view::view, (1280.0, 800.0), Env::new(true, 1.0));
    rt.poll = Some(crate::app::poll);
    rt.on_key = Some(crate::app::on_key);
    rt.frame(0.0);
    rt
}

// ---------------------------------------------------------------------------
// 1) AI 配置：一个地址 + 三 model 继承 / 三地址三 key / 混合 / 旧配置 / 坏类型
// ---------------------------------------------------------------------------

#[test]
fn ai_config_one_address_three_models_inherit_address_and_key() {
    let cfg = AiConfig::from_json_str(ONE_ADDRESS_EXAMPLE).unwrap();
    for role in AiRole::ALL {
        let r = cfg.role(role);
        assert_eq!(r.base_url(), "http://127.0.0.1:3435/v1", "{role}");
        assert_eq!(r.api_key(), "local", "{role}");
        assert!(r.is_enabled(), "{role} should be enabled");
    }
    assert_eq!(cfg.role(AiRole::Chat).model(), "gemini-2.5-flash-lite");
    assert_eq!(cfg.role(AiRole::Embedding).model(), "qwen3-embedding-8b");
    assert_eq!(cfg.role(AiRole::Vision).model(), "gemini-2.5-flash-lite");
    for role in [AiRole::Embedding, AiRole::Vision] {
        let r = cfg.role(role);
        assert_eq!(r.base_url_source(), FieldSource::TopLevel, "{role} base inherits");
        assert_eq!(r.api_key_source(), FieldSource::TopLevel, "{role} key inherits");
        assert_eq!(r.model_source(), FieldSource::Role, "{role} model is its own");
    }

    // Redacted views never carry the key (only configured + length).
    let json = serde_json::to_string(&cfg.redacted_roles()).unwrap();
    assert!(!json.contains("local"), "key leaked into redacted roles: {json}");
    assert!(!json.contains("\"api_key\":\""), "api_key must not be a plain string: {json}");
}

#[test]
fn ai_config_three_addresses_three_keys_stay_independent() {
    let cfg = AiConfig::from_json_str(THREE_ADDRESSES_EXAMPLE).unwrap();
    for (role, base, key, model) in [
        (AiRole::Chat, "http://127.0.0.1:3435/v1", "local-chat", "gemini-2.5-flash-lite"),
        (AiRole::Embedding, "http://127.0.0.1:3436/v1", "local-embedding", "qwen3-embedding-8b"),
        (AiRole::Vision, "http://127.0.0.1:3437/v1", "local-vision", "gemini-2.5-flash-lite"),
    ] {
        let r = cfg.role(role);
        assert_eq!(r.base_url(), base, "{role}");
        assert_eq!(r.api_key(), key, "{role}");
        assert_eq!(r.model(), model, "{role}");
        // Chat has no role object of its own: its values are the top-level ones.
        let expected = if role == AiRole::Chat { FieldSource::TopLevel } else { FieldSource::Role };
        assert_eq!(r.base_url_source(), expected, "{role}");
        assert_eq!(r.api_key_source(), expected, "{role}");
        assert_eq!(r.model_source(), expected, "{role}");
        assert!(r.is_enabled(), "{role}");
    }
    let redacted = serde_json::to_string(&cfg.redacted_roles()).unwrap();
    for key in ["local-chat", "local-embedding", "local-vision"] {
        assert!(!redacted.contains(key), "{key} leaked: {redacted}");
    }
}

#[test]
fn ai_config_mixed_inheritance_per_field() {
    let cfg = AiConfig::from_json_str(MIXED_EXAMPLE).unwrap();

    let embedding = cfg.role(AiRole::Embedding);
    assert_eq!(embedding.base_url(), "https://gateway.example.com/v1");
    assert_eq!(embedding.base_url_source(), FieldSource::TopLevel);
    assert_eq!(embedding.api_key(), "YOUR_EMBEDDING_KEY");
    assert_eq!(embedding.api_key_source(), FieldSource::Role);

    let vision = cfg.role(AiRole::Vision);
    assert_eq!(vision.base_url(), "https://vision.example.com/v1");
    assert_eq!(vision.base_url_source(), FieldSource::Role);
    assert_eq!(vision.api_key(), "YOUR_GATEWAY_KEY");
    assert_eq!(vision.api_key_source(), FieldSource::TopLevel);
}

#[test]
fn ai_config_legacy_json_is_compatible_and_disables_new_roles() {
    let cfg: AiConfig = serde_json::from_str(
        r#"{"base_url":"http://127.0.0.1:3435/v1","api_key":"sk-legacy","model":"legacy-chat","max_tokens":1024,"temperature":0.3}"#,
    )
    .expect("legacy config parses");
    assert!(cfg.embedding.is_empty());
    assert!(cfg.vision.is_empty());
    assert!(cfg.confirm_before_send, "confirmation defaults on");
    assert_eq!(cfg.max_tokens, 1024);
    assert_eq!(cfg.temperature, 0.3);

    let chat = cfg.role(AiRole::Chat);
    assert!(chat.is_enabled());
    assert_eq!(chat.model(), "legacy-chat");
    for role in [AiRole::Embedding, AiRole::Vision] {
        assert_eq!(cfg.role(role).disabled_reason(), Some(DisabledReason::MissingModel), "{role}");
    }
}

#[test]
fn ai_config_wrong_field_types_fall_back_safely() {
    use crate::ai_config::{
        DEFAULT_BASE_URL, DEFAULT_CHAT_MODEL, DEFAULT_MAX_TOKENS, DEFAULT_TEMPERATURE,
    };
    let value = serde_json::json!({
        "base_url": 42,
        "api_key": ["not", "a", "key"],
        "model": {"nested": true},
        "max_tokens": -5,
        "temperature": "hot",
        "confirm_before_send": "yes",
        "embedding": "not-an-object",
        "vision": { "model": 7, "api_key": 9, "base_url": [] }
    });
    let cfg = AiConfig::from_value(&value);
    assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
    assert_eq!(cfg.model, DEFAULT_CHAT_MODEL);
    assert_eq!(cfg.max_tokens, DEFAULT_MAX_TOKENS);
    assert_eq!(cfg.temperature, DEFAULT_TEMPERATURE);
    assert!(cfg.confirm_before_send);
    assert!(cfg.embedding.is_empty());
    assert!(cfg.vision.is_empty(), "bad role fields parse as empty: {:?}", cfg.vision);

    // A whole non-object value is just the default config.
    let cfg = AiConfig::from_value(&serde_json::json!("just a string"));
    assert_eq!(cfg, AiConfig::default());
    // Unknown fields are ignored (forward compatible).
    let cfg = AiConfig::from_value(&serde_json::json!({"future": 1, "model": "m"}));
    assert_eq!(cfg.model, "m");
}

#[test]
fn ai_config_validation_reports_errors_and_clamps_without_keys() {
    use crate::ai_config::{MAX_MAX_TOKENS, clamp_max_tokens, clamp_temperature, check_base_url, validate};

    assert_eq!(clamp_max_tokens(0), crate::ai_config::DEFAULT_MAX_TOKENS);
    assert_eq!(clamp_max_tokens(MAX_MAX_TOKENS + 1), MAX_MAX_TOKENS);
    assert_eq!(clamp_temperature(f32::NAN), crate::ai_config::DEFAULT_TEMPERATURE);
    assert_eq!(clamp_temperature(9.0), 2.0);
    assert!(check_base_url("http://127.0.0.1:3435/v1").is_ok());
    assert!(check_base_url("not-a-url").is_err());
    assert!(check_base_url("ftp://host/v1").is_err());
    assert!(check_base_url("http://").is_err());

    let mut cfg = AiConfig::default();
    cfg.api_key = crate::ai_config::ApiKey::new("sk-eval-chat-secret");
    let ok = validate(&cfg);
    assert!(ok.is_ok(), "defaults only have warnings: {ok}");
    assert!(ok.codes().any(|c| c == "empty_model"));

    cfg.base_url = "not-a-url".into();
    let bad = validate(&cfg);
    assert!(!bad.is_ok(), "invalid base URL is an error");
    assert!(bad.errors().any(|i| i.code == "invalid_base_url"));
    let text = bad.to_string();
    assert!(!text.contains("sk-eval-chat-secret"), "validation text leaked a key: {text}");
}

// ---------------------------------------------------------------------------
// 2) 双确认纯逻辑：apply preview、diff、取消零副作用、链接预览
// ---------------------------------------------------------------------------

#[test]
fn apply_preview_append_diff_matches_the_final_text() {
    let note = "# Title\n\nbody\n";
    let message = AiMessage::assistant("answer line 1\nanswer line 2");
    let preview =
        ApplyPreview::from_message(note, "note.md", ApplyKind::AppendToNote, &message).unwrap();

    let applied = preview.apply_to(note).expect("fresh preview applies");
    assert_eq!(applied.text, preview.proposed());
    assert!(applied.text.starts_with(note), "original prefix kept");
    assert!(applied.text.contains("## AI 回答"));
    assert!(applied.text.contains("answer line 1"));

    let added: Vec<&str> = preview
        .diff
        .iter()
        .filter(|l| l.kind == DiffKind::Add)
        .map(|l| l.text.as_str())
        .collect();
    assert!(added.iter().any(|l| l.contains("answer line 1")), "{added:?}");
    assert_eq!(preview.added_lines, added.len());
    // The structured diff reconstructs both sides exactly.
    let old: Vec<&str> =
        preview.diff.iter().filter(|l| l.kind != DiffKind::Add).map(|l| l.text.as_str()).collect();
    let new: Vec<&str> =
        preview.diff.iter().filter(|l| l.kind != DiffKind::Del).map(|l| l.text.as_str()).collect();
    assert_eq!(old.join("\n"), note);
    assert_eq!(new.join("\n"), applied.text);
    assert_eq!(preview.original_len, note.chars().count());
    assert_eq!(preview.new_len, applied.text.chars().count());
    assert!(preview.diff_text().contains('+'), "{}", preview.diff_text());

    // A note edited after the preview was built is refused, not clobbered.
    assert!(preview.apply_to("# Title changed\n").is_err());

    // Only real assistant answers can become a write-back.
    assert!(ApplyPreview::from_message(note, "n.md", ApplyKind::AppendToNote, &AiMessage::user("q")).is_err());
    assert!(ApplyPreview::from_message(note, "n.md", ApplyKind::AppendToNote, &AiMessage::error("boom")).is_err());
    assert!(ApplyPreview::new(note, "n.md", ApplyKind::AppendToNote, "").is_err());
}

#[test]
fn apply_preview_replace_selection_handles_utf8_and_rejects_bad_ranges() {
    let text = "前缀 紫水晶 后缀";
    let start = text.find("紫水晶").unwrap();
    let end = start + "紫水晶".len();
    let preview = ApplyPreview::new(
        text,
        "note.md",
        ApplyKind::ReplaceSelection { start, end },
        "amethyst",
    )
    .unwrap();
    assert_eq!(preview.apply_to(text).unwrap().text, "前缀 amethyst 后缀");

    // Out of bounds, inverted and non-char-boundary ranges are errors, never panics.
    assert!(ApplyPreview::new(text, "n.md", ApplyKind::ReplaceSelection { start: 999, end: 1000 }, "x").is_err());
    assert!(replace_range(text, 5, 2, "x").is_err());
    let inside_cjk = text.find('水').unwrap() + 1;
    assert!(replace_range(text, 0, inside_cjk, "x").is_err());
    assert_eq!(replace_range(text, start, start, "插入").unwrap(), "前缀 插入紫水晶 后缀");
}

#[test]
fn insert_link_preview_writes_only_after_confirmation_and_never_creates_target() {
    let text = "see target here";
    let start = text.find("target").unwrap();
    let end = start + "target".len();
    let preview = ApplyPreview::new(
        text,
        "note.md",
        ApplyKind::InsertLink { start, end, target: "Target Note".into() },
        "",
    )
    .unwrap();
    assert_eq!(preview.apply_to(text).unwrap().text, "see [[Target Note]] here");
    assert!(preview.summary_line().contains("[[Target Note]]"));

    assert!(insert_link(text, start, end, "").is_err());
    assert!(insert_link(text, start, end, "a]]b").is_err());
    assert!(insert_link(text, start, end, "a\nb").is_err());
    // Building the preview has no filesystem side effect at all.
    let root = tmp_dir("link-preview");
    fs::write(root.join("note.md"), text).unwrap();
    let before = fs::read_dir(&root).unwrap().count();
    let _ = ApplyPreview::new(text, "note.md", ApplyKind::InsertLink { start, end, target: "Ghost".into() }, "").unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), before);
    assert!(!root.join("Ghost.md").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn pending_action_summary_redacts_keys_and_validates_ranges() {
    let action = PendingAction {
        kind: PendingKind::Rewrite,
        target_rel: "note.md".into(),
        target_title: "Note".into(),
        scope: PendingScope::Selection { start: 0, end: 3 },
        char_count: 3,
        role: "chat".into(),
        model: "m".into(),
        base_url_host: "https://user:sk-hostsecret@example.com/v1".into(),
        include_note: true,
        prompt: "rewrite sk-promptsecret123 please".into(),
        selection_len: Some(3),
        selection_preview: Some("abc".into()),
        related_query: Some("Bearer querysecret".into()),
    };
    let summary = action.summary_text();
    for secret in ["sk-hostsecret", "sk-promptsecret123", "querysecret"] {
        assert!(!summary.contains(secret), "{secret} leaked into: {summary}");
    }
    assert!(summary.contains("example.com"), "host kept: {summary}");
    assert!(summary.contains("改写"));
    assert!(action.summary_lines().iter().any(|l| l.contains("选中文本")));
    assert!(action.validate().is_ok());

    let mut bad = action.clone();
    bad.prompt = "  \n ".into();
    assert!(bad.validate().is_err(), "empty prompt");
    let mut bad = action.clone();
    bad.scope = PendingScope::Selection { start: 5, end: 2 };
    assert!(bad.validate().is_err(), "inverted selection");
    let mut bad = action.clone();
    bad.target_rel.clear();
    bad.scope = PendingScope::CurrentNote;
    assert!(bad.validate().is_err(), "note scope needs a target");

    assert_eq!(redact_secrets("a sk-abc123 b"), "a sk-*** b");
    assert_eq!(redact_secrets("Bearer tok123"), "Bearer ***");
    assert_eq!(sanitize_base_url("https://u:p@host.example:8080/v1"), "host.example:8080");
    assert_eq!(sanitize_base_url(""), "");
}

// ---------------------------------------------------------------------------
// 3) 链接：出链/反链/未链接提及（别名/大小写/阈值/代码块）/相关
// ---------------------------------------------------------------------------

#[test]
fn link_graph_outgoing_backlinks_aliases_and_case_insensitive_mentions() {
    let notes = vec![meta("Alpha.md"), meta("Beta.md"), meta("Gamma.md")];
    let bodies = bodies(&[
        ("Alpha.md", "[[Beta|bee]] then [[Missing]]\n"),
        ("Beta.md", "---\naliases: [Other Name]\n---\n"),
        ("Gamma.md", "alpha lower and other name here\n"),
    ]);
    let graph = LinkGraph::build(&notes, &bodies);

    let outgoing = graph.outgoing_links("Alpha.md");
    assert_eq!(outgoing.len(), 2);
    assert_eq!(outgoing[0].target, "Beta");
    assert_eq!(outgoing[0].display, "bee");
    assert_eq!(outgoing[0].resolved.as_deref(), Some("Beta.md"));
    assert_eq!(outgoing[0].line, 1);
    assert!(outgoing[1].is_missing(), "missing links are reported, not resolved");

    let backlinks = graph.backlinks_for("Beta.md");
    assert_eq!(backlinks.len(), 1);
    assert_eq!(backlinks[0].rel, "Alpha.md");

    let alpha_mentions = graph.unlinked_mentions_for("Alpha.md");
    assert!(alpha_mentions.iter().any(|m| m.rel == "Gamma.md" && m.matched == "alpha"), "{alpha_mentions:?}");
    let beta_mentions = graph.unlinked_mentions_for("Beta.md");
    assert!(beta_mentions.iter().any(|m| m.matched == "other name"), "{beta_mentions:?}");
    assert_eq!(graph.aliases_for("Beta.md"), vec!["Other Name".to_string()]);
}

#[test]
fn link_graph_mention_thresholds_and_word_boundaries() {
    let notes = vec![meta("AB.md"), meta("水星.md"), meta("Long.md"), meta("Other.md")];
    let bodies = bodies(&[("Other.md", "AB 水星 Longer\n")]);
    let graph = LinkGraph::build(&notes, &bodies);

    assert!(graph.unlinked_mentions_for("AB.md").is_empty(), "2 ASCII chars is below the threshold");
    assert_eq!(graph.unlinked_mentions_for("水星.md").len(), 1, "2 CJK chars is enough");
    assert!(graph.unlinked_mentions_for("Long.md").is_empty(), "ASCII needs word boundaries");
}

#[test]
fn link_graph_skips_fenced_and_inline_code_for_mentions() {
    let notes = vec![meta("Rust.md"), meta("Other.md")];
    let bodies = bodies(&[(
        "Other.md",
        "```\nRust in a fence\n```\n`Rust` inline\nRust plain\n",
    )]);
    let graph = LinkGraph::build(&notes, &bodies);
    let mentions = graph.unlinked_mentions_for("Rust.md");
    assert_eq!(mentions.len(), 1, "only the plain line counts: {mentions:?}");
    assert_eq!(mentions[0].line, 5);
}

#[test]
fn link_graph_related_falls_back_to_keywords_and_prefers_semantic() {
    let notes = vec![meta("A.md"), meta("B.md"), meta("C.md"), meta("D.md"), meta("T.md")];
    let bodies = bodies(&[
        ("A.md", "[[T]]\n"),
        ("B.md", "[[T]]\n"),
        ("C.md", "[[A]]\n"),
        ("D.md", "[[T]]\n"),
    ]);
    let graph = LinkGraph::build(&notes, &bodies);
    let related = graph.keyword_related("A.md", 10);
    assert_eq!(related[0].rel, "C.md", "incoming link scores highest: {related:?}");
    assert!(related.iter().any(|r| r.rel == "B.md"));
    assert!(graph.keyword_related("A.md", 0).is_empty());

    let semantic = vec![RelatedNote::semantic("B.md", "B", 0.9)];
    let merged = related_candidates(&semantic, &related, "A.md", 10);
    assert_eq!(merged.iter().filter(|r| r.rel == "B.md").count(), 1, "deduped");
    let b = merged.iter().find(|r| r.rel == "B.md").unwrap();
    assert_eq!(b.source, crate::links::RelatedSource::Semantic);
    assert!(related_candidates(&semantic, &related, "A.md", 0).is_empty());
}

#[test]
fn link_graph_building_never_creates_notes() {
    let root = tmp_dir("links-no-create");
    fs::write(root.join("A.md"), "[[Ghost]]\n").unwrap();
    let before: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    let notes = vec![meta("A.md")];
    let graph = LinkGraph::build(&notes, &bodies(&[("A.md", "[[Ghost]]\n")]));
    assert!(graph.outgoing_links("A.md")[0].is_missing());
    let after: Vec<String> = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(before, after, "no file may be created");
    assert!(!root.join("Ghost.md").exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn parse_aliases_tolerates_yaml_shapes() {
    use crate::links::parse_aliases;
    assert_eq!(
        parse_aliases("---\naliases: [A, 'B C', \"D\"]\n---\n"),
        vec!["A".to_string(), "B C".to_string(), "D".to_string()]
    );
    assert_eq!(
        parse_aliases("---\nalias:\n  - One\n  - Two\n---\n"),
        vec!["One".to_string(), "Two".to_string()]
    );
    assert_eq!(parse_aliases("---\naliases: A, B\n---\n"), vec!["A".to_string(), "B".to_string()]);
    assert!(parse_aliases("---\naliases: ~\n---\n").is_empty());
    assert!(parse_aliases("no frontmatter at all").is_empty());
}

// ---------------------------------------------------------------------------
// 5) 虚拟视图：roundtrip、查询、坏 JSON 回退、不改变 vault 文件清单
// ---------------------------------------------------------------------------

#[test]
fn views_store_roundtrip_queries_and_leaves_notes_untouched() {
    use crate::views::{View, ViewSpec, ViewsStore, apply_view};

    let root = tmp_dir("views");
    let vault = root.join("vault");
    fs::create_dir_all(vault.join("work")).unwrap();
    fs::write(vault.join("alpha.md"), "---\ntags: [x, y]\n---\n# Alpha\nbeta body\n").unwrap();
    fs::write(vault.join("work/beta.md"), "# Beta\nmeeting notes\n").unwrap();
    fs::write(vault.join("work/gamma.md"), "# Gamma\nnothing\n").unwrap();
    let notes_before: Vec<String> =
        crate::vault::scan(&vault).0.iter().map(|n| n.rel.clone()).collect();

    let mut store = ViewsStore::new(&vault);
    store
        .add(View {
            id: String::new(),
            name: "Meetings".into(),
            query: "meeting".into(),
            folder: Some("work".into()),
            tags: None,
        })
        .unwrap();
    store
        .add(View {
            id: String::new(),
            name: "Tagged".into(),
            query: "alpha".into(),
            folder: None,
            tags: Some(vec!["X".into()]),
        })
        .unwrap();
    store.save().unwrap();

    let loaded = ViewsStore::load(&vault).unwrap();
    assert_eq!(loaded.views().len(), 2);
    let meeting = loaded.find_by_name("Meetings").unwrap().clone();
    assert!(!meeting.id.is_empty());
    let notes = crate::vault::scan(&vault).0;
    let bodies: Vec<(String, String)> = notes
        .iter()
        .map(|n| (n.rel.clone(), fs::read_to_string(vault.join(&n.rel)).unwrap()))
        .collect();
    assert_eq!(apply_view(&ViewSpec::User(meeting), &notes, &bodies, 100), vec!["work/beta.md"]);
    let tagged = loaded.find_by_name("Tagged").unwrap().clone();
    assert_eq!(apply_view(&ViewSpec::User(tagged), &notes, &bodies, 100), vec!["alpha.md"]);

    // Only `.runenote/views.json` was added: the note list and scan are unchanged.
    let notes_after: Vec<String> =
        crate::vault::scan(&vault).0.iter().map(|n| n.rel.clone()).collect();
    assert_eq!(notes_before, notes_after);
    let (_, dirs) = crate::vault::scan(&vault);
    assert!(!dirs.iter().any(|d| d == ".runenote"), "{dirs:?}");
    assert!(vault.join(".runenote/views.json").is_file());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn views_bad_json_and_duplicate_names_fall_back_safely() {
    use crate::views::{UpdateError, View, ViewsStore};

    let root = tmp_dir("views-bad");
    let vault = root.join("vault");
    fs::create_dir_all(vault.join(".runenote")).unwrap();
    fs::write(vault.join(".runenote/views.json"), "{ not json").unwrap();
    let store = ViewsStore::load(&vault).unwrap();
    assert!(store.views().is_empty(), "invalid JSON yields an empty set, not a panic");

    fs::write(
        vault.join(".runenote/views.json"),
        r#"{"version":1,"views":[
            {"id":"a","name":"Same","query":"x"},
            {"id":"b","name":"Same","query":"y"},
            {"id":"c","name":"","query":"z"},
            {"id":"d","name":"Keep","query":"k"}
        ]}"#,
    )
    .unwrap();
    let mut store = ViewsStore::load(&vault).unwrap();
    assert_eq!(store.views().len(), 2, "duplicate and empty names are skipped: {:?}", store.views());
    assert_eq!(store.views()[0].id, "a");
    assert!(store.find_by_name("Keep").is_some());
    assert_eq!(
        store.update("missing", View::default()),
        Err(UpdateError::NotFound)
    );
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 5) 布局：三预设、自定义/坏 JSON、无效名、roundtrip
// ---------------------------------------------------------------------------

#[test]
fn layout_three_presets_have_distinct_shells() {
    use crate::layout::{CenterMode, ContextTab, LayoutConfig};

    let mut cfg = LayoutConfig::builtin();
    assert_eq!(cfg.active_name(), "workbench");
    assert_eq!(cfg.preset_names(), vec!["workbench", "reading", "studio"]);

    let workbench = cfg.effective_preset().clone();
    assert!(workbench.left.visible && workbench.right.visible);
    assert!(workbench.ribbon && workbench.tabs);
    assert_eq!(workbench.center.mode, CenterMode::Preview);
    assert_eq!(workbench.right.active_tab, ContextTab::Links);

    assert!(cfg.set_active("reading"));
    let reading = cfg.effective_preset().clone();
    assert!(!reading.left.visible && !reading.right.visible);
    assert!(!reading.ribbon && !reading.tabs);
    assert!(reading.center.reading_width >= 720);

    assert!(cfg.set_active("studio"));
    let studio = cfg.effective_preset().clone();
    assert_eq!(studio.center.mode, CenterMode::Split);
    assert_eq!(studio.right.active_tab, ContextTab::Ai);
    assert!(studio.right.width >= workbench.right.width);

    assert!(!cfg.set_active("nope"), "unknown layout is rejected");
    assert_eq!(cfg.active_name(), "studio", "rejected switch changes nothing");
}

#[test]
fn layout_custom_json_overrides_clamps_and_repairs() {
    use crate::layout::{
        CenterMode, ContextTab, LayoutConfig, PANE_MAX_WIDTH, PANE_MIN_WIDTH, READING_MAX_WIDTH,
        SPLIT_MAX_RATIO,
    };

    let json = r#"{
      "version": 1,
      "active": "reading",
      "presets": {
        "workbench": { "label": "Mine", "ribbon": false,
          "left": {"visible": false, "width": 10},
          "center": {"mode": "split", "readingWidth": 99999, "splitRatio": 9.0},
          "right": {"visible": true, "width": 9999, "tabs": ["ai","ai","outline"], "activeTab": "links"} },
        "unknown_preset": { "label": "ignored" }
      },
      "custom": { "zen": { "label": "Zen", "left": {"visible": false} } },
      "future_field": true
    }"#;
    let cfg = LayoutConfig::from_json_str(json);
    let workbench = cfg.preset("workbench").unwrap();
    assert_eq!(workbench.label, "Mine");
    assert!(!workbench.ribbon);
    assert!(!workbench.left.visible);
    assert_eq!(workbench.left.width, PANE_MIN_WIDTH);
    assert_eq!(workbench.right.width, PANE_MAX_WIDTH);
    assert_eq!(workbench.center.reading_width, READING_MAX_WIDTH);
    assert_eq!(workbench.center.split_ratio, SPLIT_MAX_RATIO);
    assert_eq!(workbench.center.mode, CenterMode::Split);
    assert_eq!(
        workbench.right.tabs,
        vec![ContextTab::Ai, ContextTab::Outline],
        "duplicate tabs are dropped"
    );
    assert_eq!(workbench.right.active_tab, ContextTab::Ai, "activeTab repaired");
    assert_eq!(cfg.active_name(), "reading");
    assert!(cfg.notes().iter().any(|n| n.contains("unknown_preset")), "{:?}", cfg.notes());

    let zen = cfg.preset("zen").expect("custom layout kept");
    assert_eq!(zen.label, "Zen");
    assert!(!zen.left.visible);
    assert!(cfg.preset_names().contains(&"zen"));

    // Lower bounds clamp too.
    let cfg = LayoutConfig::from_json_str(
        r#"{"custom":{"tiny":{"left":{"width":0},"right":{"width":0},"center":{"readingWidth":0,"splitRatio":0.0}}}}"#,
    );
    let tiny = cfg.preset("tiny").unwrap();
    assert_eq!(tiny.left.width, PANE_MIN_WIDTH);
    assert_eq!(tiny.right.width, PANE_MIN_WIDTH);
    assert_eq!(tiny.center.reading_width, crate::layout::READING_MIN_WIDTH);
    assert_eq!(tiny.center.split_ratio, crate::layout::SPLIT_MIN_RATIO);
}

#[test]
fn layout_bad_json_falls_back_to_builtins_with_a_note() {
    use crate::layout::LayoutConfig;

    for text in ["", "{not json", "[]", "{\"version\": 9, \"active\": \"nope\"}"] {
        let cfg = LayoutConfig::from_json_str(text);
        assert_eq!(cfg.active_name(), "workbench", "{text:?}");
        assert!(cfg.preset("workbench").is_some(), "{text:?}");
    }
    for text in ["", "{not json", "{\"version\": 9, \"active\": \"nope\"}"] {
        assert!(!LayoutConfig::from_json_str(text).notes().is_empty(), "diagnostics for {text:?}");
    }
    // Missing file: built-ins plus a note, never an error.
    let dir = tmp_dir("layout-missing");
    let cfg = LayoutConfig::load(&dir);
    assert_eq!(cfg.active_name(), "workbench");
    assert!(cfg.notes().iter().any(|n| n.contains("未找到")), "{:?}", cfg.notes());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn layout_roundtrip_persists_custom_and_migrates_legacy_widths() {
    use crate::layout::{
        LayoutConfig, LayoutPreset, PANE_MAX_WIDTH, PANE_MIN_WIDTH, layout_path,
    };

    let dir = tmp_dir("layout");
    let mut cfg = LayoutConfig::builtin();
    let mut custom = LayoutPreset::reading();
    custom.label = "Focus".into();
    assert!(cfg.set_preset("focus", custom));
    assert!(cfg.set_active("focus"));
    cfg.save(&dir).unwrap();
    assert!(layout_path(&dir).is_file());

    let loaded = LayoutConfig::load(&dir);
    assert_eq!(loaded.active_name(), "focus");
    assert_eq!(loaded.preset("focus").unwrap().label, "Focus");
    assert!(loaded.notes().is_empty(), "{:?}", loaded.notes());

    let mut legacy = LayoutConfig::from_legacy_widths(Some(10.0), Some(9999.0));
    assert_eq!(legacy.preset("workbench").unwrap().left.width, PANE_MIN_WIDTH);
    assert_eq!(legacy.preset("workbench").unwrap().right.width, PANE_MAX_WIDTH);
    assert!(legacy.notes().iter().any(|n| n.contains("迁移")));
    assert!(!legacy.remove_preset("workbench"), "built-ins cannot be removed");
    assert!(!cfg.set_preset("  ", LayoutPreset::default()), "empty name rejected");
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 4) Embedding：增量、失败保留旧向量、坏索引回退、模型切换、检索、解析
// ---------------------------------------------------------------------------

#[test]
fn embed_index_update_is_incremental_and_drops_deleted_notes() {
    use crate::embed::{EmbedIndex, IndexStatus, NoteText};

    let dir = tmp_dir("embed-index");
    let mut index = EmbedIndex::open(&dir);
    assert!(index.is_empty());
    let mut calls = 0usize;
    let notes =
        vec![NoteText::new("a.md", "sha-a", "alpha"), NoteText::new("b.md", "sha-b", "beta")];
    let report = index.update(&notes, &mut |_| {
        calls += 1;
        Ok(vec![1.0, 2.0, 3.0])
    });
    assert_eq!((report.added, report.updated, report.unchanged, report.embedded), (2, 0, 0, 2));
    assert_eq!(calls, 2);
    index.save().unwrap();

    let mut index = EmbedIndex::open(&dir);
    assert!(matches!(index.status(), IndexStatus::Loaded));
    assert_eq!(index.len(), 2);
    assert_eq!(index.dim(), 3);
    let mut calls = 0usize;
    let report = index.update(&notes, &mut |_| {
        calls += 1;
        Ok(vec![9.0, 9.0, 9.0])
    });
    assert_eq!(calls, 0, "unchanged hashes make no request");
    assert_eq!((report.unchanged, report.added, report.updated), (2, 0, 0));

    let changed = vec![
        NoteText::new("a.md", "sha-a", "alpha"),
        NoteText::new("b.md", "sha-b2", "beta changed"),
    ];
    let report = index.update(&changed, &mut |_| {
        calls += 1;
        Ok(vec![4.0, 5.0, 6.0])
    });
    assert_eq!(calls, 1);
    assert_eq!((report.updated, report.unchanged), (1, 1));
    assert_eq!(index.entry("b.md").unwrap().vector, vec![4.0, 5.0, 6.0]);

    let report = index.update(&changed[..1], &mut |_| unreachable!("nothing new to embed"));
    assert_eq!(report.removed, 1);
    assert_eq!(index.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn embed_index_keeps_old_vector_on_failure_and_rejects_bad_vectors() {
    use crate::embed::{EmbedIndex, NoteText};

    let dir = tmp_dir("embed-fail");
    let mut index = EmbedIndex::open(&dir);
    index.update(&[NoteText::new("a.md", "s1", "one")], &mut |_| Ok(vec![1.0, 0.0]));

    let report = index.update(&[NoteText::new("a.md", "s2", "two")], &mut |_| {
        Err("gateway down".into())
    });
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.requested(), 1);
    assert_eq!(index.entry("a.md").unwrap().sha256, "s1", "old entry kept");

    let report =
        index.update(&[NoteText::new("a.md", "s3", "three")], &mut |_| Ok(vec![1.0, 2.0, 3.0]));
    assert_eq!(report.failures.len(), 1, "dimension mismatch is a failure");

    let report = index.update(&[NoteText::new("a.md", "s4", "four")], &mut |_| Ok(Vec::new()));
    assert_eq!(report.failures.len(), 1, "empty vector is a failure");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn embed_index_damaged_files_fall_back_to_empty_index() {
    use crate::embed::{EmbedIndex, IndexStatus, MANIFEST_FILE, VECTORS_FILE};

    let dir = tmp_dir("embed-damaged");
    fs::write(dir.join(MANIFEST_FILE), "{ not json").unwrap();
    fs::write(dir.join(VECTORS_FILE), "junk").unwrap();
    let index = EmbedIndex::open(&dir);
    assert!(index.is_empty());
    assert!(matches!(index.status(), IndexStatus::Damaged(_)), "{:?}", index.status());

    let dir2 = tmp_dir("embed-version");
    fs::write(
        dir2.join(MANIFEST_FILE),
        r#"{"version":99,"model":"m","dim":2,"generation":1,"entries":[]}"#,
    )
    .unwrap();
    fs::write(dir2.join(VECTORS_FILE), "").unwrap();
    let index = EmbedIndex::open(&dir2);
    assert!(matches!(index.status(), IndexStatus::Damaged(_)));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&dir2);
}

#[test]
fn embed_index_model_change_resets_and_search_skips_bad_queries() {
    use crate::embed::{EmbedIndex, NoteText};

    let dir = tmp_dir("embed-model");
    let mut index = EmbedIndex::open(&dir);
    index.ensure_model("model-a");
    index.update(
        &[
            NoteText::new("a.md", "a", "a"),
            NoteText::new("b.md", "b", "b"),
            NoteText::new("c.md", "c", "c"),
        ],
        &mut |text| {
            Ok(match text {
                "a" => vec![1.0, 0.0],
                "b" => vec![0.0, 1.0],
                _ => vec![1.0, 1.0],
            })
        },
    );
    let hits = index.search_top_k(&[1.0, 0.0], 2);
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].rel, "a.md");
    assert!(hits[0].score > hits[1].score);
    assert!(index.search_top_k(&[1.0, 0.0, 0.0], 5).is_empty(), "dim mismatch skipped");
    assert!(index.search_top_k(&[], 5).is_empty());
    assert!(index.search_top_k(&[1.0, 0.0], 0).is_empty());

    assert!(!index.ensure_model("model-a"));
    assert!(!index.ensure_model(""));
    assert!(index.ensure_model("model-b"), "changing the model resets vectors");
    assert!(index.is_empty());
    assert_eq!(index.model(), "model-b");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn embedding_response_parser_and_client_redaction() {
    use crate::embed::{
        EmbeddingClient, build_embedding_request, friendly_http_error, friendly_transport_error,
        parse_embedding_response,
    };

    assert_eq!(
        parse_embedding_response(r#"{"data":[{"embedding":[1,2.5]}]}"#).unwrap(),
        vec![1.0, 2.5]
    );
    assert!(parse_embedding_response("not json").is_err());
    assert!(parse_embedding_response(r#"{"data":[]}"#).is_err());
    assert!(parse_embedding_response(r#"{"data":[{"embedding":[]}]}"#).is_err());
    assert!(parse_embedding_response(r#"{"data":[{"embedding":["x"]}]}"#).is_err());
    assert!(parse_embedding_response(r#"{"error":{"message":"nope"}}"#).unwrap_err().contains("nope"));

    let body = build_embedding_request("m", "hello");
    assert_eq!(body["model"], "m");
    assert_eq!(body["input"], "hello");

    let client = EmbeddingClient::new("http://127.0.0.1:1/v1", "sk-eval-embed-secret", "m");
    let debug = format!("{client:?}");
    assert!(!debug.contains("sk-eval-embed-secret"), "{debug}");
    assert!(debug.contains("已配置"));

    assert!(friendly_http_error(401, "unauthorized").contains("鉴权失败"));
    assert!(friendly_http_error(404, "").contains("接口不存在"));
    assert!(friendly_http_error(429, "").contains("限流"));
    assert!(friendly_transport_error("connection refused").contains("无法连接"));
    assert!(friendly_transport_error("operation timed out").contains("超时"));
}

// ---------------------------------------------------------------------------
// 4) Vision：数量/扩展名、路径穿越、大小/空文件/魔术数、请求体
// ---------------------------------------------------------------------------

#[test]
fn vision_rejects_too_many_images_and_bad_extensions() {
    use crate::ai_vision::{MAX_IMAGE_COUNT, VisionError, load_images};

    let root = tmp_dir("vision-count");
    let rels = vec!["a.png"; MAX_IMAGE_COUNT + 1];
    assert!(matches!(load_images(&root, &rels), Err(VisionError::TooManyImages { .. })));
    let err = load_images(&root, &["a.txt"]).unwrap_err();
    assert!(matches!(err, VisionError::UnsupportedExtension { .. }), "{err:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn vision_rejects_traversal_absolute_hidden_and_url_paths() {
    use crate::ai_vision::{VisionError, load_images};

    let root = tmp_dir("vision-paths");
    fs::create_dir_all(root.join(".hidden")).unwrap();
    fs::write(root.join(".hidden/a.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    assert!(matches!(load_images(&root, &["../outside.png"]), Err(VisionError::PathEscape { .. })));
    assert!(matches!(
        load_images(&root, &["/etc/passwd.png"]),
        Err(VisionError::PathNotRelative { .. })
    ));
    assert!(matches!(
        load_images(&root, &[".hidden/a.png"]),
        Err(VisionError::HiddenSegment { .. })
    ));
    assert!(matches!(
        load_images(&root, &["https://example.com/a.png"]),
        Err(VisionError::PathNotRelative { .. })
    ));
    assert!(matches!(load_images(&root, &["missing.png"]), Err(VisionError::NotFound { .. })));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn vision_enforces_size_non_empty_and_image_magic() {
    use crate::ai_vision::{MAX_IMAGE_BYTES, VisionError, load_images, parse_data_uri};

    let root = tmp_dir("vision-bytes");
    fs::write(root.join("big.png"), vec![0u8; (MAX_IMAGE_BYTES + 1) as usize]).unwrap();
    assert!(matches!(load_images(&root, &["big.png"]), Err(VisionError::TooLarge { .. })));
    fs::write(root.join("empty.png"), b"").unwrap();
    assert!(matches!(load_images(&root, &["empty.png"]), Err(VisionError::EmptyImage { .. })));
    fs::write(root.join("fake.png"), b"not a png").unwrap();
    assert!(matches!(load_images(&root, &["fake.png"]), Err(VisionError::NotAnImage { .. })));

    let png = b"\x89PNG\r\n\x1a\nEVAL-BYTES".to_vec();
    fs::write(root.join("ok.png"), &png).unwrap();
    let images = load_images(&root, &["ok.png"]).unwrap();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].mime, "image/png");
    assert!(images[0].data_uri.starts_with("data:image/png;base64,"));
    let (mime, bytes) = parse_data_uri(&images[0].data_uri).unwrap();
    assert_eq!(mime, "image/png");
    assert_eq!(bytes, png);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn vision_request_body_puts_text_first_then_images() {
    use crate::ai_vision::{
        ContentPart, PreparedImage, content_parts, user_message, vision_request_body,
    };

    let img = PreparedImage {
        rel: "a.png".into(),
        mime: "image/png".into(),
        bytes: vec![1, 2],
        data_uri: "data:image/png;base64,AQI=".into(),
    };
    let parts = content_parts("look", std::slice::from_ref(&img));
    assert_eq!(parts.len(), 2);
    assert!(matches!(&parts[0], ContentPart::Text { text } if text == "look"));
    assert!(matches!(&parts[1], ContentPart::ImageUrl { image_url } if image_url.url == img.data_uri));
    assert_eq!(content_parts("   ", &[]).len(), 0);

    let body = vision_request_body("vision-model", &parts, 99, 0.25);
    assert_eq!(body["model"], "vision-model");
    assert_eq!(body["stream"], true);
    assert_eq!(body["max_tokens"], 99);
    assert_eq!(body["temperature"], 0.25);
    assert_eq!(body["messages"][0]["role"], "user");
    assert_eq!(body["messages"][0]["content"].as_array().unwrap().len(), 2);
    let msg = user_message("hi", &[]);
    assert_eq!(msg["content"][0]["type"], "text");
}

// ---------------------------------------------------------------------------
// State-level contracts without HTTP: layout persistence, preview default,
// saved views, vision staging, apply preview accept / cancel / copy
// ---------------------------------------------------------------------------

#[test]
fn layout_switch_through_state_persists_and_syncs_panel_widths() {
    use crate::layout::{LayoutConfig, layout_path};

    let root = tmp_dir("layout-state");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    assert_eq!(s.active_layout_name(), "workbench");

    assert!(s.set_layout("reading"));
    assert_eq!(s.active_layout_name(), "reading");
    assert_eq!(s.left_width, 220.0);
    assert_eq!(s.right_width, 360.0);
    assert!(layout_path(&app_dir).is_file());
    assert_eq!(LayoutConfig::load(&app_dir).active_name(), "reading");

    let before = fs::read(layout_path(&app_dir)).unwrap();
    assert!(!s.set_layout("does-not-exist"));
    assert_eq!(s.active_layout_name(), "reading");
    assert_eq!(fs::read(layout_path(&app_dir)).unwrap(), before, "invalid name changes nothing");

    std::thread::sleep(std::time::Duration::from_millis(10));
    let mut cfg = LayoutConfig::load(&app_dir);
    assert!(cfg.set_active("studio"));
    cfg.save(&app_dir).unwrap();
    assert!(s.reload_layout_config(), "external edit reloads on focus");
    assert_eq!(s.active_layout_name(), "studio");
    assert_eq!(s.left_width, 220.0);
    assert_eq!(s.right_width, 380.0);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn opening_existing_note_defaults_to_preview_without_writing() {
    let root = tmp_dir("preview-default");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("existing.md"), "# Existing\n\ncontent\n").unwrap();
    fs::write(vault.join("empty.md"), "").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();

    let mut s = app_state(&app_dir, &vault, &Config::default());
    let before = fs::read(vault.join("existing.md")).unwrap();
    s.open_note("existing.md");
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Preview);
    assert_eq!(fs::read(vault.join("existing.md")).unwrap(), before, "preview must not write");
    s.open_note("empty.md");
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit, "empty note opens for editing");
    let created = s.new_note().expect("new note");
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit, "new note opens for editing");
    assert!(vault.join(created).is_file());

    // Opting out restores the old behaviour.
    let mut cfg = Config::default();
    cfg.open_existing_in_preview = false;
    let mut s = app_state(&app_dir, &vault, &cfg);
    s.open_note("existing.md");
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit);

    // A daily note is created fresh and opens in edit mode.
    s.open_daily();
    assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn saved_views_state_queries_bad_json_and_keeps_vault_files() {
    let root = tmp_dir("views-state");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("meeting.md"), "# Meeting\nagenda\n").unwrap();
    fs::write(vault.join("other.md"), "# Other\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());

    let id = s.add_saved_view("Meetings", "meeting", None, None).unwrap();
    assert_eq!(s.saved_views().len(), 1);
    assert!(s.open_saved_view(&id));
    assert_eq!(s.view_results(&id), vec!["meeting.md"]);
    assert_eq!(s.active_view().unwrap().name, "Meetings");
    s.clear_active_view();
    assert!(s.active_view().is_none());

    let files: Vec<String> = fs::read_dir(&vault)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(files.len(), 2, "views.json stays in .runenote: {files:?}");
    assert!(vault.join(".runenote/views.json").is_file());
    assert!(!crate::sync::syncable_rel(".runenote/views.json"), "views.json is never synced");

    // Corrupt file: reload falls back to an empty store, never panics, notes intact.
    fs::write(vault.join(".runenote/views.json"), "{broken").unwrap();
    s.load_views_for_vault();
    assert!(s.saved_views().is_empty());
    assert_eq!(s.view_results("whatever"), Vec::<String>::new());
    assert_eq!(fs::read_dir(&vault).unwrap().count(), 3, "2 notes + .runenote");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn vision_role_disabled_stages_nothing_and_confirmation_reads_no_image() {
    let root = tmp_dir("vision-state");
    let vault = root.join("vault");
    fs::create_dir_all(vault.join("assets")).unwrap();
    fs::write(vault.join("assets/pic.png"), b"\x89PNG\r\n\x1a\n").unwrap();
    fs::write(vault.join("note.md"), "# Note\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("note.md");

    assert!(!s.ask_ai_view_image("assets/pic.png"), "vision model is empty");
    assert!(s.ai_pending.is_none());
    assert!(s.ai.messages.is_empty());
    assert!(
        s.toast.as_deref().unwrap_or("").contains("不会发送请求"),
        "toast: {:?}",
        s.toast
    );

    s.config.ai.vision.model = "vision-model".into();
    assert!(s.ask_ai_view_image("assets/pic.png"));
    assert!(s.pending_ai().unwrap().action.summary_text().contains("看图"));
    assert!(s.ai.messages.is_empty(), "nothing is sent before confirmation");
    s.cancel_pending_ai();
    assert!(s.ai_pending.is_none());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_preview_state_rejects_empty_error_and_out_of_range() {
    let root = tmp_dir("apply-state");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\nbody\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("note.md");
    s.ai.messages = vec![
        AiMessage::assistant("real answer"),
        AiMessage::assistant(""),
        AiMessage::error("boom"),
        AiMessage::user("question"),
    ];

    assert!(!s.preview_append_ai_message(999), "out of range");
    assert!(!s.preview_append_ai_message(1), "empty answer");
    assert!(!s.preview_append_ai_message(2), "error answer");
    assert!(!s.preview_append_ai_message(3), "user message");
    assert!(s.apply_preview.is_none());
    assert!(!s.preview_replace_ai_message(0, 999, 1000), "out of range");
    assert!(!s.preview_insert_link("", 0, 0), "empty target");
    assert!(s.apply_preview.is_none());
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), b"# Note\n\nbody\n");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_confirm_cancel_and_copy_write_only_on_confirm() {
    let root = tmp_dir("apply-write");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\nbody\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("note.md");
    s.ai.messages = vec![AiMessage::assistant("answer text")];
    let before = fs::read(vault.join("note.md")).unwrap();

    assert!(s.preview_append_ai_message(0));
    let proposed = s.pending_apply().unwrap().preview.proposed().to_string();
    s.cancel_apply_preview();
    assert!(s.pending_apply().is_none());
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), before);
    assert!(!s.active_tab().unwrap().dirty);

    assert!(s.preview_append_ai_message(0));
    assert!(s.copy_apply_preview_text());
    assert_eq!(s.clipboard_copy.as_deref(), Some(proposed.as_str()));
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), before, "copy does not write");
    assert!(!s.active_tab().unwrap().dirty);

    assert!(s.confirm_apply_preview());
    let after = fs::read_to_string(vault.join("note.md")).unwrap();
    assert_eq!(after, proposed, "written content matches the preview");
    assert!(!s.active_tab().unwrap().dirty, "saved after apply");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn replace_selection_preview_cancel_and_confirm() {
    let root = tmp_dir("replace-selection");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\n紫水晶在这里\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut s = app_state(&app_dir, &vault, &Config::default());
    s.open_note("note.md");
    s.set_mode(EditorMode::Edit);
    s.ai.messages = vec![AiMessage::assistant("AMETHYST")];

    let text = s.editor.text.clone();
    let start = text.find("紫水晶").unwrap();
    let end = start + "紫水晶".len();
    s.editor.set_selection(start, end);
    assert!(s.preview_replace_selection_ai_message(0));
    s.cancel_apply_preview();
    assert_eq!(
        fs::read_to_string(vault.join("note.md")).unwrap(),
        "# Note\n\n紫水晶在这里\n"
    );

    s.editor.set_selection(start, end);
    assert!(s.preview_replace_selection_ai_message(0));
    let proposed = s.pending_apply().unwrap().preview.proposed().to_string();
    assert!(s.confirm_apply_preview());
    assert_eq!(fs::read_to_string(vault.join("note.md")).unwrap(), proposed);
    assert!(proposed.contains("AMETHYST"));
    assert!(!proposed.contains("紫水晶"));
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// UI harness: settings controls exist and act, links panel renders all four
// sections and converts a mention only through the diff confirmation
// ---------------------------------------------------------------------------

#[test]
fn settings_layout_and_ai_controls_are_wired() {
    let root = tmp_dir("settings-ui");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("a.md"), "# A\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut rt = runtime_for(&app_dir, &vault, &Config::default());
    rt.update(|s, _| {
        s.settings_open = true;
        s.settings_section = crate::state::SettingsSection::General;
    });
    rt.frame(0.0);
    for key in [
        "layout-preset-workbench",
        "layout-preset-reading",
        "layout-preset-studio",
        "layout-left-visible",
        "layout-left-width",
        "layout-center-mode",
        "views-count",
    ] {
        assert!(rt.find(key).is_some(), "missing layout/views control {key}");
    }

    rt.click("layout-preset-reading");
    rt.frame(0.0);
    assert_eq!(rt.state.active_layout_name(), "reading");
    assert!(!rt.state.effective_layout().left.visible);
    assert!(crate::layout::layout_path(&app_dir).is_file(), "preset switch persists layouts.json");
    // The width stepper is rendered (its buttons may sit below the visible scroll area;
    // the state path for width changes is covered by layout_switch_through_state_*).
    assert!(rt.find("layout-left-width-inc").is_some());
    assert!(rt.find("layout-left-width-dec").is_some());

    rt.update(|s, _| s.settings_section = crate::state::SettingsSection::Ai);
    rt.frame(0.0);
    for key in [
        "settings-ai-confirm-before-send",
        "settings-ai-embedding-base-url",
        "settings-ai-embedding-key",
        "settings-ai-embedding-model",
        "settings-ai-vision-base-url",
        "settings-ai-vision-key",
        "settings-ai-vision-model",
    ] {
        assert!(rt.find(key).is_some(), "missing AI control {key}");
    }
    assert!(rt.state.config.ai.confirm_before_send);
    // The switch sits below the visible scroll area, so drive its exact handler
    // (apply_ai_settings_from_edits) instead of synthesizing a clipped click.
    rt.update(|s, _| {
        s.edits.ai_confirm_before_send = false;
        s.edits.ai_embedding_model.text = "embed-x".into();
        s.edits.ai_embedding_api_key.text = "k-embed-eval".into();
        s.edits.ai_vision_base_url.text = "http://vision.example/v1".into();
        s.apply_ai_settings_from_edits();
    });
    assert!(!rt.state.config.ai.confirm_before_send, "switch state reaches the config");
    assert_eq!(rt.state.config.ai.embedding.model, "embed-x");
    assert_eq!(rt.state.config.ai.vision.base_url, "http://vision.example/v1");
    let persisted = crate::state::load_config(&app_dir);
    assert!(!persisted.ai.confirm_before_send, "and persists");
    assert_eq!(persisted.ai.embedding.model, "embed-x");
    let text = crate::ai_config_text(&app_dir);
    assert!(!text.contains("k-embed-eval"), "key leaked into CLI text: {text}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn links_panel_renders_four_sections_and_converts_a_mention_after_confirm() {
    let root = tmp_dir("links-ui");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("Alpha.md"), "[[Beta]]\n").unwrap();
    fs::write(vault.join("Beta.md"), "alpha mention here\n").unwrap();
    fs::write(vault.join("Gamma.md"), "[[Alpha]] and [[Beta]]\n").unwrap();
    fs::write(vault.join("Delta.md"), "[[Beta]]\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut rt = runtime_for(&app_dir, &vault, &Config::default());
    rt.update(|s, _| {
        s.open_note("Alpha.md");
        s.right_tab = crate::state::RightTab::Backlinks;
    });
    rt.frame(0.0);
    assert!(rt.find("links-panel").is_some(), "links page renders");
    assert!(rt.find("links-out-0").is_some(), "outgoing item");
    assert!(rt.find("links-backlink-0").is_some(), "backlink item");
    assert!(rt.find("links-mention-0").is_some(), "unlinked mention item");
    assert!(rt.find("links-related-0").is_some(), "related item");

    // Opening an outgoing link switches the active note.
    rt.click("links-out-0");
    rt.frame(0.0);
    assert_eq!(rt.state.active_tab().unwrap().note_path, "Beta.md");

    // Back to Alpha and convert the mention: preview first, cancel writes nothing.
    rt.update(|s, _| s.open_note("Alpha.md"));
    rt.frame(0.0);
    let beta_before = fs::read(vault.join("Beta.md")).unwrap();
    rt.click("links-mention-link-0");
    rt.frame(0.0);
    assert!(rt.state.apply_preview.is_some(), "conversion stages a diff preview");
    assert_eq!(fs::read(vault.join("Beta.md")).unwrap(), beta_before, "nothing written yet");
    rt.click("ai-apply-cancel");
    rt.frame(0.0);
    assert!(rt.state.apply_preview.is_none());
    assert_eq!(fs::read(vault.join("Beta.md")).unwrap(), beta_before);

    rt.update(|s, _| s.open_note("Alpha.md"));
    rt.frame(0.0);
    rt.click("links-mention-link-0");
    rt.frame(0.0);
    rt.click("ai-apply-confirm");
    rt.frame(0.0);
    let beta_after = fs::read_to_string(vault.join("Beta.md")).unwrap();
    assert!(beta_after.contains("[[Alpha.md]]"), "{beta_after}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn apply_ui_card_cancel_copy_and_confirm() {
    let root = tmp_dir("apply-ui");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("note.md"), "# Note\n\nbody\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut rt = runtime_for(&app_dir, &vault, &Config::default());
    rt.update(|s, _| {
        s.open_note("note.md");
        s.right_tab = crate::state::RightTab::Ai;
        s.ai.messages = vec![AiMessage::assistant("ui answer")];
    });
    rt.frame(0.0);
    let before = fs::read(vault.join("note.md")).unwrap();

    rt.click("ai-append-0");
    rt.frame(0.0);
    assert!(rt.state.apply_preview.is_some());
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), before);
    rt.click("ai-apply-copy");
    rt.frame(0.0);
    // poll drains clipboard_copy to the OS clipboard, so assert the user-facing toast.
    assert!(rt.state.toast.as_deref().unwrap_or("").contains("已复制"), "{:?}", rt.state.toast);
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), before, "copy does not write");

    rt.click("ai-apply-cancel");
    rt.frame(0.0);
    assert!(rt.state.apply_preview.is_none());
    assert_eq!(fs::read(vault.join("note.md")).unwrap(), before);
    assert!(!rt.state.active_tab().unwrap().dirty, "cancel leaves the tab clean");

    rt.click("ai-append-0");
    rt.frame(0.0);
    let proposed = rt.state.pending_apply().unwrap().preview.proposed().to_string();
    rt.click("ai-apply-confirm");
    rt.frame(0.0);
    assert_eq!(fs::read_to_string(vault.join("note.md")).unwrap(), proposed);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn ai_config_cli_json_and_check_never_print_any_role_key() {
    use crate::state::{AiConfig as StateAiConfig, AiRoleSettings};

    let dir = tmp_dir("ai-config-cli");
    let cfg = Config {
        ai: StateAiConfig {
            base_url: "http://127.0.0.1:3435/v1".into(),
            api_key: "k-chat-eval".into(),
            model: "chat-model".into(),
            embedding: AiRoleSettings {
                base_url: String::new(),
                api_key: "k-embed-eval".into(),
                model: "embed-model".into(),
            },
            vision: AiRoleSettings {
                base_url: "http://127.0.0.1:3436/v1".into(),
                api_key: "k-vision-eval".into(),
                model: "vision-model".into(),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    crate::state::save_config(&dir, &cfg).unwrap();
    let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    let json = crate::ai_config_json(&dir).expect("json summary");
    let text = crate::ai_config_text(&dir);
    for key in ["k-chat-eval", "k-embed-eval", "k-vision-eval"] {
        assert!(!json.contains(key), "{key} leaked into JSON: {json}");
        assert!(!text.contains(key), "{key} leaked into text: {text}");
    }
    assert_eq!(crate::ai_config_cli(&args(&["--check"]), &dir), 0);

    // Wrong types are tolerated per field; the CLI still exits 0 and prints no key.
    fs::write(
        crate::state::config_path(&dir),
        r#"{"ai":{"base_url":42,"api_key":"k-chat-eval","embedding":"bad","vision":{"model":9}}}"#,
    )
    .unwrap();
    let json = crate::ai_config_json(&dir).unwrap();
    assert!(!json.contains("k-chat-eval"), "{json}");
    assert_eq!(crate::ai_config_cli(&args(&["--check"]), &dir), 0, "bad types fall back, warnings only");

    fs::write(
        crate::state::config_path(&dir),
        r#"{"ai":{"base_url":"not-a-url","model":"m"}}"#,
    )
    .unwrap();
    assert_eq!(crate::ai_config_cli(&args(&["--check"]), &dir), 1, "invalid config is non-zero");
    assert_eq!(crate::ai_config_cli(&args(&["--json"]), &dir), 0, "--json alone exits 0");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn damaged_embedding_index_falls_back_to_keyword_related() {
    use crate::embed::{MANIFEST_FILE, VECTORS_FILE};
    use crate::links::RelatedSource;
    use crate::state::EmbedIndexStatus;

    let root = tmp_dir("embed-damaged-state");
    let vault = root.join("vault");
    fs::create_dir_all(&vault).unwrap();
    fs::write(vault.join("A.md"), "[[B]]\n").unwrap();
    fs::write(vault.join("B.md"), "# B\n").unwrap();
    fs::write(vault.join("C.md"), "[[B]]\n").unwrap();
    let app_dir = root.join("app");
    fs::create_dir_all(&app_dir).unwrap();
    let mut cfg = Config::default();
    cfg.ai.embedding.model = "embed-model".into();
    let mut s = app_state(&app_dir, &vault, &cfg);

    // A corrupt index must degrade to an empty index, never a panic.
    let dir = crate::state::embed_index_dir(&app_dir, &vault);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(MANIFEST_FILE), "{ broken").unwrap();
    fs::write(dir.join(VECTORS_FILE), "junk").unwrap();
    s.open_note("A.md");
    assert!(s.ensure_embed_index());
    assert!(matches!(s.embed_index.status, EmbedIndexStatus::Damaged(_)), "{:?}", s.embed_index.status);
    assert_eq!(s.embedding_index_len(), 0);

    let related = s.related_notes_current(5);
    assert!(related.iter().any(|r| r.rel == "C.md"), "keyword fallback still works: {related:?}");
    assert!(related.iter().all(|r| r.source == RelatedSource::Keyword), "{related:?}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn layout_cli_with_bad_json_falls_back_and_exit_codes_hold() {
    let dir = tmp_dir("layout-cli");
    let path = crate::layout::layout_path(&dir);
    fs::write(&path, "{ broken").unwrap();
    let args = |items: &[&str]| items.iter().map(|s| s.to_string()).collect::<Vec<_>>();

    assert_eq!(crate::layout_cli(&args(&["--list"]), &dir), 0, "bad JSON still lists the fallback");
    assert_eq!(crate::layout_cli(&args(&["--json"]), &dir), 0);
    assert!(
        crate::layout::LayoutConfig::load(&dir)
            .notes()
            .iter()
            .any(|n| n.contains("不是有效的布局 JSON"))
    );
    assert_eq!(crate::layout_cli(&args(&["--use", "nope"]), &dir), 1);
    assert_eq!(crate::layout_cli(&args(&["--use"]), &dir), 2);
    assert_eq!(crate::layout_cli(&args(&["--use", "reading"]), &dir), 0);
    let reloaded = crate::layout::LayoutConfig::load(&dir);
    assert_eq!(reloaded.active_name(), "reading");
    assert!(reloaded.notes().is_empty(), "switching rewrites a valid file: {:?}", reloaded.notes());
    let _ = fs::remove_dir_all(&dir);
}
