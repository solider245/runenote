//! Plain state types, configuration IO and app-data directory resolution.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

// Image helpers live in `src/assets.rs`. The explicit path keeps the file at the
// crate root without touching `src/main.rs`, which this lane does not own.
#[path = "assets.rs"]
pub mod assets;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemePref {
    System,
    Light,
    Dark,
}

impl Default for ThemePref {
    fn default() -> Self {
        ThemePref::System
    }
}

impl ThemePref {
    pub fn resolve(self, system_dark: bool) -> bool {
        match self {
            ThemePref::System => system_dark,
            ThemePref::Light => false,
            ThemePref::Dark => true,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ThemePref::System => "System",
            ThemePref::Light => "Light",
            ThemePref::Dark => "Dark",
        }
    }
}

/// `ai.embedding` / `ai.vision`: the optional per-role override block (v0.4.0).
///
/// Empty `base_url` / `api_key` mean 「继承顶层」, an empty `model` means 「未启用」
/// — exactly the rules [`crate::ai_config::RoleConfig`] implements. This mirror
/// keeps plain `String` fields so the Settings form and older `config.json`
/// files keep working without a conversion at every call site.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiRoleSettings {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
}

impl AiRoleSettings {
    fn from_module(role: &crate::ai_config::RoleConfig) -> Self {
        Self {
            base_url: role.base_url.clone(),
            api_key: role.api_key.as_str().to_string(),
            model: role.model.clone(),
        }
    }

    fn to_module(&self) -> crate::ai_config::RoleConfig {
        crate::ai_config::RoleConfig::new(self.base_url.clone(), self.api_key.clone(), self.model.clone())
    }
}

/// `config.json`'s `ai` section (v0.4.0): the chat fields from v0.3.x plus the
/// `embedding` / `vision` slots and the pre-send confirmation switch.
///
/// Parsing, inheritance, redaction and validation all live in
/// [`crate::ai_config`]; this type is the state-layer mirror that keeps the field
/// names and types the rest of the app already uses (`api_key: String`, …).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct AiConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub max_tokens: u32,
    /// Sampling temperature (0–2); clamped on read.
    pub temperature: f32,
    /// Pre-send confirmation (default `true`). Turning it off never turns off the
    /// apply-before-write diff confirmation.
    pub confirm_before_send: bool,
    /// Embedding slot (semantic index / related notes).
    pub embedding: AiRoleSettings,
    /// Vision slot (explicit 「让 AI 看这张图」 only).
    pub vision: AiRoleSettings,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self::from_module(crate::ai_config::AiConfig::default())
    }
}

impl<'de> Deserialize<'de> for AiConfig {
    /// Tolerant: a wrong type in one field falls back to that field's safe default
    /// instead of discarding the whole `config.json`. Unknown fields are ignored.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        Ok(Self::from_value(&value))
    }
}

impl AiConfig {
    /// The pure config view behind role resolution and validation.
    pub fn to_module(&self) -> crate::ai_config::AiConfig {
        crate::ai_config::AiConfig {
            base_url: self.base_url.clone(),
            api_key: crate::ai_config::ApiKey::new(self.api_key.clone()),
            model: self.model.clone(),
            max_tokens: self.max_tokens,
            temperature: self.temperature,
            confirm_before_send: self.confirm_before_send,
            embedding: self.embedding.to_module(),
            vision: self.vision.to_module(),
        }
    }

    /// Mirror a module config back into the state type.
    pub fn from_module(cfg: crate::ai_config::AiConfig) -> Self {
        Self {
            base_url: cfg.base_url,
            api_key: cfg.api_key.as_str().to_string(),
            model: cfg.model,
            max_tokens: cfg.max_tokens,
            temperature: cfg.temperature,
            confirm_before_send: cfg.confirm_before_send,
            embedding: AiRoleSettings::from_module(&cfg.embedding),
            vision: AiRoleSettings::from_module(&cfg.vision),
        }
    }

    /// Tolerant parse of a JSON `ai` value (bad types → safe per-field defaults).
    pub fn from_value(value: &serde_json::Value) -> Self {
        Self::from_module(crate::ai_config::AiConfig::from_value(value))
    }

    /// Effective config of `role` (field inheritance applied; `model` never inherits).
    pub fn role(&self, role: crate::ai_config::AiRole) -> crate::ai_config::ResolvedRole {
        self.to_module().role(role)
    }

    /// Redacted summary of all three roles (never contains a key).
    pub fn redacted_roles(&self) -> [crate::ai_config::RedactedRole; 3] {
        self.to_module().redacted_roles()
    }

    /// Validation report (see [`crate::ai_config::validate`]).
    pub fn validate(&self) -> crate::ai_config::ValidationReport {
        crate::ai_config::validate(&self.to_module())
    }

    /// `max_tokens` as used by requests: 0 falls back to the default, huge values clamp.
    pub fn effective_max_tokens(&self) -> u32 {
        crate::ai_config::clamp_max_tokens(self.max_tokens)
    }

    /// `temperature` as used by requests: non-finite falls back, out-of-range clamps.
    pub fn effective_temperature(&self) -> f32 {
        crate::ai_config::clamp_temperature(self.temperature)
    }
}

/// Default content size of the main window (what a fresh config opens at).
pub const WINDOW_DEFAULT_SIZE: (f32, f32) = (1280.0, 800.0);
/// Smallest content size the window may be restored to (`AppSpec::min_size`).
pub const WINDOW_MIN_SIZE: (f32, f32) = (960.0, 600.0);
/// Upper bound for a restored size when no display information is available: keeps a
/// corrupt config from asking for an absurd surface.
pub const WINDOW_MAX_SIZE: (f32, f32) = (16384.0, 16384.0);

/// Saved main-window geometry. `x`/`y` are the outer top-left in logical desktop points and
/// stay `None` until the window has actually been placed once, so an old config (or a first
/// launch) opens wherever the platform puts a new window instead of at `(0, 0)`.
/// `w`/`h` are the content size in logical points.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WindowConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    pub w: f32,
    pub h: f32,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self { x: None, y: None, w: WINDOW_DEFAULT_SIZE.0, h: WINDOW_DEFAULT_SIZE.1 }
    }
}

/// A finite, strictly positive length, or `None`.
fn positive(v: f32) -> Option<f32> {
    (v.is_finite() && v > 0.0).then_some(v)
}

/// `size` with each non-finite / non-positive axis replaced from `fallback`.
pub fn sanitize_window_size(size: (f32, f32), fallback: (f32, f32)) -> (f32, f32) {
    (
        positive(size.0).unwrap_or(fallback.0),
        positive(size.1).unwrap_or(fallback.1),
    )
}

fn overlap(a: [f32; 4], b: [f32; 4]) -> f32 {
    let w = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let h = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

fn point_in(p: (f32, f32), area: [f32; 4]) -> bool {
    p.0 >= area[0] && p.0 <= area[0] + area[2] && p.1 >= area[1] && p.1 <= area[1] + area[3]
}

/// The display work area that should own `rect` (`[x, y, w, h]`): the one containing its
/// top-left, else the one it overlaps most, else the nearest by centre distance.
fn best_work_area(rect: [f32; 4], areas: &[[f32; 4]]) -> Option<[f32; 4]> {
    let valid: Vec<[f32; 4]> = areas
        .iter()
        .copied()
        .filter(|a| a.iter().all(|v| v.is_finite()) && a[2] > 0.0 && a[3] > 0.0)
        .collect();
    if valid.is_empty() {
        return None;
    }
    if let Some(area) = valid.iter().find(|a| point_in((rect[0], rect[1]), **a)) {
        return Some(*area);
    }
    let (mut best, mut best_overlap) = (valid[0], overlap(rect, valid[0]));
    for area in &valid[1..] {
        let ov = overlap(rect, *area);
        if ov > best_overlap {
            best = *area;
            best_overlap = ov;
        }
    }
    if best_overlap > 0.0 {
        return Some(best);
    }
    let center_dist = |a: &[f32; 4]| {
        let (cx, cy) = (a[0] + a[2] / 2.0, a[1] + a[3] / 2.0);
        (rect[0] - cx).powi(2) + (rect[1] - cy).powi(2)
    };
    valid.into_iter().min_by(|a, b| {
        center_dist(a).partial_cmp(&center_dist(b)).unwrap_or(std::cmp::Ordering::Equal)
    })
}

/// Clamps a saved window frame `[x, y, w, h]` (logical points) to a usable size and to the
/// work area of the display it belongs to. Negative origins are valid (secondary displays
/// left of / above the primary). With no work areas the size is still sanitized and clamped
/// to [`WINDOW_MIN_SIZE`], but the origin is kept.
pub fn clamp_window_frame(frame: [f32; 4], min: (f32, f32), work_areas: &[[f32; 4]]) -> [f32; 4] {
    let min = sanitize_window_size(min, WINDOW_MIN_SIZE);
    let (mut w, mut h) = sanitize_window_size((frame[2], frame[3]), WINDOW_DEFAULT_SIZE);
    w = w.max(min.0);
    h = h.max(min.1);
    let x = if frame[0].is_finite() { frame[0] } else { 0.0 };
    let y = if frame[1].is_finite() { frame[1] } else { 0.0 };
    let Some(area) = best_work_area([x, y, w, h], work_areas) else {
        return [x, y, w, h];
    };
    // Never shrink below the app minimum, even on a display smaller than it.
    w = w.min(area[2].max(min.0));
    h = h.min(area[3].max(min.1));
    let clamp_axis = |v: f32, lo: f32, hi: f32| if hi <= lo { lo } else { v.clamp(lo, hi) };
    let x = clamp_axis(x, area[0], area[0] + area[2] - w);
    let y = clamp_axis(y, area[1], area[1] + area[3] - h);
    [x, y, w, h]
}

impl WindowConfig {
    /// Saved outer origin in logical points, when both axes are usable.
    pub fn position(&self) -> Option<(f32, f32)> {
        match (self.x, self.y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => Some((x, y)),
            _ => None,
        }
    }

    /// Content size, sanitized and clamped to `min` / `max` (max is raised to `min` when it
    /// would be smaller). Used for the initial `AppSpec` size and for restores.
    pub fn size_or(&self, min: (f32, f32), max: Option<(f32, f32)>) -> (f32, f32) {
        let min = sanitize_window_size(min, WINDOW_MIN_SIZE);
        let (mut w, mut h) = sanitize_window_size((self.w, self.h), WINDOW_DEFAULT_SIZE);
        w = w.max(min.0);
        h = h.max(min.1);
        if let Some(max) = max {
            let max = sanitize_window_size(max, WINDOW_MAX_SIZE);
            w = w.min(max.0.max(min.0));
            h = h.min(max.1.max(min.1));
        }
        (w, h)
    }

    /// The saved frame clamped into the display work areas, or `None` when no position was
    /// saved yet (old config / first launch).
    pub fn clamped_frame(&self, min: (f32, f32), work_areas: &[[f32; 4]]) -> Option<[f32; 4]> {
        let (x, y) = self.position()?;
        Some(clamp_window_frame([x, y, self.w, self.h], min, work_areas))
    }

    /// Records a frame reported by the window system. Non-finite or non-positive frames are
    /// ignored; returns whether anything changed.
    pub fn record_frame(&mut self, frame: [f32; 4]) -> bool {
        if !frame.iter().all(|v| v.is_finite()) || frame[2] <= 0.0 || frame[3] <= 0.0 {
            return false;
        }
        let next = WindowConfig {
            x: Some(frame[0]),
            y: Some(frame[1]),
            w: frame[2],
            h: frame[3],
        };
        if *self == next {
            return false;
        }
        *self = next;
        true
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SyncConfig {
    pub enabled: bool,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
    /// Propagate a local delete to the bucket (off by default: deleting a note never
    /// removes the remote copy).
    pub delete_remote: bool,
    /// `runenote serve` base URL (e.g. `http://127.0.0.1:8787`). Non-empty switches sync to
    /// Hub mode and the S3 fields are ignored.
    pub hub_url: String,
    /// Bearer token for the hub (`RUNENOTE_HUB_TOKEN` overrides it when set).
    pub hub_token: String,
    /// Propagate deletions to/from the hub. Off by default (conservative: deletions stay local).
    pub hub_delete: bool,
    /// Vault-relative glob patterns (`*`, `?`, `**`) excluded from sync in both directions.
    pub ignore: Vec<String>,
    /// Minutes between automatic sync runs; `0` (the default) only syncs at startup/manually.
    pub interval_minutes: u32,
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            region: "auto".into(),
            bucket: String::new(),
            prefix: "runenote/".into(),
            access_key: String::new(),
            secret_key: String::new(),
            delete_remote: false,
            hub_url: String::new(),
            hub_token: String::new(),
            hub_delete: false,
            ignore: Vec::new(),
            interval_minutes: 0,
        }
    }
}

impl SyncConfig {
    pub fn effective_endpoint(&self) -> String {
        std::env::var("RUNENOTE_S3_ENDPOINT")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| self.endpoint.clone())
    }
    /// Hub sync is selected purely by `hub_url` being non-empty.
    pub fn hub_mode(&self) -> bool {
        !self.hub_url.trim().is_empty()
    }
    pub fn effective_hub_token(&self) -> String {
        std::env::var(crate::hub::TOKEN_ENV)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| self.hub_token.clone())
    }
    pub fn hub_configured(&self) -> bool {
        self.hub_mode() && !self.effective_hub_token().trim().is_empty()
    }
    pub fn s3_configured(&self) -> bool {
        !self.effective_endpoint().trim().is_empty()
            && !self.bucket.trim().is_empty()
            && !self.access_key.trim().is_empty()
            && !self.secret_key.trim().is_empty()
    }
    pub fn configured(&self) -> bool {
        if self.hub_mode() {
            self.hub_configured()
        } else {
            self.s3_configured()
        }
    }

    /// 当前生效的同步模式，与 `configured()` 同一套判定：Hub（hub_url 非空且口令可用）、
    /// S3（endpoint/bucket/ak/sk 均非空），否则未配置。只用于界面徽标/摘要展示。
    pub fn sync_mode(&self) -> SyncMode {
        if self.hub_mode() {
            if self.hub_configured() {
                SyncMode::Hub
            } else {
                SyncMode::Unconfigured
            }
        } else if self.s3_configured() {
            SyncMode::S3
        } else {
            SyncMode::Unconfigured
        }
    }
}

/// 同步区的模式徽标：Hub / S3 / 未配置。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SyncMode {
    #[default]
    Unconfigured,
    Hub,
    S3,
}

impl SyncMode {
    pub fn label(self) -> &'static str {
        match self {
            SyncMode::Hub => "Hub",
            SyncMode::S3 => "S3",
            SyncMode::Unconfigured => "未配置",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct NotifyConfig {
    pub enabled: bool,
    pub bot_token: String,
    pub chat_id: String,
    /// Sync completed successfully.
    pub on_sync: bool,
    /// Sync failed (newer field, defaults on).
    pub on_sync_fail: bool,
    /// AI request failed (default off).
    pub on_ai_error: bool,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bot_token: String::new(),
            chat_id: String::new(),
            on_sync: true,
            on_sync_fail: true,
            on_ai_error: false,
        }
    }
}

/// Env override for the Telegram bot token; a non-empty value wins over `config.notify`.
pub const TG_BOT_TOKEN_ENV: &str = "RUNENOTE_TG_BOT_TOKEN";

/// Env token wins only when it is non-empty; otherwise the configured token is used.
/// Pure so it can be tested without touching the process environment.
pub fn pick_bot_token(config: &str, env: Option<&str>) -> String {
    match env.map(str::trim).filter(|v| !v.is_empty()) {
        Some(v) => v.to_string(),
        None => config.trim().to_string(),
    }
}

impl NotifyConfig {
    pub fn api_base() -> String {
        std::env::var("RUNENOTE_TG_API_BASE")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "https://api.telegram.org".into())
    }
    /// `RUNENOTE_TG_BOT_TOKEN` (non-empty) overrides the token from config.
    pub fn effective_bot_token(&self) -> String {
        let env = std::env::var(TG_BOT_TOKEN_ENV).ok();
        pick_bot_token(&self.bot_token, env.as_deref())
    }
    /// Copy with the effective token, for the send paths (never logged or toasted).
    pub fn with_effective_token(&self) -> Self {
        let mut cfg = self.clone();
        cfg.bot_token = self.effective_bot_token();
        cfg
    }
    pub fn ready(&self) -> bool {
        self.enabled
            && !self.effective_bot_token().is_empty()
            && !self.chat_id.trim().is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GitConfig {
    pub auto_commit: bool,
    /// Auto-commit debounce after a save, in seconds.
    pub debounce_secs: f64,
    /// Commit message template; `{note}` and `{time}` are substituted.
    pub commit_template: String,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            auto_commit: false,
            debounce_secs: 2.0,
            commit_template: crate::git::DEFAULT_COMMIT_TEMPLATE.to_string(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UpdateConfig {
    /// Auto-check the manifest shortly after startup.
    pub enabled: bool,
    /// Manifest JSON URL (`https://...`); empty disables checks.
    pub url: String,
}

impl Default for UpdateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            url: "https://github.com/solider245/runenote/releases/latest/download/latest.json".into(),
        }
    }
}

/// Default body-search hit cap (`search.max_hits`).
pub const DEFAULT_SEARCH_MAX_HITS: usize = crate::search::DEFAULT_MAX_HITS;
/// Sidebar rows rendered per page: the first page is 30 hits, 「显示更多」 adds another.
pub const SEARCH_PAGE: usize = 30;
/// Completed queries kept for instant re-answers (LRU, keyed by query + max_hits).
pub const SEARCH_CACHE_LEN: usize = 8;
/// Supported upper bound for `search.max_hits`.
pub const SEARCH_MAX_HITS_LIMIT: usize = crate::search::MAX_HITS_LIMIT;
/// Debounce before the background search-index warm-up runs: absorbs a burst of saves,
/// short enough that the index is hot again before the next keystroke.
pub const SEARCH_WARM_DEBOUNCE_SECS: f64 = 0.3;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SearchConfig {
    /// Maximum number of body-search hits (clamped to `1..=SEARCH_MAX_HITS_LIMIT`).
    pub max_hits: usize,
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self { max_hits: DEFAULT_SEARCH_MAX_HITS }
    }
}

impl SearchConfig {
    /// `max_hits` clamped into the supported range, applied wherever the cap is used.
    pub fn effective_max_hits(&self) -> usize {
        self.max_hits.clamp(1, SEARCH_MAX_HITS_LIMIT)
    }
}

// --- P1 多笔记：相关笔记检索设置 ----------------------------------------------

/// Where related-note retrieval looks: the whole vault or the active note's folder tree.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AiSearchScope {
    /// Every note in the vault (default).
    #[default]
    Vault,
    /// The directory of the active note and everything under it; falls back to the vault
    /// when no note is open.
    CurrentFolder,
}

impl AiSearchScope {
    /// Short Chinese label for the AI panel / Settings.
    pub fn label(self) -> &'static str {
        match self {
            AiSearchScope::Vault => "全库",
            AiSearchScope::CurrentFolder => "当前文件夹",
        }
    }
}

/// How many related notes one request attaches at most.
pub const AI_SEARCH_TOP_K_MIN: usize = 1;
pub const AI_SEARCH_TOP_K_MAX: usize = 20;
/// Characters kept from one related note.
pub const AI_SEARCH_SNIPPET_MIN: usize = 100;
pub const AI_SEARCH_SNIPPET_MAX: usize = 4_000;
/// Characters kept for the whole `# Related Notes` section.
pub const AI_SEARCH_TOTAL_MIN: usize = 200;
pub const AI_SEARCH_TOTAL_MAX: usize = 20_000;

/// P1 settings for the local related-note retrieval (`config.json` → `ai_search`).
/// Old config files simply omit it and get [`Default`]; every value is clamped at load and
/// at use, so a hand-edited file can never request an absurd retrieval.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AiSearchConfig {
    /// Attach related notes to an ordinary custom question automatically (default on).
    pub auto_attach: bool,
    /// Retrieval scope for both auto-attach and the 「查笔记」 button.
    pub scope: AiSearchScope,
    /// Maximum notes attached per request.
    pub top_k: usize,
    /// Maximum characters per note snippet.
    pub snippet_chars: usize,
    /// Maximum characters for the whole related-notes section.
    pub total_chars: usize,
}

impl Default for AiSearchConfig {
    fn default() -> Self {
        Self {
            auto_attach: true,
            scope: AiSearchScope::Vault,
            top_k: crate::ai::RELATED_TOP_K,
            snippet_chars: crate::ai::RELATED_SNIPPET_CHARS,
            total_chars: crate::ai::RELATED_TOTAL_CHARS,
        }
    }
}

impl AiSearchConfig {
    pub fn effective_top_k(&self) -> usize {
        self.top_k.clamp(AI_SEARCH_TOP_K_MIN, AI_SEARCH_TOP_K_MAX)
    }

    pub fn effective_snippet_chars(&self) -> usize {
        self.snippet_chars.clamp(AI_SEARCH_SNIPPET_MIN, AI_SEARCH_SNIPPET_MAX)
    }

    pub fn effective_total_chars(&self) -> usize {
        self.total_chars.clamp(AI_SEARCH_TOTAL_MIN, AI_SEARCH_TOTAL_MAX)
    }

    /// Clamped copy written back after loading `config.json`.
    pub fn sanitized(&self) -> Self {
        Self {
            auto_attach: self.auto_attach,
            scope: self.scope,
            top_k: self.effective_top_k(),
            snippet_chars: self.effective_snippet_chars(),
            total_chars: self.effective_total_chars(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub vault_path: Option<String>,
    pub theme: ThemePref,
    pub ai: AiConfig,
    pub window: WindowConfig,
    pub sync: SyncConfig,
    pub notify: NotifyConfig,
    pub git: GitConfig,
    pub update: UpdateConfig,
    pub search: SearchConfig,
    /// P1: related-note retrieval settings (auto attach, scope, budgets).
    pub ai_search: AiSearchConfig,
    pub left_width: f32,
    pub right_width: f32,
    pub autosave: bool,
    /// 新建笔记自动命名：开启后，首次保存仍叫「未命名…md」的笔记时，按首行 `# 标题`
    /// 重命名为 slug + `.md`；关闭则保持旧行为（#49）。
    pub auto_rename_untitled_notes: bool,
    /// v0.4.0: 打开「已有内容的笔记」时默认进入预览（看为主、改为辅）。关闭后所有笔记
    /// 都以编辑模式打开（旧行为）。空笔记 / 新建 / 每日笔记始终进编辑模式。
    pub open_existing_in_preview: bool,
    /// Editor font size in points.
    pub editor_font_size: f32,
    /// Editor line height in points.
    pub editor_line_height: f32,
    /// Vault-relative path of the note that was active when the app last ran.
    pub last_note: Option<String>,
    /// v0.3.8: 最近使用的 Vault（规范化绝对路径，最新在前、去重、上限
    /// [`RECENT_VAULTS_LEN`]）；旧 config.json 没有这一项时从空列表开始。
    pub recent_vaults: Vec<String>,
    /// v0.5.0 首次引导是否已跳过/完成。旧 config.json 没有这一项时 serde 默认
    /// `false`：老用户启动会看到一次引导，跳过/完成后写回 `true`，不再弹出。
    /// 引导状态只落 `config.json`，从不写 vault。
    pub onboarding_done: bool,
}

/// Editor font presets offered in Settings → General (small, default, large, extra large).
pub const EDITOR_FONT_PRESETS: &[(&str, f32, f32)] = &[
    ("小", 12.0, 16.0),
    ("中", 13.0, 17.5),
    ("大", 15.0, 20.0),
    ("特大", 18.0, 24.0),
];

/// 编辑器字号的合理范围与步长（⌘+ / ⌘- / ⌘0 快捷键，#75）。
pub const EDITOR_FONT_SIZE_MIN: f32 = 10.0;
pub const EDITOR_FONT_SIZE_MAX: f32 = 28.0;
pub const EDITOR_FONT_SIZE_STEP: f32 = 1.0;

impl Default for Config {
    fn default() -> Self {
        Self {
            vault_path: None,
            theme: ThemePref::System,
            ai: AiConfig::default(),
            window: WindowConfig::default(),
            sync: SyncConfig::default(),
            notify: NotifyConfig::default(),
            git: GitConfig::default(),
            update: UpdateConfig::default(),
            search: SearchConfig::default(),
            ai_search: AiSearchConfig::default(),
            left_width: 260.0,
            right_width: 320.0,
            autosave: true,
            auto_rename_untitled_notes: false,
            open_existing_in_preview: true,
            editor_font_size: 13.0,
            editor_line_height: 17.5,
            last_note: None,
            recent_vaults: Vec::new(),
            onboarding_done: false,
        }
    }
}

/// `RUNENOTE_APP_DIR` override, else the per-OS app data directory:
/// macOS `~/Library/Application Support/RuneNote/`, Linux `~/.config/runenote/`,
/// Windows `%APPDATA%\RuneNote\`.
pub fn app_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("RUNENOTE_APP_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    let home = std::env::var("HOME")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("USERPROFILE").ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| ".".into());
    #[cfg(target_os = "macos")]
    {
        return PathBuf::from(home).join("Library/Application Support/RuneNote");
    }
    #[cfg(target_os = "windows")]
    {
        let base = std::env::var("APPDATA")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&home).join("AppData/Roaming"));
        return base.join("RuneNote");
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        PathBuf::from(home).join(".config/runenote")
    }
}

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join("config.json")
}
pub fn mcp_path(dir: &Path) -> PathBuf {
    dir.join("mcp.json")
}
/// Persisted last-test summary per MCP server (#31); separate from the user-owned `mcp.json`.
pub fn mcp_state_path(dir: &Path) -> PathBuf {
    dir.join("mcp-state.json")
}
pub fn skills_dir(dir: &Path) -> PathBuf {
    dir.join("skills")
}
pub fn sync_state_path(dir: &Path) -> PathBuf {
    dir.join("sync-state.json")
}

/// Per-note AI conversations (`{ "<note-rel>": [AiMessage, …] }`), stored inside the vault
/// so every device sharing it (Syncthing) sees the same chats. `.runenote` is a dotted
/// directory, so the vault scan and sync skip it like `.obsidian` / `.git`.
pub fn ai_chats_path(vault_root: &Path) -> PathBuf {
    vault_root.join(".runenote").join("ai-chats.json")
}

/// Pre-vault location (`app_dir/ai-chats.json`). Only read once to migrate an existing
/// installation; the old file is left untouched.
pub fn legacy_ai_chats_path(app_dir: &Path) -> PathBuf {
    app_dir.join("ai-chats.json")
}

/// Messages kept per note; the oldest are dropped so one long chat cannot grow the file
/// without bound.
pub const AI_CHAT_MAX_MESSAGES: usize = 200;

/// Conversation key used while no note is open. The empty string is never a valid note rel,
/// so this cannot collide with a real note and the chat is not lost when all tabs close.
pub const AI_CHAT_UNBOUND_KEY: &str = "";

/// Vault folder 「导出对话到笔记」 writes plain Markdown into (synced like any note).
pub const AI_CHAT_EXPORT_DIR: &str = "AI对话";

/// Reveal `target` in the OS file manager (`open` / `explorer` / `xdg-open`). The spawn is
/// fire-and-forget; only a failure to launch the launcher itself is reported.
pub fn open_in_file_manager(target: &Path) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(target)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法启动文件管理器（{program}）: {e}"))
}

pub fn load_config(dir: &Path) -> Config {
    // #89: a config left group/world-readable (older versions, manual edits, sync tools)
    // is tightened once on load. Best effort so a read-only file never blocks startup.
    tighten_private_permissions(&config_path(dir), dir);
    tighten_private_permissions(&mcp_path(dir), dir);
    let Ok(text) = fs::read_to_string(config_path(dir)) else { return Config::default() };
    match serde_json::from_str::<Config>(&text) {
        // P1: a hand-edited ai_search block is clamped on load, never trusted as-is.
        Ok(mut cfg) => {
            cfg.ai_search = cfg.ai_search.sanitized();
            cfg
        }
        Err(e) => {
            // The `ai` section parses field-by-field, so a failure here means another
            // section has a bad type: keep the safe defaults but say so in the log.
            crate::log::log_line(dir, &format!("config.json 解析失败（{e}），已回退默认配置"));
            Config::default()
        }
    }
}

/// If `path` is group/world readable, chmod it back to 0600 and note it once in the log.
/// Missing, non-Unix or unchangeable files are silently ignored.
fn tighten_private_permissions(path: &Path, log_dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = fs::metadata(path) else { return };
        if !meta.is_file() {
            return;
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 == 0 {
            return;
        }
        if fs::set_permissions(path, fs::Permissions::from_mode(0o600)).is_err() {
            return;
        }
        crate::log::log_line(
            log_dir,
            &format!("已收紧文件权限 {} {mode:03o} -> 600", path.display()),
        );
    }
    #[cfg(not(unix))]
    {
        let _ = (path, log_dir);
    }
}

/// Write a file readable/writable only by the current user (0600 on Unix). Used for
/// files that can contain credentials (config.json, mcp.json).
///
/// Atomic (#87): the payload lands in a sibling `*.tmp` first and is then renamed over the
/// target, so a crash, a full disk or a killed process can never truncate an existing config.
pub fn write_private_file(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = temp_sibling(path);
    write_private_file_direct(&tmp, data)?;
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Sibling temp path used by [`write_private_file`] (same directory, so `rename` is atomic).
fn temp_sibling(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    let tmp = format!("{name}.{}.tmp", std::process::id());
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(tmp),
        _ => PathBuf::from(tmp),
    }
}

fn write_private_file_direct(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // `OpenOptionsExt::mode` only applies when the file is created, so tighten an
        // existing file *before* the payload is written into it (#82).
        f.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(data)?;
    f.flush()?;
    Ok(())
}

pub fn save_config(dir: &Path, cfg: &Config) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let text = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    write_private_file(&config_path(dir), text.as_bytes()).map_err(|e| e.to_string())
}

/// Drop empty placeholder bubbles and keep only the newest [`AI_CHAT_MAX_MESSAGES`].
fn sanitize_ai_messages(messages: &mut Vec<AiMessage>) {
    messages.retain(|m| !m.content.is_empty() || !m.reasoning.is_empty() || m.error);
    if messages.len() > AI_CHAT_MAX_MESSAGES {
        messages.drain(..messages.len() - AI_CHAT_MAX_MESSAGES);
    }
}

/// Read `<vault_root>/.runenote/ai-chats.json`. A missing file, invalid JSON or one broken
/// conversation is silently ignored, so a damaged file never blocks startup or loses the
/// other notes' chats.
pub fn load_ai_chats(vault_root: &Path) -> BTreeMap<String, Vec<AiMessage>> {
    let path = ai_chats_path(vault_root);
    // Keep any permission warning inside the hidden store dir: never write a log into the
    // vault root, where it would show up as a note.
    let log_dir = path.parent().unwrap_or(vault_root);
    load_ai_chats_file(&path, log_dir)
}

fn load_ai_chats_file(path: &Path, log_dir: &Path) -> BTreeMap<String, Vec<AiMessage>> {
    tighten_private_permissions(path, log_dir);
    let Ok(text) = fs::read_to_string(path) else { return BTreeMap::new() };
    let Ok(serde_json::Value::Object(entries)) = serde_json::from_str(&text) else {
        return BTreeMap::new();
    };
    let mut chats = BTreeMap::new();
    for (key, value) in entries {
        let Ok(mut messages) = serde_json::from_value::<Vec<AiMessage>>(value) else { continue };
        sanitize_ai_messages(&mut messages);
        if !messages.is_empty() {
            chats.insert(key, messages);
        }
    }
    chats
}

/// Load a vault's chats, seeding it from the pre-vault `app_dir/ai-chats.json` the first
/// time: only when the vault store does not exist yet and the old file has usable chats.
/// The legacy file is left in place (a copy, never a move), and an existing vault store is
/// never overwritten.
fn load_ai_chats_with_legacy_migration(
    vault_root: &Path,
    app_dir: &Path,
) -> BTreeMap<String, Vec<AiMessage>> {
    let target = ai_chats_path(vault_root);
    // Never create the vault root just to migrate: a missing default vault must still go
    // through `create_default_vault` (welcome/guide notes) on the normal open path.
    if vault_root.is_dir() && !target.exists() {
        let legacy = legacy_ai_chats_path(app_dir);
        if legacy.exists() {
            let chats = load_ai_chats_file(&legacy, app_dir);
            if !chats.is_empty() && save_ai_chats(vault_root, &chats).is_ok() {
                return chats;
            }
        }
    }
    load_ai_chats(vault_root)
}

/// Atomically write `<vault_root>/.runenote/ai-chats.json` (creating `.runenote`) with
/// owner-only permissions (0600 on Unix).
pub fn save_ai_chats(
    vault_root: &Path,
    chats: &BTreeMap<String, Vec<AiMessage>>,
) -> Result<(), String> {
    let path = ai_chats_path(vault_root);
    let dir = path.parent().unwrap_or(vault_root);
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let cleaned: BTreeMap<String, Vec<AiMessage>> = chats
        .iter()
        .filter_map(|(key, messages)| {
            let mut messages = messages.clone();
            sanitize_ai_messages(&mut messages);
            (!messages.is_empty()).then(|| (key.clone(), messages))
        })
        .collect();
    let text = serde_json::to_string_pretty(&cleaned).map_err(|e| e.to_string())?;
    write_private_file(&path, text.as_bytes()).map_err(|e| e.to_string())
}

/// First free name for an exported conversation: `AI对话/<stem>.md`, else
/// `AI对话/<stem>-<YYYYMMDD-HHMMSS>.md`, then a `-2`, `-3`, … counter. Only checked
/// against the vault root; the caller still writes through [`vault::write_note`].
fn unique_ai_export_rel(root: &Path, stem: &str) -> String {
    let base = format!("{AI_CHAT_EXPORT_DIR}/{stem}.md");
    if !root.join(&base).exists() {
        return base;
    }
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let stamped = format!("{AI_CHAT_EXPORT_DIR}/{stem}-{stamp}.md");
    if !root.join(&stamped).exists() {
        return stamped;
    }
    for n in 2..1000 {
        let rel = format!("{AI_CHAT_EXPORT_DIR}/{stem}-{stamp}-{n}.md");
        if !root.join(&rel).exists() {
            return rel;
        }
    }
    format!("{AI_CHAT_EXPORT_DIR}/{stem}-{}-{stamp}.md", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_file_permissions_are_owner_only_on_unix() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("runenote-perm-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            save_config(&dir, &Config::default()).unwrap();
            let mode = fs::metadata(config_path(&dir)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[cfg(unix)]
    #[test]
    fn writing_over_an_existing_world_readable_file_tightens_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("runenote-perm-rewrite-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secret.json");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        write_private_file_direct(&path, b"new payload").unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "an existing file must be tightened, not just new ones");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new payload");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn loading_config_tightens_loose_permissions_and_logs_once() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("runenote-perm-load-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut cfg = Config::default();
        cfg.theme = ThemePref::Dark;
        fs::write(config_path(&dir), serde_json::to_string(&cfg).unwrap()).unwrap();
        fs::set_permissions(config_path(&dir), fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(mcp_path(&dir), "{}").unwrap();
        fs::set_permissions(mcp_path(&dir), fs::Permissions::from_mode(0o640)).unwrap();

        assert_eq!(load_config(&dir), cfg);
        for p in [config_path(&dir), mcp_path(&dir)] {
            let mode = fs::metadata(&p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{} should be tightened", p.display());
        }
        let log = fs::read_to_string(crate::log::log_path(&dir)).unwrap();
        assert!(log.contains("config.json"), "{log}");
        assert!(log.contains("mcp.json"), "{log}");

        // A second load sees 0600 and must not append more lines.
        let before = log.len();
        let _ = load_config(&dir);
        let after = fs::read_to_string(crate::log::log_path(&dir)).unwrap();
        assert_eq!(after.len(), before, "no log spam: {after}");

        // An unreadable/unwritable app dir must never make loading fail.
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        let _ = load_config(&dir);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_round_trip_preserves_all_fields() {
        let mut cfg = Config::default();
        cfg.vault_path = Some("/tmp/vault".into());
        cfg.theme = ThemePref::Dark;
        cfg.ai.api_key = "k".into();
        cfg.sync.enabled = true;
        cfg.sync.endpoint = "http://127.0.0.1:9".into();
        cfg.notify.chat_id = "42".into();
        cfg.git.auto_commit = true;
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn missing_config_file_uses_defaults() {
        let dir = std::env::temp_dir().join(format!("runenote-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cfg = load_config(&dir);
        assert_eq!(cfg.ai.base_url, "https://api.openai.com/v1");
        assert_eq!(cfg.ai.max_tokens, 4096);
        assert_eq!(cfg.left_width, 260.0);
        assert!(cfg.autosave);
        assert_eq!(cfg.sync.prefix, "runenote/");
    }

    #[test]
    fn save_then_load_config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("runenote-cfg2-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut cfg = Config::default();
        cfg.theme = ThemePref::Light;
        cfg.notify.on_ai_error = true;
        save_config(&dir, &cfg).unwrap();
        assert_eq!(load_config(&dir), cfg);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn theme_pref_resolves() {
        assert!(ThemePref::Dark.resolve(false));
        assert!(!ThemePref::Light.resolve(true));
        assert!(ThemePref::System.resolve(true));
        assert!(!ThemePref::System.resolve(false));
    }

    #[test]
    fn partial_config_json_keeps_defaults() {
        let cfg: Config = serde_json::from_str(r#"{"theme":"dark","notify":{"on_ai_error":true}}"#).unwrap();
        assert_eq!(cfg.theme, ThemePref::Dark);
        assert!(cfg.notify.on_ai_error);
        assert!(cfg.notify.on_sync);
        assert!(cfg.autosave);
    }

    #[test]
    fn window_config_default_has_no_position() {
        let win = WindowConfig::default();
        assert_eq!(win.position(), None);
        assert_eq!(win.size_or(WINDOW_MIN_SIZE, None), WINDOW_DEFAULT_SIZE);
        // No position saved: nothing to restore, so the platform keeps placing the window.
        assert_eq!(win.clamped_frame(WINDOW_MIN_SIZE, &[[0.0, 0.0, 1920.0, 1080.0]]), None);
    }

    #[test]
    fn legacy_window_json_deserializes_with_default_position() {
        // v0.2 configs only had w/h (or no window block at all).
        let cfg: Config = serde_json::from_str(r#"{"window":{"w":1024.0,"h":768.0}}"#).unwrap();
        assert_eq!(cfg.window.x, None);
        assert_eq!(cfg.window.y, None);
        assert_eq!((cfg.window.w, cfg.window.h), (1024.0, 768.0));

        let cfg: Config = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(cfg.window, WindowConfig::default());

        // Untouched configs keep serializing without the optional keys.
        let text = serde_json::to_string(&Config::default()).unwrap();
        assert!(!text.contains(r#""x":"#), "{text}");
        assert!(!text.contains(r#""y":"#), "{text}");
    }

    #[test]
    fn window_size_is_sanitized_and_clamped() {
        let mut win = WindowConfig::default();
        win.w = f32::NAN;
        win.h = -5.0;
        assert_eq!(win.size_or(WINDOW_MIN_SIZE, None), WINDOW_DEFAULT_SIZE);
        win.w = 100.0;
        win.h = 100.0;
        assert_eq!(win.size_or(WINDOW_MIN_SIZE, None), WINDOW_MIN_SIZE);
        win.w = 9000.0;
        win.h = 9000.0;
        assert_eq!(win.size_or(WINDOW_MIN_SIZE, Some((1920.0, 1080.0))), (1920.0, 1080.0));
        // A max below the minimum never shrinks the window under the app minimum.
        assert_eq!(win.size_or(WINDOW_MIN_SIZE, Some((100.0, 100.0))), WINDOW_MIN_SIZE);
    }

    #[test]
    fn window_frame_clamps_into_its_display() {
        let primary = [0.0, 0.0, 1920.0, 1080.0];
        // Slightly off the right/bottom edge: pulled back fully on screen.
        let clamped = clamp_window_frame([1800.0, 900.0, 1280.0, 800.0], WINDOW_MIN_SIZE, &[primary]);
        assert_eq!(clamped, [640.0, 280.0, 1280.0, 800.0]);
        // Bigger than the display: size shrinks to the work area.
        let clamped = clamp_window_frame([10.0, 10.0, 3000.0, 2000.0], WINDOW_MIN_SIZE, &[primary]);
        assert_eq!(clamped, [0.0, 0.0, 1920.0, 1080.0]);
    }

    #[test]
    fn window_frame_stays_on_secondary_display() {
        // Secondary display left of the primary: negative x is a valid origin.
        let primary = [0.0, 0.0, 1920.0, 1080.0];
        let secondary = [-2560.0, 0.0, 2560.0, 1440.0];
        let clamped = clamp_window_frame([-2000.0, 100.0, 1280.0, 800.0], WINDOW_MIN_SIZE, &[primary, secondary]);
        assert_eq!(clamped, [-2000.0, 100.0, 1280.0, 800.0]);
        // A frame on the unplugged secondary display lands on the remaining one.
        let clamped = clamp_window_frame([-5000.0, -5000.0, 1280.0, 800.0], WINDOW_MIN_SIZE, &[primary]);
        assert_eq!(clamped, [0.0, 0.0, 1280.0, 800.0]);
    }

    #[test]
    fn window_frame_roundtrips_through_json() {
        let mut win = WindowConfig::default();
        assert!(win.record_frame([-120.0, 48.0, 1440.0, 900.0]));
        // Same frame again: no change, no rewrite.
        assert!(!win.record_frame([-120.0, 48.0, 1440.0, 900.0]));
        assert_eq!(win.position(), Some((-120.0, 48.0)));
        let text = serde_json::to_string(&win).unwrap();
        let back: WindowConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back, win);
        // Garbage from a broken platform report never replaces a good frame.
        assert!(!win.record_frame([f32::NAN, 0.0, 0.0, -1.0]));
        assert_eq!(win.position(), Some((-120.0, 48.0)));
    }

    #[test]
    fn telegram_env_token_overrides_config_only_when_non_empty() {
        assert_eq!(pick_bot_token("cfg-token", Some("env-token")), "env-token");
        assert_eq!(pick_bot_token("cfg-token", Some("   ")), "cfg-token", "blank env does not override");
        assert_eq!(pick_bot_token("cfg-token", None), "cfg-token");
        assert_eq!(pick_bot_token(" cfg ", Some(" env ")), "env");
        assert_eq!(pick_bot_token("", None), "");
    }

    #[test]
    fn sync_ignore_and_interval_survive_config_round_trip() {
        let mut cfg = Config::default();
        cfg.sync.ignore = vec!["*.tmp".into(), "drafts/**".into()];
        cfg.sync.interval_minutes = 15;
        let text = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&text).unwrap();
        assert_eq!(back.sync.ignore, cfg.sync.ignore);
        assert_eq!(back.sync.interval_minutes, 15);
        // Older configs without the fields keep safe defaults (sync everything, manual only).
        let old: Config = serde_json::from_str(r#"{"sync":{"enabled":true}}"#).unwrap();
        assert!(old.sync.ignore.is_empty());
        assert_eq!(old.sync.interval_minutes, 0);
    }

    // --- #75 editor font size clamps ------------------------------------------

    #[test]
    fn editor_font_size_default_is_within_range() {
        assert!(
            EDITOR_FONT_SIZE_MIN <= Config::default().editor_font_size
                && Config::default().editor_font_size <= EDITOR_FONT_SIZE_MAX
        );
    }

    #[test]
    fn adjust_editor_font_size_clamps_and_persists() {
        let mut s = AppState::setup(PathBuf::from("/tmp/runenote-test-font"), None);
        s.adjust_editor_font_size(EDITOR_FONT_SIZE_STEP);
        assert_eq!(s.config.editor_font_size, 14.0);
        // 上限：再加 20 应该卡在 28
        for _ in 0..20 {
            s.adjust_editor_font_size(EDITOR_FONT_SIZE_STEP);
        }
        assert_eq!(s.config.editor_font_size, EDITOR_FONT_SIZE_MAX);
        // 下限：再减 40 应该卡在 10
        for _ in 0..40 {
            s.adjust_editor_font_size(-EDITOR_FONT_SIZE_STEP);
        }
        assert_eq!(s.config.editor_font_size, EDITOR_FONT_SIZE_MIN);
        // ⌘0 回到默认 13 pt
        s.adjust_editor_font_size(0.0);
        assert_eq!(s.config.editor_font_size, Config::default().editor_font_size);
    }

    // --- #76 sync mode badge logic --------------------------------------------

    #[test]
    fn sync_mode_hub_when_configured() {
        let mut cfg = SyncConfig::default();
        cfg.hub_url = "http://127.0.0.1:8787".into();
        cfg.hub_token = "tok".into();
        assert_eq!(cfg.sync_mode(), SyncMode::Hub);
    }

    #[test]
    fn sync_mode_s3_when_configured() {
        let mut cfg = SyncConfig::default();
        cfg.endpoint = "http://127.0.0.1:9000".into();
        cfg.bucket = "b".into();
        cfg.access_key = "ak".into();
        cfg.secret_key = "sk".into();
        assert_eq!(cfg.sync_mode(), SyncMode::S3);
    }

    #[test]
    fn sync_mode_unconfigured_when_partial() {
        let mut cfg = SyncConfig::default();
        cfg.hub_url = "http://127.0.0.1:8787".into(); // hub_url 非空但无口令
        assert_eq!(cfg.sync_mode(), SyncMode::Unconfigured);
        let mut cfg = SyncConfig::default();
        cfg.endpoint = "http://x".into(); // 只有 endpoint
        assert_eq!(cfg.sync_mode(), SyncMode::Unconfigured);
    }

    #[test]
    fn sync_mode_default_is_unconfigured() {
        assert_eq!(SyncConfig::default().sync_mode(), SyncMode::Unconfigured);
    }

    #[test]
    fn sync_mode_labels() {
        assert_eq!(SyncMode::Hub.label(), "Hub");
        assert_eq!(SyncMode::S3.label(), "S3");
        assert_eq!(SyncMode::Unconfigured.label(), "未配置");
    }

    // --- #80 reset settings section -------------------------------------------

    #[test]
    fn reset_settings_section_general_restores_only_general_fields() {
        let mut s = AppState::setup(PathBuf::from("/tmp/runenote-test-reset"), None);
        s.config.editor_font_size = 20.0;
        s.config.left_width = 999.0;
        s.config.theme = ThemePref::Light;
        s.reset_settings_section(SettingsSection::General);
        assert_eq!(s.config.editor_font_size, Config::default().editor_font_size);
        assert_eq!(s.config.left_width, Config::default().left_width);
        assert_eq!(s.config.theme, Config::default().theme);
        // 其他分区不受影响（AI base_url 未动）
        assert_eq!(s.config.ai.base_url, AiConfig::default().base_url);
    }

    #[test]
    fn reset_settings_section_ai_restores_only_ai_fields() {
        let mut s = AppState::setup(PathBuf::from("/tmp/runenote-test-reset-ai"), None);
        s.config.ai.model = "custom-model".into();
        s.config.ai.max_tokens = 9999;
        s.config.editor_font_size = 24.0; // 不受 AI 重置影响
        s.reset_settings_section(SettingsSection::Ai);
        assert_eq!(s.config.ai.model, AiConfig::default().model);
        assert_eq!(s.config.ai.max_tokens, AiConfig::default().max_tokens);
        assert_eq!(s.config.editor_font_size, 24.0);
    }

    #[test]
    fn reset_settings_section_sync_restores_only_sync_fields() {
        let mut s = AppState::setup(PathBuf::from("/tmp/runenote-test-reset-sync"), None);
        s.config.sync.enabled = true;
        s.config.sync.hub_url = "http://x".into();
        s.config.editor_font_size = 24.0;
        s.reset_settings_section(SettingsSection::Sync);
        assert_eq!(s.config.sync, SyncConfig::default());
        assert_eq!(s.config.editor_font_size, 24.0);
    }

    #[test]
    fn reset_settings_section_plugins_clears_unsaved_edits_only() {
        let mut s = AppState::setup(PathBuf::from("/tmp/runenote-test-reset-plugins"), None);
        s.plugin_config_edits.insert("demo:key".into(), TextEdit::new("value"));
        s.reset_settings_section(SettingsSection::Plugins);
        assert!(s.plugin_config_edits.is_empty());
        assert_eq!(s.config.editor_font_size, Config::default().editor_font_size);
    }

    #[test]
    fn reset_settings_section_about_is_noop() {
        let mut s = AppState::setup(PathBuf::from("/tmp/runenote-test-reset-about"), None);
        let before = s.config.clone();
        s.reset_settings_section(SettingsSection::About);
        assert_eq!(s.config, before, "About reset must leave all config fields unchanged");
    }
}

// ---------------------------------------------------------------------------
// Application state
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rune::{El, TextEdit};

use crate::ai::{AiMessage, AiTask};
use crate::mcp::{self, McpServer, McpStatus};
use crate::search::{self, SearchHit};
use crate::skills::{self, Skill};
use crate::sync::{self, SyncManifest, SyncReport, SyncSlot};
use crate::vault::{self, NoteMeta, Vault};

pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RUNE_PINNED_REV: &str = "6751b5f0a1494b9456f996237a08401c044f8633";

/// ⌘O 空查询时最多展示的最近打开笔记数（session 级，不持久化）。
pub const QUICK_OPEN_RECENT_LEN: usize = 5;
/// 搜索历史最多保留的最近查询数（session 级，不持久化）。
pub const SEARCH_RECENT_LEN: usize = 5;
/// v0.3.8: 最近使用的 Vault 最多保留的条目数（持久化在 config.json 的 `recent_vaults`）。
pub const RECENT_VAULTS_LEN: usize = 12;
/// v0.3.8: Vault 切换弹窗里「打开其他 Vault…」的系统文件夹选择器标题。
pub const VAULT_PICKER_TITLE: &str = "选择 Vault 文件夹";
/// 侧栏文件树每页最多渲染的行数（#65）；「显示更多」每次再加一页。
pub const TREE_PAGE_SIZE: usize = 500;
/// 首屏扫描每帧最多检查的目录项数（#69）：大库分帧走完，不卡住一帧。
pub const SCAN_ENTRIES_PER_FRAME: usize = 2000;
/// v0.4.0: 一个虚拟视图最多返回的笔记数（侧栏列表上限，避免 8k 库一次塞满 UI）。
pub const SAVED_VIEW_RESULT_LIMIT: usize = 200;
/// v0.4.0: 语义相关笔记的余弦 top-k 候选数（合并关键词兜底前）。
pub const SEMANTIC_RELATED_K: usize = 12;
/// v0.5: 打开/切换笔记后，`last_note` 落盘前的防抖秒数（窗口关闭时立即落盘）。
pub const LAST_NOTE_SAVE_DEBOUNCE_SECS: f64 = 1.0;
/// v0.6.1 startup-smooth: vault 安装后 `config.json` 延迟写入的防抖秒数
/// （首帧不再同步写盘；关窗时仍立即落盘）。
pub const CONFIG_SAVE_DELAY_SECS: f64 = 0.25;
/// v0.5: 打开/切换笔记总耗时超过这个毫秒数才写一行计时日志（不写正文）。
pub const OPEN_SLOW_MS: u128 = 16;
/// v0.5: 后台链接图构建每读这么多篇笔记让出一次，减轻 SMB 大库的 I/O 突发。
pub const LINKS_BUILD_YIELD_EVERY: usize = 128;
/// v0.5: 每次让出的时长；8126 篇 ≈ 63 次 ≈ 126ms，远小于整轮 46s。
pub const LINKS_BUILD_YIELD_MS: u64 = 2;

/// v23 open-fast: the first preview paint after an open/switch is deferred once (a
/// skeleton frame plus a repaint request) when the visible source is at least this big.
/// Below it the Markdown render is cheap enough that a skeleton would only flicker.
pub const PREVIEW_FIRST_PAINT_DEFER_BYTES: usize = 16 * 1024;
/// v23 open-fast: notes at or above this size never auto-render their preview. They show
/// a loading skeleton with an explicit 「渲染预览」 action instead, so switching to a
/// 455 KB note cannot freeze the UI for 0.8–3 s.
pub const PREVIEW_LARGE_BYTES: usize = 256 * 1024;
/// v23 open-fast: how many recently opened notes are prefetched into the body cache.
pub const PREFETCH_RECENT_NOTES: usize = 8;
/// v23 open-fast: neighbours of the active note prefetched from the scanned list.
pub const PREFETCH_VISIBLE_RADIUS: usize = 6;
/// v23 open-fast: hard cap on prefetch reads per scheduling round.
pub const PREFETCH_BATCH: usize = 12;
/// v23 open-fast: prefetch worker threads (never more than this reading at once).
pub const PREFETCH_MAX_THREADS: usize = 2;

/// Set by the `on_ready` hook once the first frame is on screen, so `poll` knows it may run the
/// deferred vault scan (#71). Headless/test runs never set it and fall back to a short delay.
static UI_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn mark_ui_ready() {
    UI_READY.store(true, std::sync::atomic::Ordering::SeqCst);
}

pub fn ui_ready() -> bool {
    UI_READY.load(std::sync::atomic::Ordering::SeqCst)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Notes,
    Mcp,
    Skills,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RightTab {
    Ai,
    Outline,
    Backlinks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorMode {
    Edit,
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchMode {
    Title,
    Body,
}

/// File-tree ordering (#8): by name (default) or newest-modified first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeSort {
    Name,
    Recent,
}

impl Default for TreeSort {
    fn default() -> Self {
        TreeSort::Name
    }
}

impl TreeSort {
    pub fn label(self) -> &'static str {
        match self {
            TreeSort::Name => "名称",
            TreeSort::Recent => "最近修改",
        }
    }
    pub fn toggled(self) -> Self {
        match self {
            TreeSort::Name => TreeSort::Recent,
            TreeSort::Recent => TreeSort::Name,
        }
    }
}

/// Keyboard shortcut cheat sheet shown by the `keys-help` dialog (#83).
pub const KEYS_HELP: &[(&str, &str)] = &[
    ("⌘K / ⌘P", "命令面板"),
    ("⌘O", "快速切换笔记"),
    ("⌘⇧O", "切换 Vault"),
    ("⌘F", "笔记内查找"),
    ("⌘T", "新建笔记"),
    ("⌘⇧V", "从剪贴板新建"),
    ("⌘D", "打开 / 新建今天的每日笔记"),
    ("⌘S", "保存当前笔记"),
    ("⌘E", "编辑 / 预览切换"),
    ("⌘W", "关闭当前标签"),
    ("⌘\\", "专注模式（隐藏左右栏）"),
    ("⌘+ / ⌘- / ⌘0", "调整编辑器字号（10–28 pt）"),
    ("⌘1 / ⌘2 / ⌘3", "切换右侧面板 AI / 大纲 / 反向链接"),
    ("⌘/", "快捷键一览"),
    ("⌘,", "打开设置"),
    ("Esc", "关闭弹窗 / 菜单"),
];

#[derive(Clone, Debug)]
pub struct Tab {
    pub id: u64,
    pub note_path: String,
    pub title: String,
    pub draft: String,
    pub frontmatter: String,
    pub dirty: bool,
    pub mode: EditorMode,
    /// Cached word / character counts of `draft`, refreshed on open and on save so the
    /// status bar never walks the whole document once per keystroke.
    pub word_count: usize,
    pub char_count: usize,
}

impl Tab {
    pub fn full_text(&self) -> String {
        format!("{}{}", self.frontmatter, self.draft)
    }

    pub fn new(
        id: u64,
        note_path: String,
        title: String,
        draft: String,
        frontmatter: String,
        mode: EditorMode,
    ) -> Self {
        let word_count = vault::count_words(&draft);
        let char_count = vault::char_count(&draft);
        Self {
            id,
            note_path,
            title,
            draft,
            frontmatter,
            dirty: false,
            mode,
            word_count,
            char_count,
        }
    }

    /// Recompute the cached counts from `draft` (called on save).
    pub fn recount(&mut self) {
        self.word_count = vault::count_words(&self.draft);
        self.char_count = vault::char_count(&self.draft);
    }
}

/// Notes at or above this size open in chunked-edit mode so Rune's `TextArea` never has to
/// shape/lay out the whole document on one frame.
pub const LARGE_EDITOR_MIN_BYTES: usize = 128 * 1024;
/// Target byte size of one editor chunk (line-aware; a single huge line is split on a
/// UTF-8 char boundary instead of staying one giant chunk). Smaller chunks keep the
/// first edit frame in the 20–40ms range; larger notes just have more chunks.
pub const EDITOR_CHUNK_TARGET_BYTES: usize = 3 * 1024;

/// Which slice of a large note's draft is currently loaded into `AppState::editor`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorChunk {
    pub tab_id: u64,
    pub start: usize,
    pub end: usize,
    pub index: usize,
    pub total: usize,
    pub line_start: usize,
    pub line_end: usize,
    pub line_total: usize,
}

/// Split `text` into line-aware UTF-8-safe byte ranges of about `target` bytes each.
/// The ranges cover the whole text in order with no gaps or overlaps.
pub fn split_editor_chunks(text: &str, target: usize) -> Vec<(usize, usize)> {
    let target = target.max(64);
    if text.is_empty() {
        return vec![(0, 0)];
    }
    let mut ranges = Vec::new();
    let mut start = 0usize;
    let len = text.len();
    while start < len {
        let hard = (start + target).min(len);
        let mut end = hard;
        if hard < len {
            if let Some(pos) = text.as_bytes()[start..hard].iter().rposition(|&b| b == b'\n') {
                let nl = start + pos + 1;
                if nl > start {
                    end = nl;
                }
            } else {
                while end > start && !text.is_char_boundary(end) {
                    end -= 1;
                }
                if end == start {
                    end = text[start..]
                        .chars()
                        .next()
                        .map(|c| start + c.len_utf8())
                        .unwrap_or(len)
                        .min(len);
                }
            }
        }
        if end <= start {
            end = len;
        }
        ranges.push((start, end));
        start = end;
    }
    ranges
}

/// The chunk that ends at `end` (used by 「上一块」), about `target` bytes long.
pub fn editor_chunk_backward(text: &str, end: usize, target: usize) -> Option<(usize, usize)> {
    let end = end.min(text.len());
    if end == 0 {
        return None;
    }
    let target = target.max(64);
    let mut start = end.saturating_sub(target);
    while start < end && !text.is_char_boundary(start) {
        start += 1;
    }
    if start > 0 && let Some(pos) = text[start..end].find('\n') {
        let nl = start + pos + 1;
        if nl < end {
            start = nl;
        }
    }
    if start >= end {
        start = text[..end]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0);
    }
    Some((start, end))
}

fn editor_line_at(text: &str, offset: usize) -> usize {
    let cut = offset.min(text.len());
    text.as_bytes()[..cut].iter().filter(|&&b| b == b'\n').count() + 1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsSection {
    General,
    Ai,
    Sync,
    Notify,
    Git,
    Plugins,
    About,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 7] = [
        SettingsSection::General,
        SettingsSection::Ai,
        SettingsSection::Sync,
        SettingsSection::Notify,
        SettingsSection::Git,
        SettingsSection::Plugins,
        SettingsSection::About,
    ];
    pub fn label(self) -> &'static str {
        match self {
            SettingsSection::General => "通用",
            SettingsSection::Ai => "AI",
            SettingsSection::Sync => "同步",
            SettingsSection::Notify => "通知 (Telegram)",
            SettingsSection::Git => "Git",
            SettingsSection::Plugins => "插件",
            SettingsSection::About => "关于",
        }
    }

    /// Stable ASCII key used in element keys (`settings-nav-…`, `settings-reset-…`) and in
    /// the settings-search result rows (`settings-search-result-…`).
    pub fn key(self) -> &'static str {
        match self {
            SettingsSection::General => "general",
            SettingsSection::Ai => "ai",
            SettingsSection::Sync => "sync",
            SettingsSection::Notify => "notify",
            SettingsSection::Git => "git",
            SettingsSection::Plugins => "plugins",
            SettingsSection::About => "about",
        }
    }

    /// Lowercase keywords the settings search matches against (Chinese + English names of
    /// the fields inside each section). Keep this in sync with the section contents.
    pub fn search_terms(self) -> &'static str {
        match self {
            SettingsSection::General => {
                "通用 主题 外观 字号 字体 布局 编辑器 vault 库 配置 配置文件 路径 自动保存 搜索 收藏夹"
            }
            SettingsSection::Ai => {
                "ai 模型 model key 密钥 api base url 地址 端点 检索 搜索 embedding 向量 索引 \
                 温度 temperature token 视觉 vision 提示 prompt 确认"
            }
            SettingsSection::Sync => "同步 hub s3 云 云端 bucket 桶 区域 region 前缀 备份 端点 access key",
            SettingsSection::Notify => "通知 telegram tg 机器人 bot token 聊天 chat 消息 推送",
            SettingsSection::Git => "git 提交 commit 模板 自动提交 版本控制",
            SettingsSection::Plugins => "插件 plugin mcp skill 技能 扩展 权限",
            SettingsSection::About => "关于 更新 update 版本 version 引导 onboarding 首次 帮助 日志",
        }
    }
}

/// Settings-center search: split the query on whitespace and return every section whose
/// label or [`SettingsSection::search_terms`] contains all terms (case-insensitive).
/// An empty query matches nothing (the search result list stays hidden).
pub fn settings_search_matches(query: &str) -> Vec<SettingsSection> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| !t.is_empty())
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    SettingsSection::ALL
        .iter()
        .copied()
        .filter(|sec| {
            let hay = format!("{} {}", sec.label().to_lowercase(), sec.search_terms());
            terms.iter().all(|term| hay.contains(term))
        })
        .collect()
}

pub struct SettingsEdits {
    pub ai_base_url: TextEdit,
    pub ai_api_key: TextEdit,
    pub ai_model: TextEdit,
    pub sync_endpoint: TextEdit,
    pub sync_region: TextEdit,
    pub sync_bucket: TextEdit,
    pub sync_prefix: TextEdit,
    pub sync_access_key: TextEdit,
    pub sync_secret_key: TextEdit,
    pub sync_hub_url: TextEdit,
    pub sync_hub_token: TextEdit,
    pub sync_ignore: TextEdit,
    pub sync_interval: TextEdit,
    pub tg_token: TextEdit,
    pub tg_chat_id: TextEdit,
    pub ai_max_tokens: TextEdit,
    pub ai_temperature: TextEdit,
    /// v0.4.0: 发送前确认开关（`ai.confirm_before_send`）。
    pub ai_confirm_before_send: bool,
    /// v0.4.0: `ai.embedding` 三个字段（空 = 继承 / 禁用）。
    pub ai_embedding_base_url: TextEdit,
    pub ai_embedding_api_key: TextEdit,
    pub ai_embedding_model: TextEdit,
    /// v0.4.0: `ai.vision` 三个字段（空 = 继承 / 禁用）。
    pub ai_vision_base_url: TextEdit,
    pub ai_vision_api_key: TextEdit,
    pub ai_vision_model: TextEdit,
    pub update_url: TextEdit,
    pub git_template: TextEdit,
    pub git_debounce: TextEdit,
    /// `search.max_hits` (body-search hit cap), clamped on apply.
    pub search_max_hits: TextEdit,
    /// P1 `ai_search`: auto attach switch, current-folder scope and the three budgets.
    pub ai_search_auto_attach: bool,
    pub ai_search_current_folder: bool,
    pub ai_search_top_k: TextEdit,
    pub ai_search_snippet_chars: TextEdit,
    pub ai_search_total_chars: TextEdit,
    /// v0.4.0: 虚拟视图新建表单（仅 UI 暂存，不写入 Config）。
    pub view_new_name: TextEdit,
    pub view_new_query: TextEdit,
    pub view_new_folder: TextEdit,
    pub view_new_tags: TextEdit,
}

impl SettingsEdits {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            ai_base_url: TextEdit::new(&cfg.ai.base_url),
            ai_api_key: TextEdit::new(&cfg.ai.api_key),
            ai_model: TextEdit::new(&cfg.ai.model),
            sync_endpoint: TextEdit::new(&cfg.sync.endpoint),
            sync_region: TextEdit::new(&cfg.sync.region),
            sync_bucket: TextEdit::new(&cfg.sync.bucket),
            sync_prefix: TextEdit::new(&cfg.sync.prefix),
            sync_access_key: TextEdit::new(&cfg.sync.access_key),
            sync_secret_key: TextEdit::new(&cfg.sync.secret_key),
            sync_hub_url: TextEdit::new(&cfg.sync.hub_url),
            sync_hub_token: TextEdit::new(&cfg.sync.hub_token),
            sync_ignore: TextEdit::new(&cfg.sync.ignore.join(", ")),
            sync_interval: TextEdit::new(&cfg.sync.interval_minutes.to_string()),
            tg_token: TextEdit::new(&cfg.notify.bot_token),
            tg_chat_id: TextEdit::new(&cfg.notify.chat_id),
            ai_max_tokens: TextEdit::new(&cfg.ai.max_tokens.to_string()),
            ai_temperature: TextEdit::new(&cfg.ai.temperature.to_string()),
            ai_confirm_before_send: cfg.ai.confirm_before_send,
            ai_embedding_base_url: TextEdit::new(&cfg.ai.embedding.base_url),
            ai_embedding_api_key: TextEdit::new(&cfg.ai.embedding.api_key),
            ai_embedding_model: TextEdit::new(&cfg.ai.embedding.model),
            ai_vision_base_url: TextEdit::new(&cfg.ai.vision.base_url),
            ai_vision_api_key: TextEdit::new(&cfg.ai.vision.api_key),
            ai_vision_model: TextEdit::new(&cfg.ai.vision.model),
            update_url: TextEdit::new(&cfg.update.url),
            git_template: TextEdit::new(&cfg.git.commit_template),
            git_debounce: TextEdit::new(&cfg.git.debounce_secs.to_string()),
            search_max_hits: TextEdit::new(&cfg.search.max_hits.to_string()),
            ai_search_auto_attach: cfg.ai_search.auto_attach,
            ai_search_current_folder: cfg.ai_search.scope == AiSearchScope::CurrentFolder,
            ai_search_top_k: TextEdit::new(&cfg.ai_search.top_k.to_string()),
            ai_search_snippet_chars: TextEdit::new(&cfg.ai_search.snippet_chars.to_string()),
            ai_search_total_chars: TextEdit::new(&cfg.ai_search.total_chars.to_string()),
            view_new_name: TextEdit::new(""),
            view_new_query: TextEdit::new(""),
            view_new_folder: TextEdit::new(""),
            view_new_tags: TextEdit::new(""),
        }
    }
}

pub struct AiState {
    pub messages: Vec<AiMessage>,
    pub include_note: bool,
    pub input: TextEdit,
    pub streaming: bool,
    pub task: Option<Arc<Mutex<AiTask>>>,
    pub last_error: Option<String>,
    /// Prompt of the most recent request, kept so a failed one can be retried.
    pub last_prompt: Option<String>,
    /// Non-fatal hint for the last reply (e.g. `max_tokens` ran out).
    pub notice: Option<String>,
    /// Token usage reported by the last completed request.
    pub usage: Option<crate::ai::TokenUsage>,
    /// Wall-clock duration of the last completed request.
    pub duration_ms: Option<u64>,
    /// Model ids fetched from `GET /models`, shown as a dropdown.
    pub models: Vec<String>,
    pub models_open: bool,
    /// Show the `reasoning_content` traces collected from reasoning models.
    pub show_reasoning: bool,
    /// Message indices whose reasoning block is expanded (collapsed by default).
    pub reasoning_open: BTreeSet<usize>,
    /// Whether 「查笔记」 may retrieve the active note too (off: the search excludes it).
    pub search_include_current: bool,
    /// Notes retrieved for the last 「查笔记」 question, rendered as the 来源 list.
    pub sources: Vec<crate::ai::RelatedNote>,
    /// True when the related-notes section had to be cut to fit the character budget.
    pub sources_truncated: bool,
    /// Keyword that produced [`Self::sources`].
    pub sources_query: Option<String>,
    /// Related-notes payload of the last request, replayed verbatim by 重试.
    pub last_related: Option<crate::ai::RelatedNotes>,
    /// P1: the cross-note rewrite answer being awaited / shown, if any.
    pub cross_target: Option<CrossTarget>,
    /// P1 leftover: the last auto-attach lookup, reused while its signature and the vault
    /// generation are unchanged (see [`AUTO_ATTACH_CACHE_TTL`]).
    pub auto_cache: Option<AutoAttachCache>,
}

/// One memoized [`auto_related_for`](AppState::auto_related_for) result. `sig` folds in the
/// question and every retrieval setting, `vault_generation` changes on any vault install /
/// rescan / switch, and `at` bounds how long a stale entry may be served.
pub struct AutoAttachCache {
    sig: String,
    vault_generation: u64,
    at: std::time::Instant,
    hits: usize,
    related: Option<crate::ai::RelatedNotes>,
}

impl Default for AiState {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            include_note: true,
            input: TextEdit::new(""),
            streaming: false,
            task: None,
            last_error: None,
            last_prompt: None,
            notice: None,
            usage: None,
            duration_ms: None,
            models: Vec::new(),
            models_open: false,
            show_reasoning: false,
            reasoning_open: BTreeSet::new(),
            search_include_current: false,
            sources: Vec::new(),
            sources_truncated: false,
            sources_query: None,
            last_related: None,
            cross_target: None,
            auto_cache: None,
        }
    }
}

impl AiState {
    /// Whether message `index`'s reasoning block is expanded.
    pub fn reasoning_expanded(&self, index: usize) -> bool {
        self.reasoning_open.contains(&index)
    }

    /// Expand/collapse message `index`'s reasoning block.
    pub fn toggle_reasoning(&mut self, index: usize) {
        if !self.reasoning_open.remove(&index) {
            self.reasoning_open.insert(index);
        }
    }

    /// Drop the 来源 list of the previous answer (new question, note switch, 清空) so one
    /// conversation's sources can never be shown under another one's answer.
    pub fn clear_sources(&mut self) {
        self.sources.clear();
        self.sources_truncated = false;
        self.sources_query = None;
        self.last_related = None;
        self.cross_target = None;
    }
}

/// Everything the pre-send confirmation needs to replay the request the user saw
/// but [`crate::ai_confirm::PendingAction`] does not describe.
#[derive(Clone, Debug, Default)]
pub struct PendingAiMeta {
    /// Related-notes payload already computed for the request (「查笔记」 keeps the
    /// direct path, this is here so any staged action can attach one).
    pub related: Option<crate::ai::RelatedNotes>,
    /// Attach the active note even when 附加当前笔记 is off (检查笔记).
    pub force_note: bool,
    /// Vault-relative image paths for a vision request. The bytes are only read when
    /// the user confirms, so staging never touches the network or the disk.
    pub images: Vec<String>,
    /// P1: the note a cross-note rewrite targets, with the disk sha captured when the
    /// request was staged (the diff preview re-checks it before any write).
    pub cross: Option<CrossSeed>,
}

/// Optimistic-lock baseline for a cross-note rewrite request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossSeed {
    pub rel: String,
    pub base_sha: String,
}

/// The answer bubble a cross-note rewrite is waiting for / produced, remembered so its
/// 「预览改写」 button can find the target note and the sha it was generated from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossTarget {
    pub rel: String,
    pub base_sha: String,
    /// Index into [`AiState::messages`] of the assistant bubble.
    pub message_index: usize,
}

/// A staged AI request waiting for the pre-send confirmation.
#[derive(Clone, Debug)]
pub struct PendingAi {
    pub action: crate::ai_confirm::PendingAction,
    pub meta: PendingAiMeta,
}

/// One AI action before it is staged (or sent): the confirmation summary plus what the
/// request needs. Private: callers go through `stage_ai_*` / `send_ai`.
struct AiRequest {
    kind: crate::ai_confirm::PendingKind,
    prompt: String,
    target_rel: String,
    target_title: String,
    scope: crate::ai_confirm::PendingScope,
    char_count: usize,
    selection_len: Option<usize>,
    selection_preview: Option<String>,
    related_query: Option<String>,
    include_note: bool,
    meta: PendingAiMeta,
}

/// A staged write-back waiting for the apply-before-write diff confirmation.
///
/// Holds the pure [`crate::ai_confirm::ApplyPreview`] plus which tab it was built
/// for, so a tab switch can never write the answer into the wrong note. The Wave 2b
/// diff dialog renders `rel` / `message_index` next to the diff.
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ApplyPreviewState {
    pub preview: crate::ai_confirm::ApplyPreview,
    /// Tab id the preview was computed for.
    pub tab_id: u64,
    /// Vault-relative path of that tab's note.
    pub rel: String,
    /// Assistant message index it came from (for 「仅复制」).
    pub message_index: Option<usize>,
}

/// P1: a cross-note rewrite diff waiting for the user's confirmation. Unlike
/// [`ApplyPreviewState`] the target is an explicit vault path, not necessarily the active
/// tab, so the write path checks the disk sha (and any open tab's unsaved draft) again.
#[derive(Clone, Debug)]
pub struct CrossApplyState {
    pub preview: crate::ai_confirm::ApplyPreview,
    /// Vault-relative path of the target note.
    pub rel: String,
    /// sha256 of the target's disk content when the rewrite was requested.
    pub base_sha: String,
    /// Assistant message index the candidate came from.
    pub message_index: usize,
}

/// Root directory (under the app data dir) holding every vault's embedding index.
pub const EMBED_INDEX_DIR: &str = "ai-index";

/// Characters of a note (title + body) offered to the embedder. Longer notes are
/// truncated so one huge file cannot blow up a request.
pub const EMBED_TEXT_CHAR_LIMIT: usize = 8_000;

/// How many embedding requests may fail in a row before a build stops itself.
pub const EMBED_MAX_CONSECUTIVE_FAILURES: usize = 3;

/// What loading `<app_dir>/ai-index/<vault-key>/` found, in UI-friendly form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmbedIndexStatus {
    /// No index yet and/or the embedding role is not configured. The string is the
    /// Chinese reason shown to the user.
    Disabled(String),
    /// No index on disk for this vault.
    Missing,
    /// The index loaded and search works.
    Ready,
    /// The files on disk were unusable (the string is the module's explanation).
    Damaged(String),
}

impl EmbedIndexStatus {
    /// Short Chinese label for the AI panel / settings.
    pub fn label(&self) -> String {
        match self {
            EmbedIndexStatus::Disabled(why) => format!("未启用：{why}"),
            EmbedIndexStatus::Missing => "未建立索引".to_string(),
            EmbedIndexStatus::Ready => "索引就绪".to_string(),
            EmbedIndexStatus::Damaged(why) => format!("索引损坏：{why}"),
        }
    }
}

/// Outcome of one background embedding build, handed to `poll` through an `Arc<Mutex<_>>`.
pub struct EmbedBuildOutcome {
    pub report: Option<crate::embed::UpdateReport>,
    /// Note texts the worker prepared (readable notes); the UI total is corrected to
    /// this once the build is collected.
    pub prepared: usize,
    pub error: Option<String>,
    pub aborted: bool,
    pub elapsed_ms: u128,
}

/// State of the local embedding index for the open vault (v0.4.0).
pub struct EmbedIndexState {
    /// `sha256` prefix of the vault root; the on-disk index directory name.
    pub vault_key: Option<String>,
    /// `app_dir/ai-index/<vault-key>/`.
    pub dir: Option<PathBuf>,
    /// The loaded index (`None` until [`AppState::ensure_embed_index`] ran).
    pub index: Option<crate::embed::EmbedIndex>,
    pub status: EmbedIndexStatus,
    /// Last human-readable error (never contains a key).
    pub error: Option<String>,
    /// Model recorded by the manifest / the build.
    pub model: String,
    /// A background build is running.
    pub building: bool,
    /// Notes offered to the running build.
    pub total: usize,
    /// Embedding requests already issued by the running build.
    pub processed: Arc<AtomicUsize>,
    /// Set to abort a running build (cancel button / vault switch).
    pub cancel: Arc<AtomicBool>,
    /// Completion slot filled by the background thread.
    pub task: Option<Arc<Mutex<Option<EmbedBuildOutcome>>>>,
    /// One-line summary of the last finished build.
    pub last_summary: Option<String>,
}

impl Default for EmbedIndexState {
    fn default() -> Self {
        Self {
            vault_key: None,
            dir: None,
            index: None,
            status: EmbedIndexStatus::Disabled("尚未打开笔记库".to_string()),
            error: None,
            model: String::new(),
            building: false,
            total: 0,
            processed: Arc::new(AtomicUsize::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
            task: None,
            last_summary: None,
        }
    }
}

pub struct SyncState {
    pub running: bool,
    pub last_summary: String,
    pub last_sync_display: String,
    pub status_short: String,
    pub slot: Option<SyncSlot>,
    pub test_slot: Option<Arc<Mutex<Option<Result<usize, String>>>>>,
    /// Rich S3 test result written by the same background thread as `test_slot`.
    pub test_detail_slot: Option<sync::TestDetailSlot>,
    pub test_result: Option<String>,
    /// Live processed/total counters and the cancel flag for the running sync.
    pub progress: Arc<sync::SyncProgress>,
    /// Unix seconds of the last finished sync (for the relative "3 分钟前" label).
    pub last_sync_at: Option<i64>,
    /// Unix seconds of the last interval auto-sync attempt; throttles retries after failures.
    pub last_auto_try: Option<i64>,
    /// Duration and transferred payload of the last finished run (also in `last_summary`).
    pub last_duration_ms: u64,
    pub last_uploaded_bytes: u64,
    pub last_downloaded_bytes: u64,
    /// The five most recent runs, newest first.
    pub log: Vec<String>,
    /// Error text of the last failed run; cleared by a clean one.
    pub last_error: Option<String>,
    /// Failed runs in a row (hard error or per-file errors); a clean run resets it to 0.
    pub consecutive_failures: u32,
    /// Unix seconds of the last clean run.
    pub last_success_at: Option<i64>,
    /// Unix seconds of the last failed run.
    pub last_failure_at: Option<i64>,
}

impl Default for SyncState {
    fn default() -> Self {
        Self {
            running: false,
            last_summary: String::new(),
            last_sync_display: String::new(),
            status_short: String::new(),
            slot: None,
            test_slot: None,
            test_detail_slot: None,
            test_result: None,
            progress: Arc::new(sync::SyncProgress::default()),
            last_sync_at: None,
            last_auto_try: None,
            last_duration_ms: 0,
            last_uploaded_bytes: 0,
            last_downloaded_bytes: 0,
            log: Vec::new(),
            last_error: None,
            consecutive_failures: 0,
            last_success_at: None,
            last_failure_at: None,
        }
    }
}

/// How many sync log lines the settings page keeps.
pub const SYNC_LOG_LEN: usize = 5;

impl SyncState {
    /// Push a finished run onto the log, keeping the newest [`SYNC_LOG_LEN`] entries.
    pub fn push_log(&mut self, line: String) {
        self.log.insert(0, line);
        self.log.truncate(SYNC_LOG_LEN);
    }

    /// Message of the last failed run (hard error or per-file errors); falls back to
    /// `last_summary` so a failure recorded before the field existed still shows. `None`
    /// once a clean run overwrites it.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref().or_else(|| sync::summary_error(&self.last_summary))
    }

    /// Record a failed run: bump the consecutive counter and keep the error and its time.
    pub fn record_failure(&mut self, at: i64, error: impl Into<String>) {
        self.consecutive_failures = self.consecutive_failures.saturating_add(1);
        self.last_failure_at = Some(at);
        self.last_error = Some(error.into());
    }

    /// Record a clean run: clear the error and the failure streak.
    pub fn record_success(&mut self, at: i64) {
        self.consecutive_failures = 0;
        self.last_success_at = Some(at);
        self.last_failure_at = None;
        self.last_error = None;
    }

    /// At least one failed run since the last clean one.
    pub fn failing(&self) -> bool {
        self.consecutive_failures > 0
    }

    /// Alert only for the first failure of a streak; later ones stay quiet until a clean
    /// run resets the counter (the Telegram batcher also merges bursts).
    pub fn alert_failure(&self) -> bool {
        self.consecutive_failures == 1
    }

    /// Short status-bar label for a failed run, e.g. `云: 失败 ×3`; `None` when healthy.
    pub fn failure_chip(&self) -> Option<String> {
        if !self.failing() {
            return None;
        }
        Some(if self.consecutive_failures > 1 {
            format!("云: 失败 ×{}", self.consecutive_failures)
        } else {
            "云: 失败".to_string()
        })
    }

    /// Local `YYYY-MM-DD HH:MM:SS` for a unix timestamp (raw number if out of range).
    pub fn stamp(ts: i64) -> String {
        chrono::DateTime::from_timestamp(ts, 0)
            .map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| ts.to_string())
    }
}

#[derive(Default)]
pub struct GitState {
    pub is_repo: bool,
    pub last_commit: Option<String>,
    pub auto_commit: bool,
    pub pending: Option<(String, f64)>,
    /// `git config user.email/user.name` is unset, so commits will be refused.
    pub missing_identity: bool,
    /// Recent-commits popup.
    pub history_open: bool,
    pub history: Vec<crate::git::CommitInfo>,
}

pub struct SearchState {
    pub query: TextEdit,
    pub mode: SearchMode,
    pub body_hits: Vec<SearchHit>,
    /// 最近搜索查询历史（最新在前，最多 [`SEARCH_RECENT_LEN`] 条，session 内有效，不持久化）。
    pub recent_searches: Vec<String>,
    /// Debounce marker for body search: `Some(NEG_INFINITY)` = wait for the next poll tick,
    /// otherwise the frame timestamp when the typing burst started.
    pub pending_at: Option<f64>,
    /// Request id of the background query whose answer the UI still waits for.
    pub pending_id: Option<u64>,
    /// A background query is in flight; the sidebar shows 「搜索中…」 but keeps the last hits.
    pub searching: bool,
    /// How many hits the sidebar renders ([`SEARCH_PAGE`] per 「显示更多」).
    pub visible_limit: usize,
    /// LRU of completed answers: `(query, max_hits, hits)`, newest first.
    pub cache: Vec<(String, usize, Vec<SearchHit>)>,
    /// Vault generation the cache belongs to; a rescan/switch drops it.
    pub cache_generation: u64,
    /// Debounce marker for the background index warm-up: `Some(NEG_INFINITY)` = restart
    /// the countdown on the next poll, otherwise the frame timestamp of the last
    /// install/rescan/save that asked for a warm.
    pub warm_at: Option<f64>,
}

impl Default for SearchState {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            mode: SearchMode::Title,
            body_hits: Vec::new(),
            recent_searches: Vec::new(),
            pending_at: None,
            pending_id: None,
            searching: false,
            visible_limit: SEARCH_PAGE,
            cache: Vec::new(),
            cache_generation: 0,
            warm_at: None,
        }
    }
}

impl SearchState {
    /// Record a user-submitted search query: trimmed, empty ignored, deduplicated with the
    /// newest first, capped at [`SEARCH_RECENT_LEN`]. Session only.
    pub fn record_recent_search(&mut self, query: &str) {
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        self.recent_searches.retain(|r| r != q);
        self.recent_searches.insert(0, q.to_string());
        self.recent_searches.truncate(SEARCH_RECENT_LEN);
    }

    /// The sidebar page: at most [`SEARCH_PAGE`] rows (times the pages the user asked for).
    pub fn visible_hits(&self) -> &[SearchHit] {
        &self.body_hits[..self.visible_limit.min(self.body_hits.len())]
    }

    /// 「显示更多」: grow the rendered page.
    pub fn show_more(&mut self) {
        self.visible_limit =
            (self.visible_limit + SEARCH_PAGE).min(self.body_hits.len().max(self.visible_limit));
    }

    /// Accept a worker answer only when it belongs to the newest request. An older answer
    /// (the user typed again) is discarded and the previous hits stay on screen.
    pub fn accept_outcome(&mut self, id: u64, hits: Option<Vec<SearchHit>>) -> bool {
        if self.pending_id != Some(id) {
            return false;
        }
        self.pending_id = None;
        self.searching = false;
        if let Some(hits) = hits {
            self.body_hits = hits;
            self.visible_limit = SEARCH_PAGE;
        }
        true
    }

    /// Cached answer for this exact query and hit cap.
    pub fn cache_get(&self, query: &str, max_hits: usize) -> Option<Vec<SearchHit>> {
        self.cache
            .iter()
            .find(|(q, m, _)| q == query && *m == max_hits)
            .map(|(_, _, hits)| hits.clone())
    }

    /// Store an answer, newest first, bounded by [`SEARCH_CACHE_LEN`].
    pub fn cache_put(&mut self, query: &str, max_hits: usize, hits: Vec<SearchHit>) {
        self.cache.retain(|(q, m, _)| !(q == query && *m == max_hits));
        self.cache.insert(0, (query.to_string(), max_hits, hits));
        self.cache.truncate(SEARCH_CACHE_LEN);
    }

    /// Drop every cached answer (the vault content changed).
    pub fn cache_clear(&mut self) {
        self.cache.clear();
    }
}

/// In-note find bar (`⌘F`): the query, the match ranges in the active note and the index of
/// the match currently selected in the editor. Reset whenever the active note changes.
pub struct FindState {
    pub open: bool,
    pub query: TextEdit,
    /// Replacement text for the current / all matches; empty means delete.
    pub replace: TextEdit,
    /// `(start, end)` byte ranges into the active tab's draft, in document order.
    pub matches: Vec<(usize, usize)>,
    /// Index into `matches` of the current match.
    pub index: usize,
    /// Tab whose draft `matches` were computed against; a different tab invalidates them.
    pub tab_id: Option<u64>,
    /// Query text and draft length behind `matches`, so poll only recomputes on change.
    last_query: String,
    last_source_len: usize,
    /// Cheap FNV hash of the draft `matches` were computed against: a same-length edit
    /// (typing over a character) keeps the length but changes the content.
    last_source_hash: u64,
}

impl Default for FindState {
    fn default() -> Self {
        Self {
            open: false,
            query: TextEdit::new(""),
            replace: TextEdit::new(""),
            matches: Vec::new(),
            index: 0,
            tab_id: None,
            last_query: String::new(),
            last_source_len: 0,
            last_source_hash: 0,
        }
    }
}

impl FindState {
    /// Close the bar and drop every match (switching notes, closing a tab, Esc).
    pub fn reset(&mut self) {
        self.open = false;
        self.query = TextEdit::new("");
        self.replace = TextEdit::new("");
        self.matches.clear();
        self.index = 0;
        self.tab_id = None;
        self.last_query.clear();
        self.last_source_len = 0;
        self.last_source_hash = 0;
    }

    /// The current match's byte range, if any.
    pub fn current(&self) -> Option<(usize, usize)> {
        self.matches.get(self.index).copied()
    }

    /// `current/total` for the find bar; `0/0` when nothing matches (empty query included).
    pub fn counter_label(&self) -> String {
        if self.matches.is_empty() {
            "0/0".to_string()
        } else {
            format!("{}/{}", self.index + 1, self.matches.len())
        }
    }
}

/// Case-fold one character pair for find matching. One-to-one folds (`A`/`a`, `Ä`/`ä`) match;
/// multi-character expansions (`İ` → `i̇`) fall back to exact equality.
fn find_char_eq(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

/// End byte offset of a match of `needle` starting exactly at `start`, if any.
fn find_at(haystack: &str, start: usize, needle: &str) -> Option<usize> {
    let mut pos = start;
    for nc in needle.chars() {
        let hc = haystack.get(pos..)?.chars().next()?;
        if !find_char_eq(hc, nc) {
            return None;
        }
        pos += hc.len_utf8();
    }
    Some(pos)
}

/// Every non-overlapping match of `needle` in `haystack` as `(start, end)` byte ranges,
/// compared case-insensitively per character (offsets always fall on UTF-8 boundaries of
/// `haystack`). An empty `needle` matches nothing.
pub fn find_matches(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
    if needle.is_empty() {
        return Vec::new();
    }
    // ASCII is the common case (code, logs): Boyer–Moore–Horspool on lowercased bytes
    // skips most of the haystack instead of comparing the needle at every offset.
    if haystack.is_ascii() && needle.is_ascii() {
        return find_matches_ascii(haystack.as_bytes(), needle.as_bytes());
    }
    // Non-ASCII: only try offsets whose first character case-folds to the needle's first,
    // then let `find_at` decide (same per-character semantics as before).
    let first = needle.chars().next().expect("non-empty needle");
    let mut out = Vec::new();
    let mut start = 0;
    while start < haystack.len() {
        let Some(candidate) = next_char_match(haystack, start, first) else { break };
        match find_at(haystack, candidate, needle) {
            Some(end) => {
                out.push((candidate, end));
                start = end;
            }
            None => {
                let ch = haystack[candidate..].chars().next().expect("candidate is a char boundary");
                start = candidate + ch.len_utf8();
            }
        }
    }
    out
}

/// First byte offset at or after `pos` whose char case-folds equal to `first`.
fn next_char_match(haystack: &str, mut pos: usize, first: char) -> Option<usize> {
    while pos < haystack.len() {
        let ch = haystack[pos..].chars().next()?;
        if find_char_eq(ch, first) {
            return Some(pos);
        }
        pos += ch.len_utf8();
    }
    None
}

/// Case-insensitive ASCII search (Boyer–Moore–Horspool), non-overlapping like the
/// Unicode path. Only called with ASCII input, so byte offsets are char boundaries.
fn find_matches_ascii(haystack: &[u8], needle: &[u8]) -> Vec<(usize, usize)> {
    let m = needle.len();
    let pattern: Vec<u8> = needle.iter().map(|b| b.to_ascii_lowercase()).collect();
    let mut shift = [m; 256];
    for (i, &b) in pattern.iter().enumerate().take(m - 1) {
        shift[b as usize] = m - 1 - i;
    }
    let mut out = Vec::new();
    let mut start = 0;
    while start + m <= haystack.len() {
        let mut j = m;
        while j > 0 && haystack[start + j - 1].to_ascii_lowercase() == pattern[j - 1] {
            j -= 1;
        }
        if j == 0 {
            out.push((start, start + m));
            start += m;
        } else {
            let last = haystack[start + m - 1].to_ascii_lowercase() as usize;
            start += shift[last].max(1);
        }
    }
    out
}

/// Step a match index by one with wrap-around; `0` when there is nothing to step.
pub fn find_step_index(index: usize, total: usize, forward: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let index = index.min(total - 1);
    if forward {
        (index + 1) % total
    } else {
        (index + total - 1) % total
    }
}

/// Replace one match `(start, end)` of `needle` in `haystack` with `replacement` (empty
/// deletes), then recompute the matches. Returns `(new_text, new_matches, next_index)` where
/// `next_index` points at the first match at/after the replacement, wrapping to the first
/// match (0 when nothing is left). `None` when the range is stale/out of bounds or not on
/// UTF-8 boundaries, or when the query is empty.
pub fn find_replace_one(
    haystack: &str,
    needle: &str,
    range: (usize, usize),
    replacement: &str,
) -> Option<(String, Vec<(usize, usize)>, usize)> {
    let (start, end) = range;
    if needle.is_empty()
        || start > end
        || end > haystack.len()
        || !haystack.is_char_boundary(start)
        || !haystack.is_char_boundary(end)
    {
        return None;
    }
    let mut text = String::with_capacity(haystack.len() + replacement.len());
    text.push_str(&haystack[..start]);
    text.push_str(replacement);
    text.push_str(&haystack[end..]);
    let matches = find_matches(&text, needle);
    let after = start + replacement.len();
    // Next match at/after the replacement, wrapping to the first (0 also covers "none left").
    let index = matches.iter().position(|(s, _)| *s >= after).unwrap_or(0);
    Some((text, matches, index))
}

/// Replace every non-overlapping match of `needle` in `haystack` with `replacement`.
/// Returns `(new_text, replaced_count)`; an empty query replaces nothing.
pub fn find_replace_all(haystack: &str, needle: &str, replacement: &str) -> (String, usize) {
    let matches = find_matches(haystack, needle);
    if matches.is_empty() {
        return (haystack.to_string(), 0);
    }
    let mut text = String::with_capacity(haystack.len());
    let mut last = 0;
    for (start, end) in &matches {
        text.push_str(&haystack[last..*start]);
        text.push_str(replacement);
        last = *end;
    }
    text.push_str(&haystack[last..]);
    (text, matches.len())
}

#[derive(Default)]
pub struct BodyCacheEntry {
    pub mtime_ns: u128,
    pub len: u64,
    /// Frontmatter exactly as `vault::split_frontmatter` returned it (empty when the
    /// note has none). Kept so opening a note can rebuild its tab without touching disk.
    pub frontmatter: String,
    pub body: String,
}

/// What the preview pane should paint for the active note this frame (v23 open-fast).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewPaint {
    /// Render the Markdown now.
    Render,
    /// One skeleton frame: a repaint was requested and the render follows next frame.
    Skeleton,
    /// The note is ≥ [`PREVIEW_LARGE_BYTES`]: keep the skeleton until the user asks to
    /// render (「渲染预览」) instead of freezing the UI.
    SkeletonLarge,
}

/// One background body read: the vault root and the note rel path.
#[derive(Clone, Debug)]
struct PrefetchTask {
    root: PathBuf,
    rel: String,
}

/// A finished background read, merged into [`AppState::body_cache`] on the next drain.
struct PrefetchResult {
    rel: String,
    mtime_ns: u128,
    len: u64,
    frontmatter: String,
    body: String,
}

/// Shared handles of the background body prefetcher (v23 open-fast).
///
/// Worker threads read recently opened / visible notes off the UI thread and push the
/// results here; [`AppState::drain_body_prefetch`] merges them into the body cache on the
/// next open/search. The slot reservation in each worker keeps the read concurrency at
/// [`PREFETCH_MAX_THREADS`] even when a stale worker has not exited yet.
#[derive(Default)]
pub struct BodyPrefetch {
    queue: Arc<Mutex<VecDeque<PrefetchTask>>>,
    queued: Arc<Mutex<HashSet<String>>>,
    results: Arc<Mutex<Vec<PrefetchResult>>>,
    active: Arc<AtomicUsize>,
    peak: Arc<AtomicUsize>,
}

/// Link-graph preload running after a vault install (v0.6.1 startup-smooth).
/// The install used to read every cached link entry on the UI thread; now the
/// warm-up runs on a worker and [`AppState::poll_link_preload`] installs its
/// result only when the vault generation/root/signature still match.
struct LinkPreloadTask {
    root: PathBuf,
    generation: u64,
    sig: u64,
    started: std::time::Instant,
    rx: std::sync::mpsc::Receiver<Option<(crate::links::LinkGraph, crate::links::links_cache::CacheReport)>>,
}

/// Git state read on a worker thread after a vault install.
#[derive(Default)]
struct GitRefreshOutcome {
    is_repo: bool,
    last_commit: Option<String>,
    missing_identity: bool,
}

struct GitRefreshTask {
    root: PathBuf,
    generation: u64,
    started: std::time::Instant,
    rx: std::sync::mpsc::Receiver<GitRefreshOutcome>,
}

/// Per-note AI conversations read on a worker after the shell is built (v0.6.1
/// startup-io): the vault store may live on SMB, so parsing it must not delay frame one.
/// `epoch` guards against installing a read that was started before a vault switch or a
/// synchronous adopt replaced the in-memory map.
struct AiChatsLoadTask {
    root: PathBuf,
    epoch: u64,
    started: std::time::Instant,
    rx: std::sync::mpsc::Receiver<BTreeMap<String, Vec<AiMessage>>>,
}

/// Saved views read on a worker after a vault install (v0.6.1 startup-io).
struct ViewsLoadTask {
    root: PathBuf,
    generation: u64,
    started: std::time::Instant,
    rx: std::sync::mpsc::Receiver<std::io::Result<crate::views::ViewsStore>>,
}

#[cfg(test)]
thread_local! {
    /// `fs::metadata` calls made by `ensure_body_cache` on this thread. Thread-local so
    /// parallel tests cannot pollute each other's counts.
    static BODY_CACHE_STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn count_body_cache_stat() {
    BODY_CACHE_STATS.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn body_cache_stat_count() -> usize {
    BODY_CACHE_STATS.with(|c| c.get())
}

#[cfg(test)]
thread_local! {
    /// `config.json` writes made by [`AppState::persist_config`] on this thread (v0.5).
    /// Thread-local so parallel tests cannot pollute each other's counts.
    static CONFIG_SAVE_STATS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn count_config_save() {
    CONFIG_SAVE_STATS.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
fn config_save_count() -> usize {
    CONFIG_SAVE_STATS.with(|c| c.get())
}

#[cfg(test)]
fn reset_config_save_count() {
    CONFIG_SAVE_STATS.with(|c| c.set(0));
}

/// Drop cached bodies whose note no longer exists (#70) so a long session does not keep
/// deleted notes in memory. Returns how many entries were removed.
pub fn retain_existing_bodies(
    cache: &mut std::collections::HashMap<String, BodyCacheEntry>,
    notes: &[vault::NoteMeta],
) -> usize {
    let before = cache.len();
    let present: std::collections::HashSet<&str> = notes.iter().map(|n| n.rel.as_str()).collect();
    cache.retain(|rel, _| present.contains(rel.as_str()));
    before - cache.len()
}

/// Resolved look of a Markdown preview: theme plus the editor font metrics that reach the
/// Markdown style. Every field is part of [`PreviewKey`], so a theme or font-size change
/// invalidates cached renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PreviewTheme {
    pub dark: bool,
    pub font_size_bits: u32,
    pub line_height_bits: u32,
}

impl PreviewTheme {
    pub fn new(dark: bool, font_size: f32, line_height: f32) -> Self {
        Self { dark, font_size_bits: font_size.to_bits(), line_height_bits: line_height.to_bits() }
    }
}

/// Key of one rendered preview (#63): note path, file mtime, available width, resolved
/// theme/style, expanded state and a hash of the source text.
///
/// `mtime` catches external edits to a clean note; `source_hash` catches unsaved draft edits
/// (which leave the file mtime untouched). [`PreviewCache::get`] additionally compares the
/// exact source, so a hash collision can never serve the wrong render.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PreviewKey {
    pub rel: String,
    pub mtime: u128,
    pub width: u32,
    pub theme: PreviewTheme,
    pub expanded: bool,
    pub source_hash: u64,
}

/// Fast hash for per-frame change detection (find bar draft, render-cache keys).
/// The value is never persisted, so stability across builds is not required.
pub fn frame_content_hash(source: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

/// FNV-1a over the preview source: cheap enough to run every frame and stable across builds.
pub fn preview_source_hash(source: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in source.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

struct PreviewEntry {
    /// Exact source the tree was rendered from (guards against hash collisions).
    source: String,
    el: El,
}

/// Bounded cache of rendered preview trees (#63).
///
/// The Markdown widget cannot memoize its output while a link handler is installed, so
/// re-parsing the same note every frame is the expensive part of the preview. A hit clones
/// the previously rendered tree (cheap: `El` is a shallow, `Rc`-backed tree) instead of
/// re-parsing. Capacity-bounded so a long session cannot grow it without limit.
pub struct PreviewCache {
    entries: std::collections::HashMap<PreviewKey, PreviewEntry>,
    order: std::collections::VecDeque<PreviewKey>,
    capacity: usize,
    hits: u64,
    misses: u64,
}

impl PreviewCache {
    pub const DEFAULT_CAPACITY: usize = 8;

    pub fn new() -> Self {
        Self::with_capacity(Self::DEFAULT_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: std::collections::HashMap::new(),
            order: std::collections::VecDeque::new(),
            capacity: capacity.max(1),
            hits: 0,
            misses: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[cfg(test)]
    pub fn hits(&self) -> u64 {
        self.hits
    }

    #[cfg(test)]
    pub fn misses(&self) -> u64 {
        self.misses
    }

    /// The cached tree for `key`, if one was rendered from exactly `source`.
    pub fn get(&mut self, key: &PreviewKey, source: &str) -> Option<El> {
        let hit = self.entries.get(key).filter(|e| e.source == source).map(|e| e.el.clone());
        if hit.is_some() {
            self.hits += 1;
            self.touch(key);
        } else {
            self.misses += 1;
        }
        hit
    }

    pub fn insert(&mut self, key: PreviewKey, source: String, el: El) {
        if self.entries.insert(key.clone(), PreviewEntry { source, el }).is_some() {
            self.touch(&key);
        } else {
            self.order.push_back(key);
        }
        while self.len() > self.capacity {
            let Some(oldest) = self.order.pop_front() else { break };
            self.entries.remove(&oldest);
        }
    }

    fn touch(&mut self, key: &PreviewKey) {
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            if let Some(k) = self.order.remove(pos) {
                self.order.push_back(k);
            }
        }
    }

    /// Drop every render of one note (save, delete, rename).
    pub fn invalidate_rel(&mut self, rel: &str) {
        self.entries.retain(|k, _| k.rel != rel);
        self.order.retain(|k| k.rel != rel);
    }

    /// Drop everything (vault switch, external refresh, theme reset).
    pub fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }
}

impl Default for PreviewCache {
    fn default() -> Self {
        Self::new()
    }
}

pub struct McpForm {
    pub open: bool,
    /// Name of the server being edited; `None` while creating a new one.
    pub editing: Option<String>,
    pub name: TextEdit,
    pub command: TextEdit,
    pub args: TextEdit,
    pub env: TextEdit,
    pub cwd: TextEdit,
}

impl Default for McpForm {
    fn default() -> Self {
        Self {
            open: false,
            editing: None,
            name: TextEdit::new(""),
            command: TextEdit::new("python3"),
            args: TextEdit::new("tests/mock_mcp.py"),
            env: TextEdit::new(""),
            cwd: TextEdit::new(""),
        }
    }
}

pub type McpTask = Arc<Mutex<Option<crate::mcp::McpTestOutcome>>>;
pub type NotifySlot = Arc<Mutex<Option<Result<(), String>>>>;

pub struct ReadyUpdate {
    pub version: String,
    pub path: PathBuf,
}

pub struct UpdateState {
    pub checking: bool,
    pub available: Option<crate::update::UpdateRelease>,
    pub ready: Option<ReadyUpdate>,
    pub error: Option<String>,
    pub last_note: Option<String>,
    /// Local time of the last finished check (this session), shown in About.
    pub last_check: Option<String>,
    pub manual: bool,
    pub auto_started: bool,
    pub task: Option<Arc<Mutex<Option<crate::update::UpdateEvent>>>>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            checking: false,
            available: None,
            ready: None,
            error: None,
            last_note: None,
            last_check: None,
            manual: false,
            auto_started: false,
            task: None,
        }
    }
}

/// Result of one vault scan (#61): note count and elapsed milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanSummary {
    pub notes: usize,
    pub ms: u128,
}

impl ScanSummary {
    /// Log line format: `scan N notes in M ms`.
    pub fn log_line(&self) -> String {
        format!("scan {} notes in {} ms", self.notes, self.ms)
    }

    /// Compact sidebar label (the status bar has no tooltip API, so the info is shown inline).
    pub fn label(&self) -> String {
        format!("扫描 {} 条 · {} ms", self.notes, self.ms)
    }
}

/// Result handed from the background link-graph worker to [`AppState::poll_link_build`].
pub struct LinkBuildOutcome {
    pub graph: Option<crate::links::LinkGraph>,
    pub sig: u64,
    /// [`AppState::link_build_generation`] at request time: a result from an older
    /// generation is dropped (the vault changed while it was building).
    pub generation: u64,
    pub elapsed_ms: u128,
    pub notes: usize,
    pub bodies: usize,
    pub error: Option<String>,
    /// One-line link-cache report (reused/recomputed/timings).
    pub cache: Option<String>,
}

/// Sidebar 「视图」 create/edit form (v0.5.2 views-ui lane). UI-only scratch state:
/// nothing here is persisted; [`AppState::views_form_submit`] writes through the
/// saved-view store (`<vault>/.runenote/views.json`, 0600 atomic).
pub struct ViewsForm {
    pub open: bool,
    /// Id of the view being edited; `None` while creating a new one.
    pub editing: Option<String>,
    pub name: TextEdit,
    pub query: TextEdit,
    pub folder: TextEdit,
    /// Comma-separated tags, split on submit.
    pub tags: TextEdit,
    /// Inline validation / save error shown under the fields.
    pub error: Option<String>,
    /// Delete is two-step: the first press arms it, the second removes the view.
    pub delete_armed: bool,
}

impl Default for ViewsForm {
    fn default() -> Self {
        Self {
            open: false,
            editing: None,
            name: TextEdit::new(""),
            query: TextEdit::new(""),
            folder: TextEdit::new(""),
            tags: TextEdit::new(""),
            error: None,
            delete_armed: false,
        }
    }
}

pub struct AppState {
    pub app_dir: PathBuf,
    pub config: Config,
    pub vault: Option<Vault>,
    pub tabs: Vec<Tab>,
    pub active_tab: Option<usize>,
    pub next_tab_id: u64,
    pub editor: TextEdit,
    pub editor_tab: Option<u64>,
    /// Active chunk when the current note is in large-note chunked edit mode.
    pub editor_chunk: Option<EditorChunk>,
    /// Remember each tab's current chunk offset across preview ↔ edit mode switches.
    pub editor_chunk_anchors: std::collections::HashMap<u64, usize>,
    /// One-based chunk number typed in the chunk bar's 「跳转」 box.
    pub editor_chunk_jump: TextEdit,
    /// The jump box is collapsed to a 「跳块」 button until clicked, so the first edit
    /// frame doesn't pay for a TextInput layout it doesn't need yet.
    pub editor_chunk_jump_open: bool,
    pub last_edit_time: Option<f64>,
    pub left_width: f32,
    pub right_width: f32,
    pub right_tab: RightTab,
    pub palette_open: bool,
    pub palette_query: TextEdit,
    pub palette_index: usize,
    pub quick_open: bool,
    pub quick_query: TextEdit,
    pub quick_index: usize,
    /// 最近打开的笔记（最新在前，最多 [`QUICK_OPEN_RECENT_LEN`] 条，只保留 vault 中仍存在的 rel）。
    pub recent_notes: Vec<String>,
    pub settings_open: bool,
    pub settings_section: SettingsSection,
    /// v0.5.0: settings-center search box (matches section keywords, see
    /// [`settings_search_matches`]). Kept separately from [`SettingsEdits`] because it is
    /// UI state only and never persisted.
    pub settings_search: TextEdit,
    pub edits: SettingsEdits,
    pub view: View,
    pub ai: AiState,
    /// Per-note AI conversations, persisted to `<vault_root>/.runenote/ai-chats.json` (or
    /// `app_dir/.runenote/ai-chats.json` when no vault is configured).
    pub ai_chats: BTreeMap<String, Vec<AiMessage>>,
    /// Root the in-memory `ai_chats` map belongs to. Kept separately from `vault` so a
    /// conversation is always flushed back to the vault it came from, even mid-switch.
    pub ai_chats_root: Option<PathBuf>,
    /// Note rel currently bound to `ai.messages`; [`AI_CHAT_UNBOUND_KEY`] while no note is open.
    pub ai_chat_key: Option<String>,
    pub ai_test_slot: Option<Arc<Mutex<Option<Result<Vec<String>, String>>>>>,
    pub ai_test_result: Option<String>,
    /// Elapsed milliseconds of the last connection test (`AI_TEST_MS_NONE` until it finishes).
    pub ai_test_ms: Arc<AtomicU64>,
    /// v0.4.0 发送前确认：等待用户点「发送」的 AI 请求（`None` = 没有待确认的动作）。
    pub ai_pending: Option<PendingAi>,
    /// v0.4.0 应用前 diff 确认：等待用户点「应用并保存」的写回（`None` = 没有待确认的写回）。
    pub apply_preview: Option<ApplyPreviewState>,
    /// P1: the cross-note rewrite diff awaiting confirmation (independent of the active tab).
    pub cross_apply: Option<CrossApplyState>,
    /// v0.4.0: cached link graph of the open vault + the vault fingerprint it was built from.
    /// Built lazily by [`AppState::ensure_links`], dropped on scan/save/vault switch.
    pub link_graph: Option<crate::links::LinkGraph>,
    pub link_graph_sig: Option<u64>,
    /// Milliseconds of the last link-graph build (perf note in the links panel / log).
    pub link_graph_ms: u128,
    /// Background link-graph build for large vaults (never blocks the UI thread).
    pub link_task: Option<Arc<Mutex<Option<LinkBuildOutcome>>>>,
    pub link_building: bool,
    /// Bumped whenever the cached graph is invalidated or dropped. A background build
    /// remembers the generation it started in; [`AppState::poll_link_build`] discards a
    /// result whose generation is no longer current instead of installing stale data.
    link_build_generation: u64,
    pub link_build_error: Option<String>,
    /// v0.4.0 embedding index (`app_dir/ai-index/<vault-key>/`) for the open vault.
    pub embed_index: EmbedIndexState,
    /// v0.4.0 virtual views loaded from `<vault>/.runenote/views.json`.
    pub views_store: Option<crate::views::ViewsStore>,
    /// Id of the saved view whose results are being shown (or `None`).
    pub active_view_id: Option<String>,
    /// Cached results of [`AppState::active_view_id`] (first [`SAVED_VIEW_RESULT_LIMIT`] rels).
    pub view_results: Vec<String>,
    /// The view id [`AppState::view_results`] belongs to.
    pub view_results_for: Option<String>,
    /// Sidebar create/edit form for saved views (UI-only, never persisted).
    pub views_form: ViewsForm,
    /// v0.4.0: the three built-in layouts plus `app_dir/layouts.json` overrides.
    pub layout_config: crate::layout::LayoutConfig,
    /// Fingerprint of `app_dir/layouts.json` at the last load (focus reload skips no-ops).
    pub layout_sig: Option<u64>,
    pub mcp: Vec<McpServer>,
    /// Last-test summaries loaded from `mcp-state.json`; pruned to the configured servers on save.
    pub mcp_test_cache: BTreeMap<String, mcp::McpTestSummary>,
    pub mcp_form: McpForm,
    /// In-flight connection tests (one per server, so 「全部测试」 can run them in parallel).
    pub mcp_tasks: Vec<McpTask>,
    pub mcp_import_open: bool,
    pub mcp_import_text: TextEdit,
    pub skills: Vec<Skill>,
    pub skills_selected: Option<String>,
    pub skill_name: TextEdit,
    pub skill_desc: TextEdit,
    pub skill_body: TextEdit,
    /// Editable slug (file name) of the selected skill; changing it renames the file.
    pub skill_slug: TextEdit,
    pub skill_enabled: bool,
    pub skill_delete_confirm: bool,
    pub skills_import_open: bool,
    pub skills_import_dir: TextEdit,
    pub skill_preview_open: bool,
    pub skill_preview_text: String,
    /// Plugin directories scanned from `app_dir/plugins`; refreshed on focus/settings open.
    pub plugins: Vec<crate::plugins::PluginEntry>,
    /// Pending per-plugin config edits keyed by `"{id}:{key}"`. Seeded from
    /// `effective_plugin_config` values and flushed by `save_plugin_config_for`.
    pub plugin_config_edits: BTreeMap<String, TextEdit>,
    /// Plugin id whose enable action waits for the user to confirm its
    /// permissions (inline block in settings → plugins). None = no pending ask.
    pub plugin_enable_confirm: Option<String>,
    pub theme: ThemePref,
    pub sync: SyncState,
    pub manifest: SyncManifest,
    pub notify_result: Option<String>,
    pub notify_slot: NotifySlot,
    /// Telegram events inside the 60 s window are merged here.
    pub notify_batch: crate::notify::NotifyBatcher,
    pub git: GitState,
    pub search: SearchState,
    /// In-note find bar (`⌘F`), cleared when the active note changes.
    pub find: FindState,
    pub update: UpdateState,
    pub toast: Option<String>,
    pub toast_until: Option<f64>,
    /// #50: external link the pointer currently hovers in the Markdown preview
    /// (`None` when it leaves or hovers an internal wikilink).
    pub link_hover: Option<String>,
    pub rename_open: bool,
    pub rename_target: Option<String>,
    pub rename_edit: TextEdit,
    pub delete_confirm: bool,
    pub delete_target: Option<String>,
    pub backlinks: Vec<vault::NoteMeta>,
    /// A note/save/vault change happened while backlinks were not visible; recompute when
    /// the right panel shows them again (#62).
    pub backlinks_stale: bool,
    pub note_menu_open: bool,
    pub note_menu_target: Option<String>,
    /// v0.5.0 Lane A: the sidebar's `⋯` overflow menu (new folder / collapse / sort / refresh).
    pub sidebar_menu_open: bool,
    /// #47: target-folder picker for moving a note, opened from the note menu / palette.
    pub move_note_open: bool,
    pub move_note_target: Option<String>,
    /// Parsed note bodies keyed by rel path, invalidated by (mtime, size) or explicit clears.
    pub body_cache: std::collections::HashMap<String, BodyCacheEntry>,
    /// Background body prefetch shared with its worker threads (v23 open-fast).
    pub body_prefetch: BodyPrefetch,
    /// Runtime waker for scheduling a follow-up frame; installed next to the image cache.
    /// Headless runs and tests keep `None`.
    pub repaint_waker: Option<rune::Waker>,
    /// Tab id whose first preview paint should be a skeleton (set on every open/switch).
    /// Interior mutability because `view` takes `&AppState` but consumes the marker.
    pub preview_first_paint: std::cell::RefCell<Option<u64>>,
    /// Note rel the user explicitly asked to render despite being ≥ [`PREVIEW_LARGE_BYTES`].
    pub preview_render_large: Option<String>,
    /// Whether background body prefetch runs. Only the real GUI enables it, so headless
    /// tests stay deterministic and fast.
    pub prefetch_enabled: bool,
    /// Background search worker: it owns the persistent derived index
    /// (`app_dir/search-index/<vault-key>/`) and answers queries off the UI thread.
    /// Spawned lazily by [`AppState::ensure_search_worker`]; the vault is its only source.
    pub search_worker: Option<crate::search_worker::SearchWorker>,
    /// Rendered Markdown previews keyed by note/mtime/width/theme/source (#63). Interior
    /// mutability because `view` takes `&AppState` but fills the cache on a miss.
    pub preview_cache: std::cell::RefCell<PreviewCache>,
    /// Bumped whenever the vault's note list is replaced (initial install, refresh, switch,
    /// close). Render caches that derive from vault contents key on it.
    pub vault_generation: u64,
    /// Right-panel render caches (P1-6 semantic related, B4 AI Markdown). Interior mutability
    /// because `view` takes `&AppState` but fills them on a miss.
    pub right_cache: std::cell::RefCell<crate::view::right_panel::RightPanelCache>,
    /// Shared image cache for Markdown previews (Rune decodes files off-thread).
    pub image_cache: std::rc::Rc<rune::ImageCache>,
    /// Last successfully pasted image digest + monotonic time; suppresses duplicate paste
    /// deliveries for the same clipboard image within a short window.
    pub last_image_paste: Option<([u8; 32], std::time::Instant)>,
    /// Text queued for the OS clipboard; flushed to `Tx::copy` on the next poll tick.
    pub clipboard_copy: Option<String>,
    /// Set by `⌘⇧V` / the "从剪贴板新建笔记" command; `poll` performs the async
    /// `tx.read_clipboard` and creates the note on the next frame.
    pub clipboard_new_pending: bool,
    /// v0.3.8: Vault 切换弹窗（侧栏顶部标题 / 设置「切换 Vault…」/ `⌘⇧O` / 命令面板）。
    pub vault_switcher_open: bool,
    /// v0.3.8: 「打开其他 Vault…」已点击；`poll` 调 `tx.open_folder` 弹系统文件夹选择器。
    pub vault_picker_pending: bool,
    /// The >200KB preview warning was dismissed for the active tab ("查看全文").
    pub preview_full: bool,
    /// File-tree ordering (#8).
    pub tree_sort: TreeSort,
    /// Vault path whose scan was deferred past the first frame (#71).
    pub vault_pending: Option<PathBuf>,
    /// Incremental first-screen scan in progress (#69); `Some` until the walk finishes.
    pub scan_session: Option<vault::ScanSession>,
    /// Background rescan reconciling a warm cache install with the disk (stale-while-
    /// revalidate startup). `None` when no warm install is pending; its generation is
    /// checked against [`Self::vault_generation`] so a switched vault never mixes in.
    pub vault_rescan: Option<crate::vault_cache::Rescan>,
    /// v0.6.1 startup-smooth: warm-start cache read running on a worker thread.
    vault_cache_load: Option<crate::vault_cache::CacheLoadTask>,
    /// v0.6.1 startup-smooth: snapshot write running on a worker thread.
    vault_cache_save: Option<crate::vault_cache::SaveTask>,
    /// Snapshot queued behind the running write (keeps writes in order: two atomic
    /// renames racing could otherwise leave the older snapshot on disk).
    vault_cache_save_next: Option<(PathBuf, crate::vault_cache::VaultSnapshot)>,
    /// v0.6.1 startup-io: AI conversation store read running on a worker thread.
    ai_chats_load: Option<AiChatsLoadTask>,
    /// Epoch of the in-memory chat map. Bumped whenever a vault is adopted or the map is
    /// replaced, so a read started earlier is discarded instead of installed.
    ai_chats_epoch: u64,
    /// v0.6.1 startup-io: `views.json` read running on a worker thread.
    views_load: Option<ViewsLoadTask>,
    /// v0.6.1 startup-smooth: link-graph warm-up after the first interactive frame.
    link_preload: Option<LinkPreloadTask>,
    /// v0.6.1 startup-smooth: background git state probe after a vault install.
    git_refresh: Option<GitRefreshTask>,
    /// v0.6.1 startup-smooth: debounce marker for a config write an install used to
    /// do synchronously (`Some(f64::NEG_INFINITY)` arms it, `poll` stamps `t`).
    config_save_at: Option<f64>,
    /// Start instant of this shell for the `startup:` timeline log.
    startup_t0: Option<std::time::Instant>,
    /// The first-frame line was already written.
    startup_first_frame: bool,
    /// Start instant of the running scan, for the elapsed-ms log (#61).
    pub scan_started: Option<std::time::Instant>,
    /// Notes + elapsed ms of the last finished scan (#61), shown in the sidebar.
    pub last_scan: Option<ScanSummary>,
    /// Rows the sidebar file tree may paint (#65); grows by [`TREE_PAGE_SIZE`] via 「显示更多」.
    pub tree_limit: usize,
    /// Timestamp of the last successful save, shown in the status bar (#84).
    pub last_saved_at: Option<String>,
    /// Focus mode hides the sidebar and right panel (#82).
    pub focus_mode: bool,
    /// Shortcut cheat sheet overlay (#83).
    pub keys_help_open: bool,
    /// Tab context menu (#80).
    pub tab_menu_open: bool,
    pub tab_menu_target: Option<u64>,
    /// Debounce marker for the external-change check after the window regains focus (#76).
    pub focus_check_at: Option<f64>,
    /// #42: debounce marker for persisting the window frame after a move/resize.
    /// `Some(f64::NEG_INFINITY)` arms it; `poll` stamps `t` and saves once it settles.
    pub window_save_at: Option<f64>,
    /// v0.5: debounce marker for writing `last_note` to `config.json` after an open/switch.
    /// `Some(f64::NEG_INFINITY)` arms it; `poll` stamps `t` and saves once it settles
    /// (see [`Self::poll_last_note_save`]). Window close still persists unconditionally.
    pub last_note_save_at: Option<f64>,
    /// v0.5: true for the GUI shell path ([`Self::setup_shell`]), which is driven by
    /// `app::poll` and can therefore flush debounced config saves. Synchronous setup paths
    /// (headless scene renders, tests) keep writing config immediately so nothing is lost
    /// without an event loop.
    pub defer_config_saves: bool,
    /// Fingerprint of the last vault scan, used to detect external modifications (#76).
    pub vault_sig: Option<u64>,
    /// Fingerprint of `mcp.json` + the skill files, refreshed on focus so external edits
    /// reload without a restart (#32).
    pub mcp_skills_sig: Option<u64>,
    /// 设置「恢复此分区默认」二次确认：等待二次点击的分区（`None` = 未在确认中）。
    pub settings_reset_section: Option<SettingsSection>,
    /// 首次点击后由 `poll` 写入 `t + 5.0`；`t` 越过该点线则自动取消确认。
    pub settings_reset_until: Option<f64>,
    /// 设置对话框内「恢复此分区默认」首次点击后置 `true`，由 `poll` 转为
    /// `settings_reset_until`（view 写不出帧时间 t，故拆两步）。
    pub settings_reset_arm: bool,
    /// v0.5.1 单页首次引导弹窗：启动时 `!config.onboarding_done` 则为 `true`；
    /// 命令面板 `onboarding` 可随时重新打开。
    pub onboarding_open: bool,
    /// 引导 AI 表单的三个草稿字段（未配置 AI 时显示；点「保存并让 AI 接管」才写进 `config.ai`）。
    pub onboarding_ai_base: TextEdit,
    pub onboarding_ai_key: TextEdit,
    pub onboarding_ai_model: TextEdit,
    /// 未配置表单的内联错误（Base URL / 模型为空时设置；不改动即不关引导）。
    pub onboarding_ai_error: Option<String>,
}

/// #49: 把笔记首行 `# 标题` 转成一个安全的文件名 slug：保留字母、数字、中日韩
/// 字符和常见标点；空格/不安全字符折叠成 `-`；去掉首尾 `-`；空结果回落「未命名」。
pub fn auto_title_slug(title: &str) -> String {
    let mut out: Vec<char> = Vec::new();
    let mut prev_dash = false;
    for c in title.chars() {
        let keep = c.is_alphanumeric()
            || matches!(c, '-' | '_' | '。' | '，' | '、' | ' ' | '.');
        if keep {
            if c == ' ' || c == '.' {
                if !prev_dash {
                    out.push('-');
                    prev_dash = true;
                }
            } else {
                out.push(c);
                prev_dash = false;
            }
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let slug: String = out.into_iter().collect();
    let slug = slug.trim_matches('-');
    if slug.is_empty() { "未命名".to_string() } else { slug.to_string() }
}

/// 提取 draft 的标题：扫描行，跳过空行和其他级别的标题，取第一个 `# 标题`
/// （一级标题）；遇到正文行就停止，所以正文里的 `#` 不会被当成标题。
fn first_hash_heading(draft: &str) -> Option<String> {
    for line in draft.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("# ") {
            let rest = rest.trim();
            return if rest.is_empty() { None } else { Some(rest.to_string()) };
        }
        if trimmed.starts_with('#') {
            // 其他级别的标题（## / ### …）不是笔记标题，继续找。
            continue;
        }
        // 第一段正文：标题只能出现在正文之前。
        return None;
    }
    None
}

impl AppState {
/// #49: 当前活跃标签仍是自动命名的「未命名…md」，且草稿首行是 `# 标题`，则把它重命名为
/// `<slug>.md`（不覆盖同名，失败保持原名并 toast）。返回新 rel；未改名返回 None。
/// 不破坏 tab 路径/内容之外的任何状态：只有 `note_path` / `title` 跟着改。
pub fn auto_rename_untitled_tab(&mut self) -> Option<String> {
    if !self.config.auto_rename_untitled_notes {
        return None;
    }
    let Some(idx) = self.active_tab else { return None };
    let tab = self.tabs.get(idx)?;
    let rel = tab.note_path.clone();
    // 只处理「未命名…md」：首次保存后不再二次重命名，也不碰用户自己命名的笔记。
    if !rel.trim_end_matches(".md").starts_with("未命名") {
        return None;
    }
    let heading = first_hash_heading(&tab.draft)?;
    let slug = auto_title_slug(&heading);
    let new_rel = format!("{slug}.md");
    if new_rel == rel {
        // 标题就是「未命名」：没有可改的名字，也别每次保存都报冲突。
        return None;
    }
    let root = self.vault.as_ref().map(|v| v.root.clone())?;
    if root.join(&new_rel).exists() {
        // 不覆盖同名：失败保持原名并 toast。
        self.set_toast(format!("自动命名失败：已存在 {new_rel}"));
        return None;
    }
    match vault::rename_note(&root, &rel, &new_rel) {
        Ok(new_rel) => {
            let tab = self.tabs.get_mut(idx)?;
            tab.note_path = new_rel.clone();
            tab.title = Path::new(&new_rel)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&new_rel)
                .to_string();
            self.refresh_vault();
            self.set_toast(format!("已自动命名为 {new_rel}"));
            Some(new_rel)
        }
        Err(e) => {
            self.set_toast(format!("自动命名失败：{e}"));
            None
        }
    }
}
}

/// #78: truncate a tab title to at most `max_chars` visible characters, keeping whole
/// characters (no UTF-8 splitting). Returns the original when it already fits.
pub fn truncate_title(title: &str, max_chars: usize) -> String {
    if title.chars().count() <= max_chars {
        return title.to_string();
    }
    title.chars().take(max_chars.saturating_sub(1)).collect::<String>() + "…"
}

/// Turn selected text into an ordinary Markdown blockquote followed by an empty
/// `旁注：` line: `> 原文` + blank line + `旁注：`. Blank selected lines become a
/// bare `>` so the quote never breaks. `None` when only whitespace is selected.
pub fn marginalia_block(selected: &str) -> Option<String> {
    if selected.trim().is_empty() {
        return None;
    }
    let selected = selected.trim_end_matches(['\r', '\n']);
    let mut out = String::new();
    for line in selected.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        out.push('>');
        if !line.is_empty() {
            out.push(' ');
            out.push_str(line);
        }
        out.push('\n');
    }
    out.push_str("\n旁注：");
    Some(out)
}

impl AppState {
    pub fn setup(app_dir: PathBuf, vault_override: Option<PathBuf>) -> Self {
        Self::setup_inner(app_dir, vault_override, false)
    }

    /// Startup path used by the real app (#71): everything except the vault scan is ready, so
    /// frame one can paint the shell while the (potentially slow) scan runs later via
    /// [`Self::flush_pending_vault`] — driven by `on_ready` + `poll`.
    pub fn setup_shell(app_dir: PathBuf, vault_override: Option<PathBuf>) -> Self {
        Self::setup_inner(app_dir, vault_override, true)
    }

    fn setup_inner(app_dir: PathBuf, vault_override: Option<PathBuf>, defer_vault: bool) -> Self {
        let config = load_config(&app_dir);
        let edits = SettingsEdits::from_config(&config);
        let left_width = config.left_width.max(120.0);
        let right_width = config.right_width.max(160.0);
        // scan once at startup; focus/settings refresh through `reload_plugins`.
        let plugins = crate::plugins::scan_plugins(&app_dir);
        // v0.5.1: 新装或旧 config.json（缺字段 → serde 默认 false）启动时弹一次引导。
        // 只在真实 GUI 启动路径（`setup_shell`）弹：headless 的 `setup`（capture、场景渲染、
        // 全部验收测试）保持安静，否则一个模态引导会抢走这些测试的点击与焦点。
        let onboarding_open = defer_vault && !config.onboarding_done;
        let onboarding_ai_base = TextEdit::new(&config.ai.base_url);
        let onboarding_ai_key = TextEdit::new(&config.ai.api_key);
        let onboarding_ai_model = TextEdit::new(&config.ai.model);
        let mut s = AppState {
            app_dir,
            theme: config.theme,
            config,
            vault: None,
            tabs: Vec::new(),
            active_tab: None,
            next_tab_id: 1,
            editor: TextEdit::new(""),
            editor_tab: None,
            editor_chunk: None,
            editor_chunk_anchors: std::collections::HashMap::new(),
            editor_chunk_jump: TextEdit::new(""),
            editor_chunk_jump_open: false,
            last_edit_time: None,
            left_width,
            right_width,
            right_tab: RightTab::Ai,
            palette_open: false,
            palette_query: TextEdit::new(""),
            palette_index: 0,
            quick_open: false,
            quick_query: TextEdit::new(""),
            quick_index: 0,
            recent_notes: Vec::new(),
            settings_open: false,
            settings_section: SettingsSection::General,
            settings_search: TextEdit::new(""),
            edits,
            view: View::Notes,
            ai: AiState::default(),
            ai_chats: BTreeMap::new(),
            ai_chats_root: None,
            ai_chat_key: None,
            ai_test_slot: None,
            ai_test_result: None,
            ai_test_ms: Arc::new(AtomicU64::new(crate::ai::AI_TEST_MS_NONE)),
            ai_pending: None,
            apply_preview: None,
            cross_apply: None,
            link_graph: None,
            link_graph_sig: None,
            link_graph_ms: 0,
            link_task: None,
            link_building: false,
            link_build_generation: 0,
            link_build_error: None,
            embed_index: EmbedIndexState::default(),
            views_store: None,
            active_view_id: None,
            view_results: Vec::new(),
            view_results_for: None,
            views_form: ViewsForm::default(),
            layout_config: crate::layout::LayoutConfig::builtin(),
            layout_sig: None,
            mcp: Vec::new(),
            mcp_test_cache: BTreeMap::new(),
            mcp_form: McpForm::default(),
            mcp_tasks: Vec::new(),
            mcp_import_open: false,
            mcp_import_text: TextEdit::new(""),
            skills: Vec::new(),
            skills_selected: None,
            skill_name: TextEdit::new(""),
            skill_desc: TextEdit::new(""),
            skill_body: TextEdit::new(""),
            skill_slug: TextEdit::new(""),
            skill_enabled: false,
            skill_delete_confirm: false,
            skills_import_open: false,
            skills_import_dir: TextEdit::new(""),
            skill_preview_open: false,
            skill_preview_text: String::new(),
            plugins,
            plugin_config_edits: BTreeMap::new(),
            plugin_enable_confirm: None,
            sync: SyncState::default(),
            manifest: SyncManifest::default(),
            notify_result: None,
            notify_slot: Arc::new(Mutex::new(None)),
            notify_batch: crate::notify::NotifyBatcher::default(),
            git: GitState::default(),
            search: SearchState::default(),
            find: FindState::default(),
            update: UpdateState::default(),
            toast: None,
            toast_until: None,
            link_hover: None,
            rename_open: false,
            rename_target: None,
            rename_edit: TextEdit::new(""),
            delete_confirm: false,
            delete_target: None,
            backlinks: Vec::new(),
            backlinks_stale: true,
            note_menu_open: false,
            sidebar_menu_open: false,
            note_menu_target: None,
            move_note_open: false,
            move_note_target: None,
            body_cache: std::collections::HashMap::new(),
            body_prefetch: BodyPrefetch::default(),
            repaint_waker: None,
            preview_first_paint: std::cell::RefCell::new(None),
            preview_render_large: None,
            prefetch_enabled: false,
            search_worker: None,
            preview_cache: std::cell::RefCell::new(PreviewCache::new()),
            vault_generation: 0,
            right_cache: std::cell::RefCell::new(crate::view::right_panel::RightPanelCache::default()),
            // The real runtime replaces this cache with a waker-backed one in `AppSpec::setup`;
            // headless runs and tests keep the no-op waker.
            image_cache: std::rc::Rc::new(rune::ImageCache::new(std::sync::Arc::new(|| {}))),
            last_image_paste: None,
            clipboard_copy: None,
            clipboard_new_pending: false,
            vault_switcher_open: false,
            vault_picker_pending: false,
            preview_full: false,
            tree_sort: TreeSort::Name,
            vault_pending: None,
            scan_session: None,
            vault_rescan: None,
            vault_cache_load: None,
            vault_cache_save: None,
            vault_cache_save_next: None,
            ai_chats_load: None,
            ai_chats_epoch: 0,
            views_load: None,
            link_preload: None,
            git_refresh: None,
            config_save_at: None,
            startup_t0: Some(std::time::Instant::now()),
            startup_first_frame: false,
            scan_started: None,
            last_scan: None,
            tree_limit: TREE_PAGE_SIZE,
            last_saved_at: None,
            focus_mode: false,
            keys_help_open: false,
            tab_menu_open: false,
            tab_menu_target: None,
            focus_check_at: None,
            window_save_at: None,
            last_note_save_at: None,
            defer_config_saves: defer_vault,
            vault_sig: None,
            mcp_skills_sig: None,
            settings_reset_section: None,
            settings_reset_until: None,
            settings_reset_arm: false,
            onboarding_open,
            onboarding_ai_base,
            onboarding_ai_key,
            onboarding_ai_model,
            onboarding_ai_error: None,
        };
        // v0.4.0: the three built-in layouts + `app_dir/layouts.json` overrides. A missing
        // file falls back to the built-ins, migrated from the legacy left/right widths.
        s.layout_config = crate::layout::LayoutConfig::load(&s.app_dir);
        if s.layout_config.notes().iter().any(|n| n.contains("未找到")) {
            let legacy_left = (s.config.left_width - Config::default().left_width).abs() > 0.5;
            let legacy_right = (s.config.right_width - Config::default().right_width).abs() > 0.5;
            if legacy_left || legacy_right {
                s.layout_config.apply_legacy_widths(
                    legacy_left.then_some(s.config.left_width),
                    legacy_right.then_some(s.config.right_width),
                );
            }
        }
        s.layout_sig = Some(file_signature(&crate::layout::layout_path(&s.app_dir)));
        s.sync_layout_widths();
        s.mcp = mcp::load_mcp(&mcp_path(&s.app_dir));
        // A missing or corrupt cache is silently ignored; only test summaries are restored.
        s.mcp_test_cache = mcp::load_mcp_state(&mcp_state_path(&s.app_dir));
        mcp::apply_test_summaries(&mut s.mcp, &s.mcp_test_cache);
        s.skills = skills::scan_skills(&skills_dir(&s.app_dir));
        s.mcp_skills_sig = Some(mcp_skills_signature(&s.app_dir));
        if let Some(first) = s.skills.first() {
            let slug = first.slug.clone();
            s.select_skill(&slug);
        }
        s.manifest = sync::load_manifest(&sync_state_path(&s.app_dir));
        let vault_path = vault_override
            .or_else(|| s.config.vault_path.as_ref().map(PathBuf::from))
            .unwrap_or_else(|| default_vault_path());
        // Per-note AI conversations live inside the vault. Load them once the root is known
        // (before the scan is deferred or run) and migrate a pre-vault app_dir file only when
        // this vault has no store yet. Bind the no-note conversation now so it is restored
        // even when the vault is empty.
        s.ai_chats_root = Some(vault_path.clone());
        if defer_vault {
            // v0.6.1 startup-io: the SMB read is deferred; `poll_ai_chats_load` merges it
            // in without clobbering conversations created meanwhile.
            s.start_ai_chats_load(&vault_path);
        } else {
            // Headless / synchronous setup keeps the deterministic inline read.
            s.ai_chats = load_ai_chats_with_legacy_migration(&vault_path, &s.app_dir);
            s.sync_ai_chat_to_active();
        }
        // v0.3.8: 当前 vault 保证在最近列表里（旧 config.json 可能从没记过它）。
        s.remember_vault(&vault_path);
        if defer_vault {
            s.vault_pending = Some(vault_path);
        } else {
            let _ = s.open_vault(&vault_path);
        }
        s
    }

    /// Run the vault scan that [`Self::setup_shell`] deferred (#71). Returns true when a scan ran.
    pub fn flush_pending_vault(&mut self) -> bool {
        let mut ran = false;
        if let Some(path) = self.vault_pending.take() {
            if let Err(e) = self.start_vault_scan(&path) {
                self.set_toast(format!("打开 vault 失败: {e}"));
                return true;
            }
            ran = true;
        }
        if self.scan_session.is_some() {
            while !self.step_vault_scan(usize::MAX) {}
            ran = true;
        }
        ran
    }

    pub fn persist_config(&self) {
        #[cfg(test)]
        count_config_save();
        let _ = save_config(&self.app_dir, &self.config);
    }

    /// v0.5: flush the debounced `last_note` write, driven from `app::poll`.
    ///
    /// Opening/switching notes only updates `config.last_note` in memory and arms
    /// [`Self::last_note_save_at`]; this writes `config.json` once the change settled for
    /// [`LAST_NOTE_SAVE_DEBOUNCE_SECS`] (or immediately on window close, which already calls
    /// [`Self::persist_config`]). Returns true when the config was written.
    pub fn poll_last_note_save(&mut self, t: f64) -> bool {
        let Some(since) = self.last_note_save_at else { return false };
        if since == f64::NEG_INFINITY {
            self.last_note_save_at = Some(t);
            return false;
        }
        if t - since < LAST_NOTE_SAVE_DEBOUNCE_SECS {
            return false;
        }
        self.last_note_save_at = None;
        self.persist_config();
        true
    }

    pub fn open_vault(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.start_vault_scan(path)?;
        while !self.step_vault_scan(usize::MAX) {}
        Ok(())
    }

    /// Validate (or create the default) vault and start an incremental scan (#69). The walk is
    /// advanced by [`Self::step_vault_scan`] so the sidebar can paint 「扫描中… 已 N 个文件」.
    pub fn start_vault_scan(&mut self, path: &std::path::Path) -> Result<(), String> {
        if !path.exists() {
            if is_default_vault_path(path) {
                create_default_vault(path).map_err(|e| e.to_string())?;
            } else {
                return Err(format!("vault 不存在: {}", path.display()));
            }
        }
        self.scan_started = Some(std::time::Instant::now());
        self.scan_session = Some(vault::ScanSession::new(path));
        Ok(())
    }

    /// Advance the running scan by at most `budget` directory entries. Returns true when it
    /// finished and the scanned vault was installed.
    pub fn step_vault_scan(&mut self, budget: usize) -> bool {
        let Some(session) = self.scan_session.as_mut() else { return false };
        if !session.step(budget) {
            return false;
        }
        let session = self.scan_session.take().expect("scan session checked above");
        let root = session.root().to_path_buf();
        let (notes, dirs, sizes) = session.finish_with_sizes();
        let ms = self.scan_started.take().map(|t| t.elapsed().as_millis()).unwrap_or(0);
        // #66: remove abandoned atomic-write temp files from earlier crashes.
        vault::cleanup_stale_tmp_files(&root, std::time::SystemTime::now(), vault::TMP_FILE_MAX_AGE);
        // The walk already stat'd every note: reuse it for the fingerprint and the cache
        // instead of walking the vault a second time (expensive on SMB).
        let snap_at = std::time::Instant::now();
        let snapshot = crate::vault_cache::snapshot(&root, &notes, &dirs, &sizes);
        let snapshot_ms = snap_at.elapsed().as_millis();
        let install_at = std::time::Instant::now();
        self.install_scanned_vault(root, notes, dirs, ms, Some(snapshot.signature));
        self.startup_log(&format!(
            "install {} ms (cold scan {ms} ms)",
            install_at.elapsed().as_millis()
        ));
        // v0.6.1 startup-io: the 8k-note JSON encode + write runs on a worker (same
        // ordered writer as the warm path), never on the UI thread after a cold walk.
        self.queue_vault_cache_save(snapshot);
        self.startup_log(&format!(
            "snapshot store queued ({snapshot_ms} ms to build, cold scan)"
        ));
        true
    }

    /// Startup vault load with stale-while-revalidate: a valid metadata cache is
    /// installed immediately (the UI never waits for a slow full walk) and the vault is
    /// reconciled by a background rescan; without a usable cache this starts the normal
    /// budgeted scan. The vault stays the only source of truth either way.
    pub fn begin_vault_load(&mut self, path: &std::path::Path) -> Result<(), String> {
        if !path.exists() {
            if is_default_vault_path(path) {
                create_default_vault(path).map_err(|e| e.to_string())?;
            } else {
                return Err(format!("vault 不存在: {}", path.display()));
            }
        }
        // Headless renders keep the deterministic synchronous walk (scenes must not depend
        // on leftover cache files).
        if crate::app::headless_scene_run() {
            return self.start_vault_scan(path);
        }
        let load_started = std::time::Instant::now();
        match crate::vault_cache::load(&self.app_dir, path) {
            crate::vault_cache::CacheLoad::Hit(snapshot) => {
                let ms = load_started.elapsed().as_millis();
                let notes = crate::vault_cache::notes_from_snapshot(&snapshot);
                let dirs = snapshot.dirs.clone();
                crate::log::log_line(
                    &self.app_dir,
                    &format!("vault cache hit: {} notes in {} ms ({})", notes.len(), ms, path.display()),
                );
                self.install_scanned_vault(path.to_path_buf(), notes, dirs, ms, Some(snapshot.signature));
                let generation = self.vault_generation;
                self.vault_rescan = Some(crate::vault_cache::spawn_rescan(path, generation));
                Ok(())
            }
            crate::vault_cache::CacheLoad::Miss => self.start_vault_scan(path),
            crate::vault_cache::CacheLoad::Invalid(why) => {
                crate::log::log_line(&self.app_dir, &format!("vault cache discarded: {why}"));
                self.start_vault_scan(path)
            }
        }
    }

    /// Install a finished walk (or a cache snapshot) as the open vault. `signature` is the
    /// `scan_signature` fingerprint of the same contents when the caller already has it.
    fn install_scanned_vault(
        &mut self,
        root: PathBuf,
        notes: Vec<NoteMeta>,
        dirs: Vec<String>,
        ms: u128,
        signature: Option<u64>,
    ) {
        let mut expanded = BTreeSet::new();
        for d in &dirs {
            if !d.contains('/') {
                expanded.insert(d.clone());
            }
        }
        let summary = ScanSummary { notes: notes.len(), ms };
        self.vault_generation = self.vault_generation.wrapping_add(1);
        self.vault = Some(Vault { root: root.clone(), notes, dirs, expanded_dirs: expanded, ..Default::default() });
        self.config.vault_path = Some(root.to_string_lossy().to_string());
        self.push_recent_vault(&root);
        // v0.6.1 startup-smooth: the install no longer writes config.json, shells
        // out to git or reads the whole link cache on the UI thread.
        self.schedule_config_save();
        if self.defer_config_saves {
            self.start_git_refresh();
        } else {
            self.refresh_git_state();
        }
        self.body_cache.clear();
        self.preview_cache.borrow_mut().clear();
        self.vault_sig = Some(signature.unwrap_or_else(|| scan_signature(&root)));
        self.refresh_search();
        // v0.6.1 search-warm: pre-sync the index in the background once startup settles,
        // so the first keystroke (and the first v2 schema rebuild) does not wait for it.
        self.schedule_search_warm();
        self.tree_limit = TREE_PAGE_SIZE;
        // v0.4.0: the link graph, the saved views and the embedding index all belong to
        // the vault that was just installed.
        self.clear_links();
        // Warm the links panel from the persisted graph (no body reads when the
        // cache is fully valid); a stale cache is left for `ensure_links`. On the
        // shell path this happens on a worker after the first frame.
        if self.defer_config_saves {
            self.start_link_preload();
        } else {
            self.preload_links_cache();
        }
        self.load_views_for_vault();
        self.reset_embed_index_for_vault();
        self.record_scan(summary);
        if self.tabs.is_empty() {
            let (welcome, source) = {
                let v = self.vault.as_ref();
                let notes = v.map(|v| v.notes.as_slice()).unwrap_or(&[]);
                // Restore the note that was active when the app last ran, if it still exists.
                let restored = self
                    .config
                    .last_note
                    .clone()
                    .filter(|rel| notes.iter().any(|n| &n.rel == rel));
                if let Some(rel) = restored {
                    (Some(rel), "last-note")
                } else if let Some(rel) = vault::resolve_wikilink(notes, "欢迎") {
                    (Some(rel), "welcome")
                } else {
                    (v.and_then(|v| v.notes.first().map(|n| n.rel.clone())), "first-note")
                }
            };
            if let Some(rel) = welcome {
                let open_at = std::time::Instant::now();
                self.open_note(&rel);
                self.startup_log(&format!(
                    "open {source} {} ms",
                    open_at.elapsed().as_millis()
                ));
            }
        }
    }

    /// Persist a scan snapshot under `app_dir/vault-cache/` (never in the vault). A failed
    /// write only costs the next start its warm path, so it is logged, not surfaced.
    fn store_vault_cache(&self, snapshot: crate::vault_cache::VaultSnapshot) {
        if crate::app::headless_scene_run() {
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        if let Err(e) = crate::vault_cache::save(&self.app_dir, &root, &snapshot) {
            crate::log::log_line(&self.app_dir, &format!("vault cache write failed: {e}"));
        }
    }

    /// Poll the background rescan started by [`Self::begin_vault_load`]. When it finished,
    /// merge the result into the installed vault (added/removed/renamed notes, changed
    /// mtimes) and refresh the derived UI state. Returns true when the vault was updated.
    pub fn poll_vault_rescan(&mut self) -> bool {
        let Some(task) = self.vault_rescan.as_ref() else { return false };
        let Some(outcome) = task.try_recv() else { return false };
        let root = task.root.clone();
        let generation = task.generation;
        self.vault_rescan = None;
        // A switch/refresh/other install since the task started means this result is stale.
        if generation != self.vault_generation {
            return false;
        }
        let Some(v) = self.vault.as_ref() else { return false };
        if v.root != root {
            return false;
        }
        let merge_at = std::time::Instant::now();
        let diff = crate::vault_cache::diff(&v.notes, &v.dirs, &outcome.notes, &outcome.dirs);
        let ms = outcome.elapsed.as_millis();
        // The snapshot (signature hash included) was built on the rescan worker:
        // this thread never re-serializes the 8k-note list, even for a no-op merge.
        let snapshot = outcome.snapshot;
        let snapshot_ms = outcome.snapshot_ms;
        if diff.is_empty() {
            // Cache already matched the disk: adopt the fresh signature and snapshot age.
            self.vault_sig = Some(snapshot.signature);
            self.queue_vault_cache_save(snapshot);
            self.startup_log(&format!(
                "rescan merge {} ms (no changes, snapshot {snapshot_ms} ms)",
                merge_at.elapsed().as_millis()
            ));
            crate::log::log_line(
                &self.app_dir,
                &format!("vault rescan: no changes ({} notes in {} ms)", outcome.notes.len(), ms),
            );
            return false;
        }
        // #70: keep valid cached bodies, drop entries for notes that disappeared.
        retain_existing_bodies(&mut self.body_cache, &outcome.notes);
        // #63: a rescan can change any note's mtime/content; drop rendered previews.
        self.preview_cache.borrow_mut().clear();
        if let Some(v) = &mut self.vault {
            v.set_contents(outcome.notes, outcome.dirs);
        }
        self.vault_generation = self.vault_generation.wrapping_add(1);
        self.vault_sig = Some(snapshot.signature);
        self.refresh_search();
        self.schedule_search_warm();
        if self.git.is_repo {
            self.git.last_commit = crate::git::last_commit_short(&root);
        }
        // Any rescan can change a note body: the cached link graph is dropped and rebuilt
        // lazily, and visible backlinks are recomputed.
        self.invalidate_links();
        self.refresh_backlinks();
        self.record_scan(ScanSummary { notes: snapshot.notes.len(), ms });
        crate::log::log_line(
            &self.app_dir,
            &format!("vault rescan merged: {} ({} notes in {} ms)", diff.summary(), snapshot.notes.len(), ms),
        );
        self.queue_vault_cache_save(snapshot);
        self.startup_log(&format!(
            "rescan merge {} ms ({} notes, snapshot {snapshot_ms} ms)",
            merge_at.elapsed().as_millis(),
            self.vault.as_ref().map(|v| v.notes.len()).unwrap_or(0)
        ));
        true
    }

    /// v0.6.1 startup-smooth: GUI-shell variant of [`Self::begin_vault_load`]. The
    /// cache read/parse runs on a worker thread; [`Self::poll_vault_cache_load`]
    /// installs it (or falls back to the budgeted walk) on a later frame.
    pub fn begin_vault_load_deferred(&mut self, path: &Path) -> Result<(), String> {
        if !path.exists() {
            if is_default_vault_path(path) {
                create_default_vault(path).map_err(|e| e.to_string())?;
            } else {
                return Err(format!("vault 不存在: {}", path.display()));
            }
        }
        if !self.defer_config_saves || crate::app::headless_scene_run() {
            return self.begin_vault_load(path);
        }
        self.startup_log("vault open requested");
        let generation = self.vault_generation;
        self.vault_cache_load = Some(crate::vault_cache::spawn_load(
            self.app_dir.clone(),
            path.to_path_buf(),
            generation,
        ));
        Ok(())
    }

    /// One poll of the deferred startup work: warm-cache install, rescan merge,
    /// link preload, git probe, debounced config write and background snapshot
    /// save. Returns true when something the UI shows changed.
    pub fn poll_startup_work(&mut self, t: f64) -> bool {
        let mut changed = false;
        if self.poll_vault_cache_load() {
            changed = true;
        }
        if self.poll_ai_chats_load() {
            changed = true;
        }
        if self.poll_views_load() {
            changed = true;
        }
        if self.poll_vault_rescan() {
            changed = true;
        }
        if self.poll_link_preload() {
            changed = true;
        }
        if self.poll_git_refresh() {
            changed = true;
        }
        if self.poll_config_save(t) {
            changed = true;
        }
        if self.poll_vault_cache_save() {
            changed = true;
        }
        changed
    }

    /// True while any deferred startup task has work left (wake-up scheduling).
    pub fn startup_work_pending(&self) -> bool {
        self.vault_cache_load.is_some()
            || self.ai_chats_load.is_some()
            || self.views_load.is_some()
            || self.vault_rescan.is_some()
            || self.link_preload.is_some()
            || self.git_refresh.is_some()
            || self.vault_cache_save.is_some()
            || self.vault_cache_save_next.is_some()
            || self.config_save_at.is_some()
    }

    /// Log the first frame once (the first poll after `on_ready`).
    pub fn note_first_frame(&mut self) {
        if self.startup_first_frame || !crate::state::ui_ready() {
            return;
        }
        self.startup_first_frame = true;
        self.startup_log("first frame");
    }

    /// `startup:` timeline line with the elapsed ms since this shell was built.
    /// Only the GUI shell path logs; headless renders and synchronous setup
    /// paths never write a log file for it.
    fn startup_log(&self, stage: &str) {
        if !self.defer_config_saves || crate::app::headless_scene_run() {
            return;
        }
        let ms = self.startup_t0.map(|t| t.elapsed().as_millis()).unwrap_or(0);
        crate::log::log_line(&self.app_dir, &format!("startup: {stage} ({ms} ms)"));
    }

    /// Install the background cache read, or start the budgeted walk on a miss /
    /// an untrusted cache (the vault is the only source of truth either way).
    fn poll_vault_cache_load(&mut self) -> bool {
        let Some(task) = self.vault_cache_load.as_ref() else { return false };
        let Some(outcome) = task.try_recv() else { return false };
        let elapsed = task.elapsed().as_millis();
        let root = task.root.clone();
        let generation = task.generation;
        self.vault_cache_load = None;
        if generation != self.vault_generation {
            return false;
        }
        match outcome {
            crate::vault_cache::CacheLoad::Hit(snapshot) => {
                let notes = crate::vault_cache::notes_from_snapshot(&snapshot);
                let count = notes.len();
                let dirs = snapshot.dirs.clone();
                let signature = snapshot.signature;
                self.startup_log(&format!("cache load {elapsed} ms ({count} notes)"));
                let install_at = std::time::Instant::now();
                self.install_scanned_vault(root.clone(), notes, dirs, elapsed, Some(signature));
                self.startup_log(&format!(
                    "install {} ms ({count} notes)",
                    install_at.elapsed().as_millis()
                ));
                let generation = self.vault_generation;
                self.vault_rescan = Some(crate::vault_cache::spawn_rescan(&root, generation));
                true
            }
            crate::vault_cache::CacheLoad::Miss => {
                self.startup_log(&format!("cache load {elapsed} ms (miss)"));
                if let Err(e) = self.start_vault_scan(&root) {
                    self.set_toast(format!("打开 vault 失败: {e}"));
                }
                true
            }
            crate::vault_cache::CacheLoad::Invalid(why) => {
                self.startup_log(&format!("cache load {elapsed} ms (invalid)"));
                crate::log::log_line(&self.app_dir, &format!("vault cache discarded: {why}"));
                if let Err(e) = self.start_vault_scan(&root) {
                    self.set_toast(format!("打开 vault 失败: {e}"));
                }
                true
            }
        }
    }

    /// Read the vault's per-note conversations on a worker (v0.6.1 startup-io). The
    /// epoch is bumped first so any older in-flight read is discarded on arrival.
    fn start_ai_chats_load(&mut self, root: &Path) {
        self.ai_chats_epoch = self.ai_chats_epoch.wrapping_add(1);
        let epoch = self.ai_chats_epoch;
        let root = root.to_path_buf();
        let app_dir = self.app_dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let read_root = root.clone();
        std::thread::spawn(move || {
            let chats = load_ai_chats_with_legacy_migration(&read_root, &app_dir);
            let _ = tx.send(chats);
        });
        self.ai_chats_load = Some(AiChatsLoadTask {
            root,
            epoch,
            started: std::time::Instant::now(),
            rx,
        });
    }

    /// Install a finished background chat read. Disk history is merged *under* what is
    /// already in memory, so a conversation the user started while the read was in
    /// flight is never overwritten (and is persisted instead).
    fn poll_ai_chats_load(&mut self) -> bool {
        let Some(task) = self.ai_chats_load.as_ref() else { return false };
        let Some(loaded) = task.rx.try_recv().ok() else { return false };
        let elapsed = task.started.elapsed().as_millis();
        let task = self.ai_chats_load.take().expect("checked above");
        if task.epoch != self.ai_chats_epoch
            || self.ai_chats_root.as_deref() != Some(task.root.as_path())
        {
            self.startup_log(&format!("ai chats load {elapsed} ms (discarded)"));
            return false;
        }
        let had_memory = !self.ai_chats.is_empty();
        let mut installed = 0usize;
        let mut merged = 0usize;
        for (key, mut disk) in loaded {
            match self.ai_chats.get_mut(&key) {
                None => {
                    self.ai_chats.insert(key, disk);
                    installed += 1;
                }
                Some(memory) => {
                    merged += 1;
                    if memory.is_empty() {
                        *memory = disk;
                    } else if !disk.is_empty() {
                        // Keep the restored history in front of the new messages.
                        disk.extend(memory.iter().cloned());
                        *memory = disk;
                    }
                }
            }
        }
        if self.ai.task.is_none() && !self.ai.streaming && self.ai.messages.is_empty() {
            let next =
                self.active_note_rel().unwrap_or_else(|| AI_CHAT_UNBOUND_KEY.to_string());
            self.bind_ai_chat(next);
        } else if merged > 0 {
            // The bound conversation gained history: keep the UI and the map in step.
            if let Some(key) = self.ai_chat_key.clone() {
                if let Some(messages) = self.ai_chats.get(&key) {
                    self.ai.messages = messages.clone();
                }
            }
        }
        if had_memory {
            // Changes made during the read were held back from disk; write the merged map.
            let root = self.ai_chats_io_root();
            if let Err(e) = save_ai_chats(&root, &self.ai_chats) {
                crate::log::log_line(&self.app_dir, &format!("ai chats merge save failed: {e}"));
            }
        }
        self.startup_log(&format!(
            "ai chats load {elapsed} ms ({installed} installed, {merged} merged)"
        ));
        true
    }

    /// Read `views.json` on a worker after a vault install (v0.6.1 startup-io).
    fn start_views_load(&mut self, root: &Path) {
        let generation = self.vault_generation;
        let root = root.to_path_buf();
        let (tx, rx) = std::sync::mpsc::channel();
        let read_root = root.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::views::ViewsStore::load(&read_root));
        });
        self.views_load = Some(ViewsLoadTask {
            root,
            generation,
            started: std::time::Instant::now(),
            rx,
        });
    }

    /// Install a finished background views read; a switched vault or a newer install
    /// discards it (the empty store then comes from the new vault's own read).
    fn poll_views_load(&mut self) -> bool {
        let Some(task) = self.views_load.as_ref() else { return false };
        let Some(outcome) = task.rx.try_recv().ok() else { return false };
        let elapsed = task.started.elapsed().as_millis();
        let task = self.views_load.take().expect("checked above");
        if task.generation != self.vault_generation
            || self.vault.as_ref().is_none_or(|v| v.root != task.root)
        {
            self.startup_log(&format!("views load {elapsed} ms (discarded)"));
            return false;
        }
        let store = match outcome {
            Ok(store) => store,
            Err(e) => {
                crate::log::log_line(&self.app_dir, &format!("views load failed: {e}"));
                crate::views::ViewsStore::new(&task.root)
            }
        };
        let count = store.views().len();
        self.views_store = Some(store);
        self.startup_log(&format!("views load {elapsed} ms ({count} views)"));
        true
    }

    /// Warm the link graph on a worker after install instead of blocking the first
    /// frame: it reads every cached entry and assembles the graph.
    fn start_link_preload(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let raw = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
        let sig = self.vault_sig.unwrap_or_else(|| scan_signature(&root));
        let dir = link_cache_dir(&self.app_dir, &root);
        let generation = self.vault_generation;
        let (tx, rx) = std::sync::mpsc::channel();
        let walk_root = root.clone();
        std::thread::spawn(move || {
            let notes = links_notes_with_fresh_mtimes(&walk_root, &raw);
            let out = crate::links::links_cache::preload_cached_graph(&notes, &dir, Some(sig));
            let _ = tx.send(out);
        });
        self.link_preload = Some(LinkPreloadTask {
            root,
            generation,
            sig,
            started: std::time::Instant::now(),
            rx,
        });
    }

    /// Apply a finished background link preload. A switched vault, a newer scan or
    /// a changed signature discards the result instead of installing it.
    fn poll_link_preload(&mut self) -> bool {
        let Some(task) = self.link_preload.as_ref() else { return false };
        let Some(outcome) = task.rx.try_recv().ok() else { return false };
        let elapsed = task.started.elapsed().as_millis();
        let task = self.link_preload.take().expect("checked above");
        if task.generation != self.vault_generation
            || self.vault.as_ref().is_none_or(|v| v.root != task.root)
            || self.vault_sig != Some(task.sig)
        {
            self.startup_log(&format!("link preload {elapsed} ms (discarded)"));
            return false;
        }
        match outcome {
            Some((graph, report)) => {
                // A background build may have installed a fresher graph meanwhile.
                if self.link_graph_sig != Some(task.sig) {
                    self.link_graph = Some(graph);
                    self.link_graph_sig = Some(task.sig);
                    self.link_graph_ms = report.load_ms;
                    self.ui_log(&format!("链接图缓存预载（后台）: ms={}", report.load_ms));
                }
                self.startup_log(&format!("link preload {elapsed} ms (warm)"));
            }
            None => self.startup_log(&format!("link preload {elapsed} ms (miss)")),
        }
        true
    }

    /// Probe the git state on a worker after install (it shells out to `git`).
    fn start_git_refresh(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let generation = self.vault_generation;
        let (tx, rx) = std::sync::mpsc::channel();
        let probe_root = root.clone();
        std::thread::spawn(move || {
            let is_repo = crate::git::is_git_repo(&probe_root);
            let last_commit = if is_repo { crate::git::last_commit_short(&probe_root) } else { None };
            let missing_identity = is_repo && crate::git::missing_git_identity(&probe_root);
            let _ = tx.send(GitRefreshOutcome { is_repo, last_commit, missing_identity });
        });
        self.git_refresh = Some(GitRefreshTask {
            root,
            generation,
            started: std::time::Instant::now(),
            rx,
        });
    }

    fn poll_git_refresh(&mut self) -> bool {
        let Some(task) = self.git_refresh.as_ref() else { return false };
        let Some(outcome) = task.rx.try_recv().ok() else { return false };
        let elapsed = task.started.elapsed().as_millis();
        let task = self.git_refresh.take().expect("checked above");
        if task.generation != self.vault_generation
            || self.vault.as_ref().is_none_or(|v| v.root != task.root)
        {
            return false;
        }
        self.git.is_repo = outcome.is_repo;
        self.git.last_commit = outcome.last_commit;
        self.git.auto_commit = self.config.git.auto_commit && outcome.is_repo;
        self.git.missing_identity = outcome.missing_identity;
        self.startup_log(&format!("git state {elapsed} ms (repo={})", outcome.is_repo));
        true
    }

    /// v0.6.1 startup-smooth: write `config.json` from `poll` instead of inside the
    /// vault install. Close hooks still persist synchronously.
    fn schedule_config_save(&mut self) {
        if self.defer_config_saves {
            self.config_save_at = Some(f64::NEG_INFINITY);
        } else {
            self.persist_config();
        }
    }

    fn poll_config_save(&mut self, t: f64) -> bool {
        let Some(since) = self.config_save_at else { return false };
        if since == f64::NEG_INFINITY {
            self.config_save_at = Some(t);
            return false;
        }
        if t - since < CONFIG_SAVE_DELAY_SECS {
            return false;
        }
        self.config_save_at = None;
        let at = std::time::Instant::now();
        self.persist_config();
        self.startup_log(&format!("config write {} ms", at.elapsed().as_millis()));
        true
    }

    /// Persist a scan snapshot: on the shell path the JSON serialize + atomic
    /// write runs on a worker, so the UI thread never touches the 8k-note list.
    fn queue_vault_cache_save(&mut self, snapshot: crate::vault_cache::VaultSnapshot) {
        if crate::app::headless_scene_run() {
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        if self.defer_config_saves {
            if self.vault_cache_save.is_some() {
                // One writer at a time: the next snapshot starts when this one lands.
                self.vault_cache_save_next = Some((root, snapshot));
            } else {
                self.vault_cache_save =
                    Some(crate::vault_cache::spawn_save(self.app_dir.clone(), root, snapshot));
            }
        } else {
            self.store_vault_cache(snapshot);
        }
    }

    fn poll_vault_cache_save(&mut self) -> bool {
        let Some(task) = self.vault_cache_save.as_ref() else { return false };
        let Some(outcome) = task.try_recv() else { return false };
        let elapsed = task.elapsed().as_millis();
        let notes = task.notes;
        self.vault_cache_save = None;
        match outcome {
            Ok(_) => {
                self.startup_log(&format!("snapshot store {elapsed} ms ({notes} notes, background)"))
            }
            Err(e) => {
                crate::log::log_line(&self.app_dir, &format!("vault cache write failed: {e}"))
            }
        }
        if let Some((root, snapshot)) = self.vault_cache_save_next.take() {
            self.vault_cache_save =
                Some(crate::vault_cache::spawn_save(self.app_dir.clone(), root, snapshot));
        }
        true
    }

    /// v0.3.8: 记一笔最近使用的 Vault（规范化绝对路径、去重、最新在前、上限
    /// [`RECENT_VAULTS_LEN`]）并写 config.json（有变化才写）。扫描安装 vault 与 `setup`
    /// 加载当前 vault 时调用；切换失败时也会保留旧 vault 在列表里。
    pub fn remember_vault(&mut self, path: &Path) {
        if self.push_recent_vault(path) {
            self.persist_config();
        }
    }

    /// 只更新内存里的 `recent_vaults`（去重、最新在前、截断）；有变化返回 true。
    fn push_recent_vault(&mut self, path: &Path) -> bool {
        // Headless scene renders (`--scene` / `--snap`) record nothing: the machine-specific
        // absolute path must not leak into the checked-in fixture config (same rule as the
        // skipped scan log in `record_scan`).
        if crate::app::headless_scene_run() {
            return false;
        }
        let key = vault_path_key(path);
        if key.is_empty() {
            return false;
        }
        let list = &mut self.config.recent_vaults;
        if list.first() == Some(&key) {
            return false;
        }
        list.retain(|v| vault_path_key(Path::new(v)) != key);
        list.insert(0, key);
        list.truncate(RECENT_VAULTS_LEN);
        true
    }

    /// 打开 Vault 切换弹窗：先把当前 vault 记进最近列表（列表可能在还没扫完时为空）。
    pub fn open_vault_switcher(&mut self) {
        if let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) {
            self.remember_vault(&root);
        }
        self.vault_switcher_open = true;
    }

    pub fn close_vault_switcher(&mut self) {
        self.vault_switcher_open = false;
    }

    /// 弹窗的「打开其他 Vault…」：先关弹窗，由 `app::poll` 调 `tx.open_folder` 弹系统
    /// 文件夹选择器，选中的目录在下一帧的回调里交给 [`Self::switch_vault`]。
    pub fn start_vault_picker(&mut self) {
        self.close_vault_switcher();
        self.vault_picker_pending = true;
    }

    /// v0.3.8: 切换到 `path` 指向的 Vault（Obsidian 式多仓库切换）。
    ///
    /// 先校验路径：不存在且不是默认 vault（默认 vault 允许 `open_vault` 新建）时直接返回
    /// Err，**不碰**旧 vault、tabs 与配置。校验通过后才保存 dirty tabs、清掉与旧 vault 绑定
    /// 的界面/缓存/搜索/AI 会话状态，再扫描安装新 vault（tabs 为空时
    /// [`Self::step_vault_scan`] 打开欢迎/首篇笔记），最后记录 recent_vaults、写
    /// `config.vault_path` 并关闭弹窗。刷新/清除失败不发生在校验之后，所以 Err 路径总是
    /// 保留旧状态。
    pub fn switch_vault(&mut self, path: &Path) -> Result<(), String> {
        if !crate::app::headless_scene_run() {
            crate::log::log_line(&self.app_dir, &format!("切换 Vault -> {}", path.display()));
        }
        if !path.exists() && !is_default_vault_path(path) {
            return Err(format!("vault 不存在: {}", path.display()));
        }
        // 先把编辑器内容与 dirty tabs 落盘：切换之后即便失败，用户已写的内容也不丢。
        self.save_all_tabs();
        // 默认 vault 建不出来时在这里失败：旧 vault/tabs/配置原样保留。
        self.start_vault_scan(path)?;
        self.reset_for_vault_switch();
        // 旧 vault 的对话已在上一步写回；换成新 vault 的对话再扫描，扫描过程中
        // 打开笔记时 `sync_ai_chat_to_active` 只会看到新 vault 的数据。
        self.adopt_ai_chats_for_vault(path);
        while !self.step_vault_scan(usize::MAX) {}
        // step_vault_scan 已更新 config.vault_path / recent_vaults 并落盘；这里补上传入的
        //（可能是相对的）路径，并关闭弹窗。
        self.remember_vault(path);
        self.close_vault_switcher();
        Ok(())
    }

    /// 切换 Vault 前清掉与旧 vault 绑定的界面/缓存/搜索/AI 会话状态（磁盘上的笔记不动）。
    fn reset_for_vault_switch(&mut self) {
        // AI 会话绑定在旧 vault 的笔记上：先停流式回复并把已到达的内容写回旧 vault，
        // 此时旧 vault 根还在，`ai_chats_root` 也仍指向它。新 vault 的对话由
        // `adopt_ai_chats_for_vault` 在清空后加载。
        if self.ai.streaming {
            self.stop_ai();
            self.ai.streaming = false;
            self.ai.task = None;
        }
        self.flush_ai_chat();
        self.vault = None;
        self.vault_generation = self.vault_generation.wrapping_add(1);
        self.vault_pending = None;
        // Any warm-start rescan belongs to the old vault: its generation check would
        // discard it anyway, but drop it now so it cannot even be polled.
        self.vault_rescan = None;
        // v0.6.1 startup-smooth: same for the cache read, link preload and git probe.
        // The snapshot write is left running: it is keyed by the old vault's root and
        // can only ever write that vault's own derived cache.
        self.vault_cache_load = None;
        self.vault_cache_save_next = None;
        self.ai_chats_load = None;
        self.views_load = None;
        self.link_preload = None;
        self.git_refresh = None;
        self.config_save_at = None;
        self.tabs.clear();
        self.active_tab = None;
        self.editor_tab = None;
        self.editor_chunk = None;
        self.editor_chunk_anchors.clear();
        self.editor_chunk_jump = TextEdit::new("");
        self.editor_chunk_jump_open = false;
        self.editor = TextEdit::new("");
        self.last_edit_time = None;
        self.recent_notes.clear();
        self.body_cache.clear();
        self.preview_cache.borrow_mut().clear();
        self.backlinks.clear();
        self.backlinks_stale = true;
        // v0.4.0: nothing from the old vault may survive the switch.
        self.clear_links();
        self.load_views_for_vault();
        self.reset_embed_index_for_vault();
        self.ai_pending = None;
        self.apply_preview = None;
        // 搜索词/模式命中旧 vault 的笔记：保留会话内的最近搜索词，其余回到默认（无命中）。
        let recent_searches = std::mem::take(&mut self.search.recent_searches);
        self.search = SearchState::default();
        self.search.recent_searches = recent_searches;
        self.find.reset();
        self.preview_full = false;
        self.last_image_paste = None;
        // 已打开的菜单/选择器都属于旧 vault 的笔记。
        self.close_note_menu();
        self.close_move_note();
        self.close_tab_menu();
        self.rename_open = false;
        self.rename_target = None;
        self.delete_confirm = false;
        self.delete_target = None;
        self.quick_open = false;
        self.quick_query = TextEdit::new("");
        self.quick_index = 0;
        self.git.history_open = false;
        self.git.history.clear();
        // 旧 vault 的延迟自动提交不能落到新 vault 上。
        self.git.pending = None;
        self.config.last_note = None;
        // v0.5: 新 vault 的扫描会立即 persist_config，旧的 last_note 防抖没有意义。
        self.last_note_save_at = None;
    }

    /// Remember the last scan for the UI and append the `scan N notes in M ms` log line (#61).
    /// Headless scene renders skip the log so they leave no file behind in the app dir.
    fn record_scan(&mut self, summary: ScanSummary) {
        self.last_scan = Some(summary);
        if !crate::app::headless_scene_run() {
            crate::log::log_line(&self.app_dir, &summary.log_line());
        }
    }

    pub fn refresh_vault(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let started = std::time::Instant::now();
        let (notes, dirs, sizes) = vault::scan_with_sizes(&root);
        let summary = ScanSummary { notes: notes.len(), ms: started.elapsed().as_millis() };
        // One walk gives both the fingerprint and the snapshot: no second pass over SMB.
        let snapshot = crate::vault_cache::snapshot(&root, &notes, &dirs, &sizes);
        vault::cleanup_stale_tmp_files(&root, std::time::SystemTime::now(), vault::TMP_FILE_MAX_AGE);
        // #70: keep valid cached bodies, drop entries for notes that disappeared.
        retain_existing_bodies(&mut self.body_cache, &notes);
        // #63: an external refresh can change any note's mtime/content; drop rendered previews.
        self.preview_cache.borrow_mut().clear();
        if let Some(v) = &mut self.vault {
            // v0.5.1: also drops the cached sidebar tree index, which holds positions
            // into the old `notes` list.
            v.set_contents(notes, dirs);
        }
        self.vault_generation = self.vault_generation.wrapping_add(1);
        self.refresh_search();
        self.schedule_search_warm();
        if self.git.is_repo {
            self.git.last_commit = crate::git::last_commit_short(&root);
        }
        self.vault_sig = Some(snapshot.signature);
        // v0.4.0: any rescan can change a note body, so the cached link graph is dropped
        // and rebuilt lazily the next time the links panel asks for it.
        self.invalidate_links();
        self.refresh_backlinks();
        self.record_scan(summary);
        self.queue_vault_cache_save(snapshot);
    }

    /// Synchronous body-search refresh: Enter / mode switch / tests / AI and every
    /// vault refresh. Answers through the search worker (same index and semantics as
    /// before) and falls back to the linear scan only when the index is unavailable.
    pub fn refresh_search(&mut self) {
        self.search.pending_at = None;
        self.search.pending_id = None;
        self.search.searching = false;
        let q = self.search.query.text.trim().to_string();
        if q.is_empty() || self.search.mode != SearchMode::Body {
            self.search.body_hits.clear();
            return;
        }
        if self.vault.is_none() {
            self.search.body_hits.clear();
            return;
        }
        let max_hits = self.config.search.effective_max_hits();
        let started = std::time::Instant::now();
        if let Some(hits) = self.blocking_body_search(&q, max_hits) {
            let ms = started.elapsed().as_millis();
            self.log_search(&format!(
                "refresh q={:?} hits={} ms={ms}",
                crate::search_worker::log_query(&q),
                hits.len()
            ));
            self.search.body_hits = hits;
            self.search.visible_limit = SEARCH_PAGE;
            return;
        }
        let unreadable = self.ensure_body_cache();
        self.search.body_hits = self.search_bodies(&q, max_hits, &unreadable, None, None);
        self.search.visible_limit = SEARCH_PAGE;
    }

    /// Start the background search worker once. The worker owns the SQLite index, so
    /// the UI thread never opens, syncs or queries it directly.
    fn ensure_search_worker(&mut self) -> bool {
        if self.search_worker.is_none() {
            self.search_worker =
                crate::search_worker::SearchWorker::spawn(self.app_dir.clone());
        }
        self.search_worker.is_some()
    }

    /// Synchronous query through the worker (used by [`Self::refresh_search`] and the
    /// saved-view candidate narrowing). `None` = no worker / index, caller falls back.
    fn blocking_body_search(&mut self, q: &str, max_hits: usize) -> Option<Vec<SearchHit>> {
        let root = self.vault.as_ref()?.root.clone();
        let generation = self.vault_generation;
        if !self.ensure_search_worker() {
            return None;
        }
        let notes = self.vault.as_ref()?.notes.as_slice();
        self.search_worker.as_mut()?.search_blocking(&root, generation, notes, q, max_hits)
    }

    /// Async request for the typing path: the sidebar keeps the last hits and the UI
    /// only polls for the answer. Coalesced by the worker, answered from the LRU cache
    /// when the query repeats.
    pub fn submit_search_query(&mut self) {
        self.search.pending_at = None;
        let q = self.search.query.text.trim().to_string();
        if q.is_empty() || self.search.mode != SearchMode::Body {
            self.search.body_hits.clear();
            self.search.pending_id = None;
            self.search.searching = false;
            return;
        }
        let max_hits = self.config.search.effective_max_hits();
        // A rescan/switch moved the vault: cached answers belong to the old contents.
        if self.search.cache_generation != self.vault_generation {
            self.search.cache_clear();
            self.search.cache_generation = self.vault_generation;
        }
        if let Some(hits) = self.search.cache_get(&q, max_hits) {
            self.search.body_hits = hits;
            self.search.pending_id = None;
            self.search.searching = false;
            self.search.visible_limit = SEARCH_PAGE;
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let generation = self.vault_generation;
        if !self.ensure_search_worker() {
            self.refresh_search();
            return;
        }
        let notes = self.vault.as_ref().map(|v| v.notes.as_slice()).unwrap_or(&[]);
        let worker = self.search_worker.as_mut().unwrap();
        let id = worker.submit(&root, generation, notes, q, max_hits);
        self.search.pending_id = Some(id);
        self.search.searching = true;
    }

    /// Collect finished background queries. Only the answer to the newest request is
    /// applied; older ones are logged and dropped. Returns whether anything changed.
    pub fn poll_search_results(&mut self) -> bool {
        let mut outcomes = Vec::new();
        if let Some(worker) = self.search_worker.as_ref() {
            while let Some(outcome) = worker.try_recv() {
                outcomes.push(outcome);
            }
        }
        let mut changed = false;
        for outcome in outcomes {
            if outcome.generation != self.vault_generation {
                self.log_search(&format!(
                    "drop stale id={} gen={} q={:?} (vault moved to gen {})",
                    outcome.id,
                    outcome.generation,
                    crate::search_worker::log_query(&outcome.query),
                    self.vault_generation
                ));
                if self.search.pending_id == Some(outcome.id) {
                    self.search.pending_id = None;
                    self.search.searching = false;
                    if !self.search.query.text.trim().is_empty() {
                        self.schedule_refresh_search();
                    }
                }
                continue;
            }
            if self.search.pending_id != Some(outcome.id) {
                self.log_search(&format!(
                    "drop stale id={} q={:?} latest={:?}",
                    outcome.id,
                    crate::search_worker::log_query(&outcome.query),
                    self.search.pending_id
                ));
                continue;
            }
            let started = std::time::Instant::now();
            let hits = outcome.hits;
            if !self.search.accept_outcome(outcome.id, hits.clone()) {
                continue;
            }
            if let Some(hits) = hits {
                let max_hits = self.config.search.effective_max_hits();
                self.search.cache_put(&outcome.query, max_hits, hits);
            } else {
                // The worker could not open/answer the index: fall back to the linear
                // scan once (rare, and the old synchronous behaviour anyway).
                self.refresh_search();
                changed = true;
                continue;
            }
            let ms = started.elapsed().as_millis();
            self.log_search(&format!(
                "render q={:?} hits={} shown={} ms={ms} query_ms={} sync_ms={}",
                crate::search_worker::log_query(&outcome.query),
                self.search.body_hits.len(),
                self.search.visible_hits().len(),
                outcome.query_ms,
                outcome.sync_ms
            ));
            changed = true;
        }
        changed
    }

    /// 「显示更多」 in the sidebar.
    pub fn show_more_search_hits(&mut self) {
        self.search.show_more();
    }

    /// The vault content changed without a new generation (a save/rename/AI edit):
    /// cached answers are stale and the worker must resync on its next query.
    pub fn invalidate_search_sync(&mut self) {
        self.search.cache_clear();
        // An answer computed before the change must not land on screen.
        self.search.pending_id = None;
        self.search.searching = false;
        if let Some(worker) = self.search_worker.as_mut() {
            worker.invalidate();
        }
        // Keep the index hot after the change: debounced background re-sync instead of
        // paying for it on the next keystroke.
        self.schedule_search_warm();
        if self.search.mode == SearchMode::Body && !self.search.query.text.trim().is_empty() {
            self.schedule_refresh_search();
        }
    }

    fn log_search(&self, msg: &str) {
        if !crate::app::headless_scene_run() {
            crate::log::log_line(&self.app_dir, &format!("search: {msg}"));
        }
    }

    /// Body-search the cached vault bodies, borrowing them straight out of [`Self::body_cache`]
    /// instead of cloning the whole vault into a temporary map (v0.3.5: that copy doubled the
    /// peak RSS of an 8k-note search). `unreadable` rels are skipped and `exclude` drops one
    /// note from the results. Read-only: nothing is read from or written to disk here beyond
    /// [`Self::ensure_body_cache`]'s mtime/size-validated refresh.
    fn search_bodies(
        &self,
        query: &str,
        max_hits: usize,
        unreadable: &std::collections::HashSet<String>,
        exclude: Option<&str>,
        folder: Option<&str>,
    ) -> Vec<SearchHit> {
        let Some(v) = &self.vault else { return Vec::new() };
        // Only build a filtered copy when a scope is set: the common whole-vault path
        // borrows the scanned list as-is.
        let scoped: Option<Vec<crate::vault::NoteMeta>> = folder.map(|prefix| {
            v.notes.iter().filter(|n| n.rel.starts_with(prefix)).cloned().collect()
        });
        let notes: &[crate::vault::NoteMeta] = scoped.as_deref().unwrap_or(&v.notes);
        let bodies: Vec<(&str, &str)> = notes
            .iter()
            .filter(|n| !unreadable.contains(&n.rel))
            .filter(|n| Some(n.rel.as_str()) != exclude)
            .filter_map(|n| self.body_cache.get(n.rel.as_str()).map(|e| (n.rel.as_str(), e.body.as_str())))
            .collect();
        search::search_body(&notes, &bodies, query, max_hits)
    }

    /// Local retrieval behind 「查笔记」 and P1 auto attach: the top `top_k` notes matching
    /// `query`, one `snippet_chars` snippet each, deduped by rel, restricted to the
    /// configured scope, the active note excluded unless [`AiState::search_include_current`]
    /// is on, and cut to `total_chars` (all three budgets live in [`AiSearchConfig`]).
    /// Returns the bundle plus the raw hit count (for the log line). Never writes anything.
    fn related_notes_for(&mut self, query: &str) -> (crate::ai::RelatedNotes, usize) {
        let query = query.trim().to_string();
        let mut bundle = crate::ai::RelatedNotes { query: query.clone(), ..Default::default() };
        if query.is_empty() || self.vault.is_none() {
            return (bundle, 0);
        }
        // P1 budgets come from config, clamped so a bad config can never retrieve absurdly.
        let top_k = self.config.ai_search.effective_top_k();
        let snippet_chars = self.config.ai_search.effective_snippet_chars();
        let total_chars = self.config.ai_search.effective_total_chars();
        let folder = self.related_scope_folder();
        let unreadable = self.ensure_body_cache();
        let exclude = if self.ai.search_include_current { None } else { self.active_note_rel() };
        let max_hits = self.config.search.effective_max_hits();
        let mut hits =
            self.search_bodies(&query, max_hits, &unreadable, exclude.as_deref(), folder.as_deref());
        // One very repetitive note can swallow the whole hit cap: widen the scan once when
        // the first pass could not fill top-k with distinct notes.
        let distinct = hits.iter().map(|h| h.rel.as_str()).collect::<std::collections::HashSet<_>>().len();
        if hits.len() >= max_hits && distinct < top_k {
            hits = self.search_bodies(
                &query,
                search::MAX_HITS_LIMIT,
                &unreadable,
                exclude.as_deref(),
                folder.as_deref(),
            );
        }
        let hit_count = hits.len();
        let mut picked: Vec<crate::ai::RelatedNote> = Vec::new();
        let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
        for hit in &hits {
            if picked.len() >= top_k {
                break;
            }
            // Same rel only once: the first (earliest) matching line wins.
            if !seen.insert(hit.rel.as_str()) {
                continue;
            }
            let snippet = match self.body_cache.get(hit.rel.as_str()) {
                Some(entry) => crate::ai::related_snippet(&entry.body, hit.line, snippet_chars),
                // Body over the search limit or unreadable: keep the short search snippet.
                None => hit.snippet.clone(),
            };
            picked.push(crate::ai::RelatedNote {
                rel: hit.rel.clone(),
                title: hit.title.clone(),
                line: hit.line,
                snippet,
            });
        }
        let (kept, truncated) = crate::ai::fit_related_budget(&picked, total_chars);
        bundle.notes = kept;
        bundle.truncated = truncated;
        (bundle, hit_count)
    }

    /// Folder prefix for [`AiSearchScope::CurrentFolder`]: the active note's directory with
    /// a trailing `/` (empty = vault root, which keeps every note). `None` for the whole-vault
    /// scope, or when no note is open (the caller's log explains the fallback).
    fn related_scope_folder(&self) -> Option<String> {
        if self.config.ai_search.scope != AiSearchScope::CurrentFolder {
            return None;
        }
        match self.active_note_rel() {
            Some(rel) => Some(match rel.rsplit_once('/') {
                Some((dir, _)) => format!("{dir}/"),
                None => String::new(),
            }),
            None => {
                self.ui_log("AI 检索范围=当前文件夹，但没有打开的笔记：已回退全库");
                None
            }
        }
    }

    /// Schedule a body search refresh after a 150ms typing debounce (poll handles the timer).
    pub fn schedule_refresh_search(&mut self) {
        if self.search.pending_at.is_none() {
            self.search.pending_at = Some(f64::NEG_INFINITY);
        }
    }

    /// Ask for a background search-index warm-up after an install, rescan or save.
    /// Restarts the debounce, so a burst of saves warms the index once at the end.
    /// Queued only: nothing is read or written on the caller's thread.
    pub fn schedule_search_warm(&mut self) {
        if crate::app::headless_scene_run() {
            return;
        }
        self.search.warm_at = Some(f64::NEG_INFINITY);
    }

    /// One poll of the warm-up debounce: once the deferred startup work has settled and
    /// the debounce elapsed, queue a warm request for the current generation. Returns
    /// whether anything changed. Never blocks on the index.
    pub fn poll_search_warm(&mut self, t: f64) -> bool {
        let Some(since) = self.search.warm_at else { return false };
        if since == f64::NEG_INFINITY {
            self.search.warm_at = Some(t);
            return true;
        }
        // Let the startup scan/rescan/cache work land first: the warm is extra I/O and
        // must not compete with the install the user is already waiting on.
        if self.startup_work_pending() {
            return false;
        }
        if t - since < SEARCH_WARM_DEBOUNCE_SECS {
            return false;
        }
        self.search.warm_at = None;
        self.submit_search_warm();
        true
    }

    /// Queue the worker to pre-sync the index for the current vault generation. Cheap
    /// (a channel push); the worker merges it with queries and discards it on a switch.
    pub fn submit_search_warm(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let generation = self.vault_generation;
        if !self.ensure_search_worker() {
            return;
        }
        let notes = self.vault.as_ref().map(|v| v.notes.as_slice()).unwrap_or(&[]);
        if let Some(worker) = self.search_worker.as_mut() {
            worker.warm(&root, generation, notes);
        }
    }

    /// Notes whose last recorded mtime is this recent are re-validated with `stat` on
    /// every [`Self::ensure_body_cache`] even when the scan snapshot matches the cache:
    /// a file written seconds ago (sync client, external editor, tests) may change again
    /// before the next scan. Older notes are trusted until an explicit event (save /
    /// refresh / vault switch / focus refresh) re-scans or drops them.
    const BODY_CACHE_RECENT_NS: u128 = 30 * 1_000_000_000;

    /// Refresh [`Self::body_cache`] in place for the current vault: re-read notes whose
    /// (mtime, size) changed or that are new, and drop entries for notes that no longer
    /// exist (#70). Returns the rels whose stale body could not be re-read this round;
    /// their old cache entry is kept (existing clean-up rules) but must not be served.
    ///
    /// Validation is driven by the mtime the last vault scan already recorded
    /// ([`vault::NoteMeta::mtime`]) instead of `stat`-ing every note on each search: a
    /// matching mtime means the file did not change since the scan, and every explicit
    /// mutation (save, rename, delete, refresh, vault switch) either drops the cache
    /// entry or re-scans. Notes whose recorded mtime is very recent are still `stat`ed
    /// (see [`BODY_CACHE_RECENT_NS`]), because a file written seconds ago can change
    /// again before the next scan.
    fn ensure_body_cache(&mut self) -> std::collections::HashSet<String> {
        self.drain_body_prefetch();
        let mut unreadable = std::collections::HashSet::new();
        let Some(v) = self.vault.as_mut() else { return unreadable };
        let root = v.root.clone();
        let now_ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let cache = &mut self.body_cache;
        for note in v.notes.iter_mut() {
            let rel = note.rel.as_str();
            let cached = cache.get(rel);
            let scan_matches = cached.is_some_and(|e| e.mtime_ns == note.mtime);
            let recent = note.mtime > 0 && now_ns.saturating_sub(note.mtime) <= Self::BODY_CACHE_RECENT_NS;
            if scan_matches && !recent {
                continue;
            }
            #[cfg(test)]
            count_body_cache_stat();
            let meta = std::fs::metadata(root.join(rel)).ok();
            let mtime_ns = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            if cached.is_some_and(|e| e.mtime_ns == mtime_ns && e.len == len) {
                // The cached copy is newer than the scan snapshot: adopt the file mtime
                // so the next call can trust it again.
                note.mtime = mtime_ns;
                continue;
            }
            match vault::read_note(&root, rel) {
                Ok(c) => {
                    // `split_frontmatter` already returns owned parts; taking them avoids
                    // the second full copy the old `.1.to_string()` made.
                    let (frontmatter, body) = vault::split_frontmatter(&c);
                    cache.insert(rel.to_string(), BodyCacheEntry { mtime_ns, len, frontmatter, body });
                    note.mtime = mtime_ns;
                }
                Err(_) => {
                    unreadable.insert(rel.to_string());
                }
            }
        }
        let seen: std::collections::HashSet<&str> = v.notes.iter().map(|n| n.rel.as_str()).collect();
        cache.retain(|rel, _| seen.contains(rel.as_str()));
        unreadable
    }

    /// Read (or reuse cached) parsed note bodies as owned pairs. Cache entries are keyed
    /// by rel path and validated against file mtime + size, so only changed notes hit disk.
    /// Search borrows the cache directly via [`Self::ensure_body_cache`]; this owned form
    /// is kept for the legacy backlink helper (tests only now that the link graph
    /// is fed by the persistent cache).
    #[cfg(test)]
    fn cached_bodies(&mut self) -> Vec<(String, String)> {
        let unreadable = self.ensure_body_cache();
        let Some(v) = &self.vault else { return Vec::new() };
        let cache = &self.body_cache;
        v.notes
            .iter()
            .filter(|n| !unreadable.contains(&n.rel))
            .filter_map(|n| cache.get(n.rel.as_str()).map(|e| (n.rel.clone(), e.body.clone())))
            .collect()
    }

    /// Body-cache hit for opening `rel`: one `stat` (cheap even on SMB) validates the
    /// entry against mtime + size, so the whole note never has to be read again.
    fn cached_body_for_open(&self, root: &Path, rel: &str) -> Option<(String, String)> {
        let entry = self.body_cache.get(rel)?;
        let meta = fs::metadata(root.join(rel)).ok()?;
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        if meta.len() != entry.len || mtime_ns != entry.mtime_ns {
            return None;
        }
        Some((entry.frontmatter.clone(), entry.body.clone()))
    }

    /// Queue background reads for the recently opened notes and the notes around the
    /// active one so the next open is a cache hit. Limit: [`PREFETCH_MAX_THREADS`]
    /// concurrent reads, [`PREFETCH_BATCH`] tasks per round. Never blocks the caller.
    fn prefetch_recent_bodies(&mut self) {
        if !self.prefetch_enabled {
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let mut candidates: Vec<String> =
            self.recent_notes.iter().take(PREFETCH_RECENT_NOTES).cloned().collect();
        if let Some(tab) = self.active_tab() {
            let rel = tab.note_path.clone();
            if let Some(v) = &self.vault {
                if let Ok(i) = v.notes.binary_search_by(|n| n.rel.as_str().cmp(rel.as_str())) {
                    let lo = i.saturating_sub(PREFETCH_VISIBLE_RADIUS);
                    let hi = (i + PREFETCH_VISIBLE_RADIUS + 1).min(v.notes.len());
                    candidates.extend(v.notes[lo..hi].iter().map(|n| n.rel.clone()));
                }
            }
        }
        let cached: HashSet<&str> = self.body_cache.keys().map(String::as_str).collect();
        let mut added = 0;
        {
            let mut queued = self.body_prefetch.queued.lock().unwrap();
            let mut queue = self.body_prefetch.queue.lock().unwrap();
            for rel in candidates {
                if added >= PREFETCH_BATCH {
                    break;
                }
                if cached.contains(rel.as_str()) || queued.contains(&rel) {
                    continue;
                }
                queued.insert(rel.clone());
                queue.push_back(PrefetchTask { root: root.clone(), rel });
                added += 1;
            }
        }
        if added == 0 {
            return;
        }
        for _ in 0..PREFETCH_MAX_THREADS {
            let queue = Arc::clone(&self.body_prefetch.queue);
            let queued = Arc::clone(&self.body_prefetch.queued);
            let results = Arc::clone(&self.body_prefetch.results);
            let active = Arc::clone(&self.body_prefetch.active);
            let peak = Arc::clone(&self.body_prefetch.peak);
            let waker = self.repaint_waker.clone();
            std::thread::spawn(move || loop {
                // Reserve a slot *before* taking work: the cap stays strict even when a
                // previous round's worker has not exited yet.
                let mut cur = active.load(Ordering::SeqCst);
                loop {
                    if cur >= PREFETCH_MAX_THREADS {
                        return;
                    }
                    match active.compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst) {
                        Ok(_) => break,
                        Err(v) => cur = v,
                    }
                }
                let task = queue.lock().unwrap().pop_front();
                let Some(task) = task else {
                    active.fetch_sub(1, Ordering::SeqCst);
                    return;
                };
                peak.fetch_max(cur + 1, Ordering::SeqCst);
                if let Ok(content) = vault::read_note(&task.root, &task.rel) {
                    let meta = fs::metadata(task.root.join(&task.rel)).ok();
                    let mtime_ns = meta
                        .as_ref()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                    let (frontmatter, body) = vault::split_frontmatter(&content);
                    results.lock().unwrap().push(PrefetchResult {
                        rel: task.rel.clone(),
                        mtime_ns,
                        len,
                        frontmatter,
                        body,
                    });
                }
                queued.lock().unwrap().remove(&task.rel);
                active.fetch_sub(1, Ordering::SeqCst);
                if let Some(w) = &waker {
                    w();
                }
            });
        }
    }

    /// Merge finished prefetch reads into [`Self::body_cache`]; returns how many landed.
    fn drain_body_prefetch(&mut self) -> usize {
        let results: Vec<PrefetchResult> = {
            let mut r = self.body_prefetch.results.lock().unwrap();
            std::mem::take(&mut *r)
        };
        let mut landed = 0;
        for res in results {
            match self.body_cache.get(&res.rel) {
                Some(e) if e.mtime_ns >= res.mtime_ns => {}
                _ => {
                    self.body_cache.insert(
                        res.rel,
                        BodyCacheEntry {
                            mtime_ns: res.mtime_ns,
                            len: res.len,
                            frontmatter: res.frontmatter,
                            body: res.body,
                        },
                    );
                    landed += 1;
                }
            }
        }
        landed
    }

    pub fn flush_editor_to_tab(&mut self) {
        let Some(editor_tab) = self.editor_tab else { return };
        let mut next_chunk = self.editor_chunk.clone();
        let mut changed_chunk = false;
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == editor_tab) {
            if tab.mode == EditorMode::Edit {
                if let Some(chunk) = next_chunk.as_mut().filter(|c| c.tab_id == tab.id) {
                    let start = chunk.start.min(tab.draft.len());
                    let end = chunk.end.min(tab.draft.len()).max(start);
                    if tab.draft[start..end] != *self.editor.text {
                        let mut updated = String::with_capacity(
                            tab.draft.len().saturating_sub(end - start) + self.editor.text.len(),
                        );
                        updated.push_str(&tab.draft[..start]);
                        updated.push_str(&self.editor.text);
                        updated.push_str(&tab.draft[end..]);
                        tab.draft = updated;
                        chunk.start = start;
                        chunk.end = start + self.editor.text.len();
                        tab.dirty = true;
                        self.last_edit_time = None;
                        changed_chunk = true;
                    }
                } else if tab.draft != self.editor.text {
                    tab.draft = self.editor.text.clone();
                    tab.dirty = true;
                    self.last_edit_time = None;
                }
            }
        }
        if changed_chunk {
            if let Some(chunk) = &next_chunk {
                self.editor_chunk_anchors.insert(chunk.tab_id, chunk.start);
                if let Some(tab) = self.tabs.iter().find(|t| t.id == chunk.tab_id) {
                    next_chunk = Some(Self::editor_chunk_meta(
                        chunk.tab_id,
                        &tab.draft,
                        chunk.start,
                        chunk.end,
                    ));
                }
            }
            self.editor_chunk = next_chunk;
        }
    }

    /// Rel of the note bound to the AI conversation, if a tab is active.
    fn active_note_rel(&self) -> Option<String> {
        self.active_tab().map(|t| t.note_path.clone())
    }

    /// Root the in-memory chat map is stored under: the vault it was loaded from, else the
    /// active/pending vault, else the app dir. Never panics when no vault is open.
    fn ai_chats_io_root(&self) -> PathBuf {
        self.ai_chats_root
            .clone()
            .or_else(|| self.vault.as_ref().map(|v| v.root.clone()))
            .or_else(|| self.vault_pending.clone())
            .or_else(|| self.config.vault_path.as_ref().map(PathBuf::from))
            .unwrap_or_else(|| self.app_dir.clone())
    }

    /// Load `vault_root`'s conversations and bind the UI to the active note. The previous
    /// map must already be flushed: this replaces it without writing anything.
    fn adopt_ai_chats_for_vault(&mut self, vault_root: &Path) {
        // A pending background read belongs to the vault being left: bump the epoch so
        // its result is discarded, and drop it now so it is not even polled.
        self.ai_chats_epoch = self.ai_chats_epoch.wrapping_add(1);
        self.ai_chats_load = None;
        self.ai_chats_root = Some(vault_root.to_path_buf());
        self.ai_chats = load_ai_chats(vault_root);
        let next = self.active_note_rel().unwrap_or_else(|| AI_CHAT_UNBOUND_KEY.to_string());
        self.bind_ai_chat(next);
    }

    /// Point `ai.messages` at `next`'s conversation. Transient per-conversation UI state
    /// does not carry over.
    fn bind_ai_chat(&mut self, next: String) {
        self.ai_chat_key = Some(next.clone());
        self.ai.messages = self.ai_chats.get(&next).cloned().unwrap_or_default();
        self.ai.reasoning_open.clear();
        // 来源属于上一段对话的「查笔记」回答：换对话后绝不带过去。
        self.ai.clear_sources();
        self.ai.last_error = None;
        self.ai.last_prompt = None;
        self.ai.notice = None;
        self.ai.usage = None;
        self.ai.duration_ms = None;
        self.ai.streaming = false;
        self.ai.task = None;
        // A staged pre-send draft belongs to the note it was built for.
        self.ai_pending = None;
    }

    /// Write the in-memory conversation into the per-note map (and the current vault's
    /// `.runenote/ai-chats.json`) when it changed. An empty conversation writes nothing:
    /// only an explicit 清空 deletes an entry.
    pub fn flush_ai_chat(&mut self) {
        let key = self.ai_chat_key.clone().unwrap_or_else(|| AI_CHAT_UNBOUND_KEY.to_string());
        // Fast path: the stored conversation is already what we would write. Skip the
        // full clone + sanitize (a 4MiB chat cost 10.9ms) when nothing changed.
        if self.ai.messages.is_empty() || self.ai_chats.get(&key) == Some(&self.ai.messages) {
            return;
        }
        let mut messages = self.ai.messages.clone();
        sanitize_ai_messages(&mut messages);
        if self.ai_chats.get(&key) == Some(&messages) {
            return;
        }
        self.ai_chats.insert(key, messages);
        if self.ai_chats_load.is_some() {
            // The initial vault read is still in flight; writing now would persist a
            // partial map over the store. `poll_ai_chats_load` merges and saves instead.
            return;
        }
        let root = self.ai_chats_io_root();
        let _ = save_ai_chats(&root, &self.ai_chats);
    }

    /// Bind `ai.messages` to the active note: flush the old conversation first, then load the
    /// new note's one. Called from [`Self::load_editor_for_active`], so every tab/note switch
    /// and startup restore goes through it.
    pub fn sync_ai_chat_to_active(&mut self) {
        let next = self.active_note_rel().unwrap_or_else(|| AI_CHAT_UNBOUND_KEY.to_string());
        if self.ai_chat_key.as_deref() == Some(next.as_str()) {
            return;
        }
        // A reply still streaming belongs to the conversation we are leaving: keep the part
        // that already arrived (flushed below) and stop it so it cannot spill into the new one.
        if self.ai.streaming {
            self.stop_ai();
        }
        self.flush_ai_chat();
        self.bind_ai_chat(next);
    }

    pub fn load_editor_for_active(&mut self) {
        self.sync_ai_chat_to_active();
        // The find bar belongs to one note: switching tabs/notes or closing one clears it.
        let find_was_open = self.find.open;
        self.find.reset();
        self.preview_full = false;
        // v23 open-fast: every open/switch starts with one skeleton preview frame so the
        // tab/header/cached text paint immediately even for a huge note.
        self.preview_render_large = None;
        *self.preview_first_paint.borrow_mut() = None;
        let Some(idx) = self.active_tab else {
            self.editor = TextEdit::new("");
            self.editor_tab = None;
            self.editor_chunk = None;
            return;
        };
        let Some(tab) = self.tabs.get(idx) else { return };
        *self.preview_first_paint.borrow_mut() = Some(tab.id);
        let tab_id = tab.id;
        let large = tab.draft.len() >= LARGE_EDITOR_MIN_BYTES;
        if large && tab.mode == EditorMode::Edit {
            let draft = tab.draft.clone();
            let anchor = self.editor_chunk_anchors.get(&tab_id).copied().unwrap_or(0);
            let chunks = split_editor_chunks(&draft, EDITOR_CHUNK_TARGET_BYTES);
            let chosen = chunks
                .iter()
                .position(|&(s, e)| anchor >= s && anchor < e)
                .unwrap_or(0);
            let (start, end) = chunks.get(chosen).copied().unwrap_or((0, 0));
            self.install_editor_chunk(tab_id, &draft, start, end);
        } else if large {
            // Preview mode never needs the whole 455KB in a TextEdit buffer.
            self.editor = TextEdit::new("");
            self.editor_tab = Some(tab_id);
            self.editor_chunk = None;
            self.last_edit_time = None;
        } else {
            let mut edit = TextEdit::new(&tab.draft);
            let end = edit.text.len();
            edit.anchor = end;
            edit.focus = end;
            self.editor = edit;
            self.editor_tab = Some(tab_id);
            self.editor_chunk = None;
            self.last_edit_time = None;
        }
        if find_was_open {
            // The find input is gone; hand the keyboard back to the editor.
            self.editor.focused = true;
        }
        self.refresh_backlinks();
    }

    fn editor_chunk_meta(tab_id: u64, draft: &str, start: usize, end: usize) -> EditorChunk {
        let chunks = split_editor_chunks(draft, EDITOR_CHUNK_TARGET_BYTES);
        let total = chunks.len().max(1);
        let mut index = chunks.len();
        for (i, &(s, e)) in chunks.iter().enumerate() {
            if start >= s && start < e {
                index = i + 1;
                break;
            }
        }
        if index == chunks.len() && start >= draft.len() {
            index = chunks.len().max(1);
        }
        let line_start = editor_line_at(draft, start);
        let last_byte = end.saturating_sub(1).max(start).min(draft.len());
        let line_end = editor_line_at(draft, last_byte);
        let line_total = draft.bytes().filter(|&b| b == b'\n').count() + 1;
        EditorChunk {
            tab_id,
            start,
            end,
            index,
            total,
            line_start,
            line_end,
            line_total,
        }
    }

    fn install_editor_chunk(&mut self, tab_id: u64, draft: &str, start: usize, end: usize) {
        let mut edit = TextEdit::new(&draft[start..end]);
        edit.anchor = 0;
        edit.focus = 0;
        self.editor = edit;
        self.editor_tab = Some(tab_id);
        self.editor_chunk = Some(Self::editor_chunk_meta(tab_id, draft, start, end));
        self.editor_chunk_anchors.insert(tab_id, start);
        self.editor_chunk_jump_open = false;
        self.last_edit_time = None;
        if self.find.open {
            // Find/replace is chunk-local in chunked mode; old match offsets belong to the
            // previous chunk and must not select the wrong bytes in the new one.
            self.find.matches.clear();
            self.find.index = 0;
            self.find.last_query.clear();
            self.find.last_source_len = 0;
            self.find.last_source_hash = 0;
            self.find.tab_id = Some(tab_id);
        }
    }

    /// Load the next chunk (after flushing edits to the current chunk). Returns false at the end.
    pub fn editor_chunk_next(&mut self) -> bool {
        if self.editor_chunk.is_none() {
            return false;
        }
        self.flush_editor_to_tab();
        let Some(chunk) = self.editor_chunk.clone() else { return false };
        let Some((tab_id, draft)) = self
            .tabs
            .iter()
            .find(|t| t.id == chunk.tab_id)
            .map(|t| (t.id, t.draft.clone()))
        else {
            return false;
        };
        let start = chunk.end.min(draft.len());
        if start >= draft.len() {
            self.set_toast("已是最后一块");
            return false;
        }
        let tail = split_editor_chunks(&draft[start..], EDITOR_CHUNK_TARGET_BYTES);
        let (rel_start, rel_end) = tail.first().copied().unwrap_or((0, 0));
        self.install_editor_chunk(tab_id, &draft, start + rel_start, start + rel_end);
        self.editor.focused = true;
        true
    }

    /// Load the previous chunk (after flushing edits to the current chunk). Returns false at the start.
    pub fn editor_chunk_prev(&mut self) -> bool {
        if self.editor_chunk.is_none() {
            return false;
        }
        self.flush_editor_to_tab();
        let Some(chunk) = self.editor_chunk.clone() else { return false };
        if chunk.start == 0 {
            self.set_toast("已是第一块");
            return false;
        }
        let Some((tab_id, draft)) = self
            .tabs
            .iter()
            .find(|t| t.id == chunk.tab_id)
            .map(|t| (t.id, t.draft.clone()))
        else {
            return false;
        };
        let Some((start, end)) = editor_chunk_backward(&draft, chunk.start, EDITOR_CHUNK_TARGET_BYTES) else {
            return false;
        };
        self.install_editor_chunk(tab_id, &draft, start, end);
        // Put the caret at the end of the previous chunk when moving backwards.
        let end = self.editor.text.len();
        self.editor.anchor = end;
        self.editor.focus = end;
        self.editor.focused = true;
        true
    }

    /// Jump to a one-based chunk number (after flushing edits to the current chunk).
    pub fn editor_chunk_goto(&mut self, one_based: usize) -> bool {
        if self.editor_chunk.is_none() || one_based == 0 {
            return false;
        }
        self.flush_editor_to_tab();
        let Some(chunk) = self.editor_chunk.clone() else { return false };
        let Some((tab_id, draft)) = self
            .tabs
            .iter()
            .find(|t| t.id == chunk.tab_id)
            .map(|t| (t.id, t.draft.clone()))
        else {
            return false;
        };
        let chunks = split_editor_chunks(&draft, EDITOR_CHUNK_TARGET_BYTES);
        let Some(&(start, end)) = chunks.get(one_based - 1) else {
            return false;
        };
        self.install_editor_chunk(tab_id, &draft, start, end);
        self.editor.focused = true;
        true
    }

    /// Read the chunk-bar jump box, jump if valid, and clear it on success.
    pub fn editor_chunk_jump_from_input(&mut self) -> bool {
        let raw = self.editor_chunk_jump.text.trim().to_string();
        let Ok(target) = raw.parse::<usize>() else {
            self.set_toast("请输入块号（1 起的数字）");
            return false;
        };
        let total = self.editor_chunk.as_ref().map(|c| c.total).unwrap_or(0);
        if !self.editor_chunk_goto(target) {
            self.set_toast(format!("块号超出范围（1–{total}）"));
            return false;
        }
        self.editor_chunk_jump = TextEdit::new("");
        true
    }

    /// Legacy backlinks are not exposed anymore (the links panel uses the cached
    /// [`crate::links::LinkGraph`]); only remember that the old field is stale.
    /// This must never scan the vault on note-switch/save.
    pub fn refresh_backlinks(&mut self) {
        self.backlinks_stale = true;
    }

    /// Recompute legacy backlinks for the active note from disk (tests only; the UI
    /// uses [`Self::current_links`] / [`Self::ensure_links`] instead).
    #[cfg(test)]
    fn recompute_backlinks(&mut self) {
        self.backlinks_stale = false;
        let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) else {
            self.backlinks.clear();
            return;
        };
        if self.vault.is_none() {
            self.backlinks.clear();
            return;
        }
        let bodies = self.cached_bodies();
        if let Some(v) = &self.vault {
            self.backlinks = vault::backlinks(&v.notes, &bodies, &rel);
        }
    }

    pub fn open_note(&mut self, rel: &str) {
        // v0.5: stage timing for #2 (slow first frame on an 8k SMB vault). Only a total over
        // `OPEN_SLOW_MS` is logged, as one structured line with the path *length* only.
        let started = std::time::Instant::now();
        let mut read_ms = 0u128;
        let mut tab_ms = 0u128;
        self.flush_editor_to_tab();
        if let Some(idx) = self.active_tab {
            self.save_tab_if_dirty(idx);
        }
        if let Some(idx) = self.tabs.iter().position(|t| t.note_path == rel) {
            self.active_tab = Some(idx);
            let editor_at = std::time::Instant::now();
            self.load_editor_for_active();
            let editor_ms = editor_at.elapsed().as_millis();
            self.register_recent_note(rel);
            self.prefetch_recent_bodies();
            let config_at = std::time::Instant::now();
            self.remember_last_note();
            let config_ms = config_at.elapsed().as_millis();
            self.log_open_timing("open_note", rel, read_ms, tab_ms, editor_ms, config_ms, started.elapsed().as_millis());
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        // v23 open-fast: merge any background reads that already finished, then try the
        // body cache before touching disk (one `stat` instead of a full SMB read).
        self.drain_body_prefetch();
        let read_at = std::time::Instant::now();
        let (fm, body) = match self.cached_body_for_open(&root, rel) {
            Some(pair) => pair,
            None => {
                let content = vault::read_note(&root, rel).unwrap_or_default();
                vault::split_frontmatter(&content)
            }
        };
        read_ms = read_at.elapsed().as_millis();
        let tab_at = std::time::Instant::now();
        let title = Path::new(rel).file_stem().and_then(|s| s.to_str()).unwrap_or(rel).to_string();
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        // v0.4.0: an existing note opens in preview (看为主、改为辅); an empty note or a
        // brand new one still opens straight in the editor.
        let mode = self.default_open_mode(&body);
        self.tabs.push(Tab::new(id, rel.to_string(), title, body, fm, mode));
        self.active_tab = Some(self.tabs.len() - 1);
        tab_ms = tab_at.elapsed().as_millis();
        let editor_at = std::time::Instant::now();
        self.load_editor_for_active();
        let editor_ms = editor_at.elapsed().as_millis();
        self.register_recent_note(rel);
        self.prefetch_recent_bodies();
        let config_at = std::time::Instant::now();
        self.remember_last_note();
        let config_ms = config_at.elapsed().as_millis();
        self.log_open_timing("open_note", rel, read_ms, tab_ms, editor_ms, config_ms, started.elapsed().as_millis());
    }

    /// Decide what the preview pane paints for `tab` this frame (v23 open-fast).
    ///
    /// A cache miss right after an open/switch gets one skeleton frame plus a repaint
    /// request when the visible source is big enough to matter; notes at or above
    /// [`PREVIEW_LARGE_BYTES`] stay on the skeleton until the user asks to render.
    /// Consumes the one-shot marker, so the next frame renders.
    pub fn preview_paint(&self, tab: &Tab, source_len: usize) -> PreviewPaint {
        let large = tab.draft.len() >= PREVIEW_LARGE_BYTES
            && !self.preview_full
            && self.preview_render_large.as_deref() != Some(tab.note_path.as_str());
        if large {
            return PreviewPaint::SkeletonLarge;
        }
        let mut first = self.preview_first_paint.borrow_mut();
        if first.as_ref() == Some(&tab.id) {
            *first = None;
            // Only defer when a repaint can actually follow: headless scene renders have no
            // waker and must still produce a complete preview in their single frame.
            if source_len >= PREVIEW_FIRST_PAINT_DEFER_BYTES && self.repaint_waker.is_some() {
                return PreviewPaint::Skeleton;
            }
        }
        PreviewPaint::Render
    }

    /// Ask the runtime for one more frame (no-op when no waker is installed, e.g. tests).
    pub fn schedule_preview_repaint(&self) {
        if let Some(waker) = &self.repaint_waker {
            waker();
        }
    }

    /// 「渲染预览」 on a large note: the user accepts the render cost for this note.
    pub fn request_large_preview(&mut self, rel: &str) {
        self.preview_render_large = Some(rel.to_string());
        *self.preview_first_paint.borrow_mut() = None;
    }

    /// v0.5: write one structured timing line for a slow open/switch. The note text and the
    /// path itself are never logged, only the path length (see `OPEN_SLOW_MS`).
    #[allow(clippy::too_many_arguments)]
    fn log_open_timing(
        &self,
        op: &str,
        rel: &str,
        read_ms: u128,
        tab_ms: u128,
        editor_ms: u128,
        config_ms: u128,
        total_ms: u128,
    ) {
        if total_ms <= OPEN_SLOW_MS {
            return;
        }
        self.ui_log(&format!(
            "{op}: rel_len={} read_ms={read_ms} tab_ms={tab_ms} editor_ms={editor_ms} \
             config_ms={config_ms} total_ms={total_ms}",
            rel.chars().count()
        ));
    }

    /// v0.4.0: default mode for a note opened from disk — preview when it already has
    /// content (and [`Config::open_existing_in_preview`] is on), edit otherwise.
    fn default_open_mode(&self, body: &str) -> EditorMode {
        if self.config.open_existing_in_preview && !body.trim().is_empty() {
            EditorMode::Preview
        } else {
            EditorMode::Edit
        }
    }

    /// 记录一次打开笔记：去重、最新在前、只保留 vault 中仍存在的 rel、上限
    /// [`QUICK_OPEN_RECENT_LEN`]。供 `open_note` 与 `switch_tab` 共用。
    fn register_recent_note(&mut self, rel: &str) {
        let Some(v) = &self.vault else { return };
        // `v.notes` is sorted by rel (the scan installs it that way), so existence checks
        // are O(log N) instead of cloning all rels into a BTreeSet on every open/switch.
        let exists = |r: &str| v.notes.binary_search_by(|n| n.rel.as_str().cmp(r)).is_ok();
        // 只保留 vault 中仍存在的条目。
        self.recent_notes.retain(|r| exists(r));
        if !exists(rel) {
            return;
        }
        self.recent_notes.retain(|r| r != rel);
        self.recent_notes.insert(0, rel.to_string());
        self.recent_notes.truncate(QUICK_OPEN_RECENT_LEN);
    }

    /// ⌘O 候选列表：空查询时最近打开的笔记优先（最新在前、仅 vault 中仍存在），
    /// 非空查询沿用全库模糊搜索；无最近笔记时回退到全部笔记的前 20 条。
    /// 渲染与键盘导航共用此列表，避免选中索引与展示列表错位。
    pub fn quick_open_matches(&self) -> Vec<NoteMeta> {
        let Some(v) = &self.vault else { return Vec::new() };
        let q = self.quick_query.text.trim();
        if !q.is_empty() {
            return crate::search::filter_notes(&v.notes, q).into_iter().cloned().collect();
        }
        // Same sorted-rel binary search as `register_recent_note`: no BTreeSet clone and
        // no 5×N linear scan per frame.
        let recents: Vec<NoteMeta> = self
            .recent_notes
            .iter()
            .filter_map(|r| {
                v.notes
                    .binary_search_by(|n| n.rel.as_str().cmp(r.as_str()))
                    .ok()
                    .map(|i| v.notes[i].clone())
            })
            .collect();
        if !recents.is_empty() {
            return recents;
        }
        v.notes.iter().take(20).cloned().collect()
    }

    /// Open `rel` (creating the tab if needed) and put the caret on the `#heading` line.
    pub fn open_note_at_heading(&mut self, rel: &str, heading: Option<&str>) {
        self.open_note(rel);
        let Some(heading) = heading else { return };
        let Some(idx) = self.active_tab else { return };
        let offset = self
            .tabs
            .get(idx)
            .and_then(|t| vault::heading_byte_offset(&t.draft, heading));
        let Some(offset) = offset else { return };
        if let Some(tab) = self.tabs.get_mut(idx) {
            tab.mode = EditorMode::Edit;
        }
        self.load_editor_for_active();
        self.editor.anchor = offset.min(self.editor.text.len());
        self.editor.focus = self.editor.anchor;
        self.set_toast(format!("已跳到小节 {heading}"));
    }

    pub fn switch_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() || Some(idx) == self.active_tab {
            return;
        }
        let started = std::time::Instant::now();
        self.flush_editor_to_tab();
        if let Some(old) = self.active_tab {
            self.save_tab_if_dirty(old);
        }
        self.active_tab = Some(idx);
        let editor_at = std::time::Instant::now();
        self.load_editor_for_active();
        let editor_ms = editor_at.elapsed().as_millis();
        let config_at = std::time::Instant::now();
        self.remember_last_note();
        let config_ms = config_at.elapsed().as_millis();
        if let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) {
            self.register_recent_note(&rel);
            self.log_open_timing("switch_tab", &rel, 0, 0, editor_ms, config_ms, started.elapsed().as_millis());
        }
    }

    /// Remember the active note path so the next launch restores it (updates on change).
    ///
    /// v0.5: on the GUI shell path this only updates memory and arms the debounced write
    /// ([`Self::poll_last_note_save`]) instead of rewriting `config.json` on every open or
    /// tab switch (a synchronous write per open was part of the #2 first-frame stall).
    /// Synchronous setup paths without an event loop still write immediately.
    fn remember_last_note(&mut self) {
        let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) else { return };
        if self.config.last_note.as_deref() == Some(rel.as_str()) {
            return;
        }
        self.config.last_note = Some(rel);
        if self.defer_config_saves {
            self.last_note_save_at = Some(f64::NEG_INFINITY);
        } else {
            self.persist_config();
        }
    }

    pub fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        if Some(idx) == self.active_tab {
            self.flush_editor_to_tab();
        }
        self.save_tab_if_dirty(idx);
        let id = self.tabs[idx].id;
        self.tabs.remove(idx);
        self.editor_chunk_anchors.remove(&id);
        if self.editor_tab == Some(id) {
            self.editor_tab = None;
            self.editor_chunk = None;
        }
        let new_active = match self.active_tab {
            None => None,
            Some(a) if a == idx => {
                if self.tabs.is_empty() { None } else { Some(idx.min(self.tabs.len() - 1)) }
            }
            Some(a) if a > idx => Some(a - 1),
            Some(a) => Some(a),
        };
        self.active_tab = new_active;
        self.load_editor_for_active();
        self.remember_last_note();
    }

    pub fn new_note(&mut self) -> Option<String> {
        let root = self.vault.as_ref()?.root.clone();
        let mut name = "未命名.md".to_string();
        let mut n = 2;
        while root.join(&name).exists() {
            name = format!("未命名 {n}.md");
            n += 1;
        }
        let content = format!("# {}\n\n", name.trim_end_matches(".md"));
        let _ = vault::write_note(&root, &name, &content);
        self.refresh_vault();
        self.open_note(&name);
        // #78: the new note opens with the caret in the editor, ready to type.
        self.focus_editor_at_end();
        Some(name)
    }

    /// Put keyboard focus in the editor buffer with the caret at the end of the text.
    pub fn focus_editor_at_end(&mut self) {
        if let Some(idx) = self.active_tab {
            if let Some(tab) = self.tabs.get_mut(idx) {
                tab.mode = EditorMode::Edit;
            }
        }
        self.editor.focused = true;
        let end = self.editor.text.len();
        self.editor.anchor = end;
        self.editor.focus = end;
    }

    pub fn new_folder(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let mut name = "新文件夹".to_string();
        let mut n = 2;
        while root.join(&name).exists() {
            name = format!("新文件夹 {n}");
            n += 1;
        }
        let _ = vault::new_folder(&root, &name);
        self.refresh_vault();
        self.set_toast(format!("已创建文件夹 {name}"));
    }

    pub fn rename_note(&mut self, rel: &str, new_name: &str) -> Option<String> {
        let root = self.vault.as_ref()?.root.clone();
        match vault::rename_note(&root, rel, new_name) {
            Ok(new_rel) => {
                for t in self.tabs.iter_mut() {
                    if t.note_path == rel {
                        t.note_path = new_rel.clone();
                        t.title = Path::new(&new_rel).file_stem().and_then(|s| s.to_str()).unwrap_or(&new_rel).to_string();
                    }
                }
                // Keep the AI conversation attached to the note under its new rel.
                if let Some(chat) = self.ai_chats.remove(rel) {
                    self.ai_chats.insert(new_rel.clone(), chat);
                    let root = self.ai_chats_io_root();
                    let _ = save_ai_chats(&root, &self.ai_chats);
                }
                if self.ai_chat_key.as_deref() == Some(rel) {
                    self.ai_chat_key = Some(new_rel.clone());
                }
                self.refresh_vault();
                self.set_toast(format!("已重命名为 {new_rel}"));
                Some(new_rel)
            }
            Err(e) => {
                self.set_toast(format!("重命名失败: {e}"));
                None
            }
        }
    }

    pub fn delete_note(&mut self, rel: &str) {
        self.preview_cache.borrow_mut().invalidate_rel(rel);
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        match vault::trash_note(&root, rel) {
            Ok(trashed) => {
                if let Some(idx) = self.tabs.iter().position(|t| t.note_path == rel) {
                    self.close_tab(idx);
                }
                self.refresh_vault();
                self.set_toast(format!("已移入回收站: {trashed}"));
            }
            Err(e) => self.set_toast(format!("删除失败: {e}")),
        }
    }

    pub fn save_tab_if_dirty(&mut self, idx: usize) -> bool {
        let Some(tab) = self.tabs.get(idx) else { return false };
        if !tab.dirty {
            return false;
        }
        if Some(tab.id) == self.editor_tab && tab.mode == EditorMode::Edit {
            self.flush_editor_to_tab();
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return false };
        let Some(tab) = self.tabs.get_mut(idx) else { return false };
        let full = tab.full_text();
        let note_name = tab.title.clone();
        let rel = tab.note_path.clone();
        match vault::write_note(&root, &rel, &full) {
            Ok(_) => {
                tab.dirty = false;
                tab.recount();
                let t = tab.id;
                self.body_cache.remove(&rel);
                self.invalidate_search_sync();
                self.preview_cache.borrow_mut().invalidate_rel(&rel);
                // v0.4.0: a saved note changes the link graph for every note.
                self.invalidate_links();
                if Some(t) == self.editor_tab {
                    self.last_edit_time = None;
                }
                self.after_save(&note_name, &rel);
                // #49: a first save of an auto-named note takes the title from its heading.
                self.auto_rename_untitled_tab();
                true
            }
            Err(e) => {
                self.set_toast(format!("保存失败: {e}"));
                false
            }
        }
    }

    fn after_save(&mut self, note_name: &str, _rel: &str) {
        self.set_toast("已保存");
        self.last_saved_at = Some(chrono::Local::now().format("%H:%M:%S").to_string());
        self.refresh_backlinks();
        if self.config.git.auto_commit && self.git.is_repo {
            self.git.pending = Some((note_name.to_string(), f64::NEG_INFINITY));
        }
    }

    /// Re-read the git state of the open vault (repo? last sha? identity configured?).
    pub fn refresh_git_state(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        self.git.is_repo = crate::git::is_git_repo(&root);
        self.git.last_commit = if self.git.is_repo { crate::git::last_commit_short(&root) } else { None };
        self.git.auto_commit = self.config.git.auto_commit && self.git.is_repo;
        self.git.missing_identity = self.git.is_repo && crate::git::missing_git_identity(&root);
    }

    /// One-click `git init` for a vault that is not a repository yet.
    pub fn git_init_vault(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        match crate::git::init_repo(&root) {
            Ok(()) => {
                self.refresh_git_state();
                self.set_toast("已初始化 Git 仓库（保存笔记后即可自动提交）");
            }
            Err(e) => self.set_toast(format!("初始化 Git 仓库失败: {e}")),
        }
    }

    /// Load the most recent commits and open the popup.
    pub fn open_git_history(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        self.git.history = if self.git.is_repo { crate::git::recent_commits(&root, 5) } else { Vec::new() };
        self.git.history_open = true;
    }

    pub fn close_git_history(&mut self) {
        self.git.history_open = false;
    }

    /// Copy the short SHA of the last commit (status bar click).
    pub fn copy_short_sha(&mut self, tx: &mut rune::Tx) {
        let Some(sha) = self.git.last_commit.clone() else {
            self.set_toast(if self.git.is_repo { "还没有 Git 提交" } else { "当前 vault 不是 Git 仓库" });
            return;
        };
        tx.copy(sha.clone());
        self.set_toast(format!("已复制 commit {sha}"));
    }

    /// #59: copy the full SHA of history row `i` (per-row copy button in the dialog).
    pub fn copy_history_sha(&mut self, i: usize, tx: &mut rune::Tx) {
        let Some(cm) = self.git.history.get(i).cloned() else { return };
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        match crate::git::full_sha(&root, &cm.sha) {
            Some(full) => {
                tx.copy(full.clone());
                self.set_toast(format!("已复制 commit {}", crate::ai::truncate_chars(&full, 12)));
            }
            None => self.set_toast(format!("无法解析完整 commit {}", cm.sha)),
        }
    }

    /// Save every dirty tab (used on window close) plus the in-progress AI conversation.
    pub fn save_all_tabs(&mut self) {
        self.flush_editor_to_tab();
        for idx in 0..self.tabs.len() {
            self.save_tab_if_dirty(idx);
        }
        self.flush_ai_chat();
    }

    pub fn save_active(&mut self) -> bool {
        if let Some(idx) = self.active_tab {
            if Some(self.tabs[idx].id) == self.editor_tab && self.tabs[idx].mode == EditorMode::Edit {
                self.flush_editor_to_tab();
            }
            self.save_tab_if_dirty(idx)
        } else {
            false
        }
    }

    /// Install the runtime waker on the preview image cache (`AppSpec::setup`). Headless
    /// runs and tests keep the no-op waker installed by `setup_inner`.
    pub fn install_image_waker(&mut self, waker: rune::Waker) {
        // The same waker drives the deferred preview frame and the prefetch completions.
        self.repaint_waker = Some(Arc::clone(&waker));
        self.prefetch_enabled = true;
        self.image_cache = std::rc::Rc::new(rune::ImageCache::new(waker));
    }

    /// Handle a pasted clipboard image: save its PNG under `<vault>/assets/`, insert a
    /// relative Markdown image link at the editor caret/selection (or append it to the
    /// draft when the editor is not showing this note), mark the tab dirty and save it.
    ///
    /// Returns true when the image was saved and the link inserted; every failure
    /// (no note, oversized, write error) only toasts and leaves the app usable.
    pub fn paste_image_bytes(&mut self, png: &[u8]) -> bool {
        // Some platform paths can deliver the same clipboard image paste twice (e.g. the
        // focused field + root handler or a delayed native duplicate); suppress an identical
        // image within 6 seconds so one paste always produces one asset + one Markdown link.
        use sha2::{Digest, Sha256};
        let digest: [u8; 32] = {
            let mut hasher = Sha256::new();
            hasher.update(png);
            let out = hasher.finalize();
            let mut arr = [0u8; 32];
            arr.copy_from_slice(&out);
            arr
        };
        if let Some((last_digest, at)) = self.last_image_paste
            && last_digest == digest
            && at.elapsed().as_secs() < 6
        {
            return true;
        }
        if png.len() > assets::MAX_PASTED_IMAGE_BYTES {
            self.set_toast(format!(
                "图片超过 {} MiB，未粘贴",
                assets::MAX_PASTED_IMAGE_BYTES / (1024 * 1024)
            ));
            return false;
        }
        let Some(idx) = self.active_tab else {
            self.set_toast("没有打开的笔记，无法粘贴图片");
            return false;
        };
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的 vault，无法粘贴图片");
            return false;
        };
        let note_rel = self.tabs[idx].note_path.clone();
        let asset_rel = match assets::save_pasted_png(&root, png, chrono::Local::now()) {
            Ok(rel) => rel,
            Err(e) => {
                self.set_toast(format!("粘贴图片失败: {e}"));
                return false;
            }
        };
        let link = assets::image_markdown(&note_rel, &asset_rel);
        let tab_id = self.tabs[idx].id;
        let editing = self.editor_tab == Some(tab_id) && self.tabs[idx].mode == EditorMode::Edit;
        if editing {
            // 编辑模式下插入到 caret/选区处（`insert` 替换选区），草稿与编辑器缓冲区同步；
            // 把光标落到插入的链接之后，焦点交回编辑器，粘贴后可见插入并可继续输入。
            let at = self.editor.anchor.min(self.editor.focus);
            self.editor.insert(&link);
            // Flushes the whole editor text for normal notes, or only the edited slice
            // back into the full draft in chunked-edit mode.
            self.flush_editor_to_tab();
            let caret = (at + link.len()).min(self.editor.text.len());
            self.editor.set_selection(caret, caret);
            self.editor.focused = true;
        } else {
            // 非编辑模式（或编辑器未绑定当前标签）：只把资源+链接落到草稿与磁盘，
            // 不切模式、不抢焦点；编辑器缓冲区若绑定当前标签则与草稿保持一致。
            let draft = &mut self.tabs[idx].draft;
            if !draft.is_empty() && !draft.ends_with('\n') {
                draft.push('\n');
            }
            draft.push_str(&link);
            if self.editor_tab == Some(tab_id) {
                let draft = self.tabs[idx].draft.clone();
                self.editor.replace_text(draft);
            }
        }
        self.tabs[idx].dirty = true;
        if self.save_tab_if_dirty(idx) {
            self.last_image_paste = Some((digest, std::time::Instant::now()));
            self.set_toast(format!("已粘贴图片 {asset_rel}（切换预览 ⌘E 可看图）"));
            true
        } else {
            false
        }
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.active_tab.and_then(|i| self.tabs.get(i))
    }

    pub fn active_body(&self) -> String {
        match self.active_tab() {
            Some(t) => t.draft.clone(),
            None => String::new(),
        }
    }

    /// Frontmatter `kind` of the active note (`note` when none / unknown), used to adapt the
    /// AI system prompt to the note's protocol kind.
    pub fn active_kind(&self) -> String {
        self.active_tab()
            .map(|t| crate::templates::parse_kind(&t.full_text()))
            .unwrap_or_else(|| crate::templates::NOTE_KIND.to_string())
    }

    /// System prompt for the next AI request: skills + optional note + the active note's
    /// kind guidance (empty for plain notes), plus the 「查笔记」 `# Related Notes` section
    /// when `related` is given. Without it the prompt is byte-identical to the plain one.
    pub fn ai_system_prompt_with_related(
        &self,
        note: Option<&str>,
        related: Option<&crate::ai::RelatedNotes>,
    ) -> String {
        crate::ai::build_system_prompt_with_related(
            &self.skills,
            note,
            &self.active_kind(),
            related,
            self.config.ai_search.effective_total_chars(),
        )
    }

    /// Modification time of a note as recorded by the last vault scan (0 when unknown).
    /// Part of the preview cache key, so external edits invalidate a rendered preview.
    ///
    /// v0.5: `Vault::notes` is always sorted by `rel` (every scan/refresh installs it that
    /// way and nothing reorders it afterwards), so this is a binary search instead of a
    /// linear scan over 8k+ notes on every preview frame (#2).
    pub fn note_mtime(&self, rel: &str) -> u128 {
        let Some(v) = &self.vault else { return 0 };
        match v.notes.binary_search_by(|n| n.rel.as_str().cmp(rel)) {
            Ok(i) => v.notes[i].mtime,
            Err(_) => 0,
        }
    }

    /// Cached `(words, chars)` for the active note. Recomputed on open and on save so the
    /// status bar does no per-keystroke work.
    pub fn active_counts(&self) -> (usize, usize) {
        match self.active_tab() {
            Some(t) => (t.word_count, t.char_count),
            None => (0, 0),
        }
    }

    pub fn toggle_mode(&mut self) {
        self.flush_editor_to_tab();
        if let Some(idx) = self.active_tab {
            if let Some(tab) = self.tabs.get_mut(idx) {
                tab.mode = match tab.mode {
                    EditorMode::Edit => EditorMode::Preview,
                    EditorMode::Preview => EditorMode::Edit,
                };
            }
            self.load_editor_for_active();
        }
    }

    pub fn set_mode(&mut self, mode: EditorMode) {
        self.flush_editor_to_tab();
        if let Some(idx) = self.active_tab {
            if let Some(tab) = self.tabs.get_mut(idx) {
                tab.mode = mode;
            }
            self.load_editor_for_active();
        }
    }

    /// `⌘F`: open the in-note find bar. A preview tab switches back to edit so the current
    /// match can be selected; pressing `⌘F` again refocuses and selects the query.
    /// Returns false when there is no note to search (or another view is showing).
    pub fn open_find(&mut self) -> bool {
        if self.view != View::Notes {
            return false;
        }
        let Some(idx) = self.active_tab else { return false };
        if self.find.open {
            self.find.query.focused = true;
            let len = self.find.query.text.len();
            self.find.query.set_selection(0, len);
            self.editor.focused = false;
            return true;
        }
        self.flush_editor_to_tab();
        if self.tabs[idx].mode != EditorMode::Edit {
            self.tabs[idx].mode = EditorMode::Edit;
            self.load_editor_for_active();
        }
        self.find.open = true;
        self.find.tab_id = Some(self.tabs[idx].id);
        self.find.query = TextEdit::new("");
        self.find.query.focused = true;
        self.find.replace = TextEdit::new("");
        self.find.last_query.clear();
        self.find.last_source_len = if self.editor_chunk.is_some() {
            self.editor.text.len()
        } else {
            self.tabs[idx].draft.len()
        };
        self.find.matches.clear();
        self.find.index = 0;
        self.editor.focused = false;
        true
    }

    /// Close the find bar (Esc / 关闭) and hand keyboard focus back to the editor.
    pub fn close_find(&mut self) {
        self.find.reset();
        self.editor.focused = true;
    }

    /// Replace the editor selection `start..end` with a plain Markdown blockquote plus an
    /// empty `旁注：` line ([`marginalia_block`]). Surrounding text is untouched; the tab is
    /// marked dirty and the normal autosave path persists it. Reversed ranges are accepted,
    /// invalid ranges and empty selections only toast.
    pub fn insert_marginalia_for_selection(&mut self, start: usize, end: usize) -> bool {
        let (start, end) = if start <= end { (start, end) } else { (end, start) };
        let Some(selected) = self.editor.text.get(start..end).map(str::to_string) else {
            self.set_toast("选区无效，未插入旁注");
            return false;
        };
        let Some(mut block) = marginalia_block(&selected) else {
            self.set_toast("请先选中要转为旁注的内容");
            return false;
        };
        // The quote keeps the line break that followed the selection, so the text
        // after it does not end up glued to `旁注：`.
        let keep_newline = selected.ends_with('\n');
        if keep_newline {
            block.push('\n');
        }
        self.editor.set_selection(start, end);
        self.editor.insert(&block);
        if keep_newline {
            let caret = start + block.len() - 1;
            self.editor.set_selection(caret, caret);
        }
        if let Some(idx) = self.active_tab {
            if Some(self.tabs[idx].id) == self.editor_tab {
                self.tabs[idx].dirty = true;
            }
        }
        self.set_toast("已插入旁注块");
        true
    }

    /// Move to the next/previous match (wrapping around) and select it in the editor.
    pub fn find_step(&mut self, forward: bool, tx: &mut rune::Tx) {
        if !self.find.open || self.find.matches.is_empty() {
            return;
        }
        self.find.index = find_step_index(self.find.index, self.find.matches.len(), forward);
        self.find_apply_current(tx);
    }

    /// Select the current match in the editor and scroll the editor viewport near its line.
    /// `TextArea` has no scroll-to-offset API, so the scroll is a line-height approximation
    /// (wrapped lines can be off); the selection itself is exact.
    pub fn find_apply_current(&mut self, tx: &mut rune::Tx) {
        let Some((start, end)) = self.find.current() else { return };
        let line = {
            let Some(tab) = self.active_tab() else { return };
            if tab.mode != EditorMode::Edit || self.editor_tab != Some(tab.id) {
                return;
            }
            // The editor buffer is authoritative while editing (it may be a frame ahead of
            // the tab draft right after a programmatic replace).
            let source = &self.editor.text;
            let mut cut = start.min(source.len());
            while cut > 0 && !source.is_char_boundary(cut) {
                cut -= 1;
            }
            source[..cut].bytes().filter(|&b| b == b'\n').count()
        };
        self.editor.set_selection(start, end);
        let line_height = if self.config.editor_line_height.is_finite() && self.config.editor_line_height > 0.0 {
            self.config.editor_line_height
        } else {
            17.5
        };
        // Keep two lines of context above the match instead of pinning it to the top edge.
        let y = ((line as f32) - 2.0).max(0.0) * line_height;
        tx.scroll_to_instant("editor-scroll", 0.0, y);
    }

    /// Poll hook for the find bar: recompute matches when the query or the note text changed.
    /// Returns true when something was recomputed.
    pub fn find_poll(&mut self, tx: &mut rune::Tx) -> bool {
        if !self.find.open {
            return false;
        }
        let Some(tab) = self.active_tab() else { return false };
        let chunked = self.editor_chunk.as_ref().is_some_and(|c| c.tab_id == tab.id);
        // In chunked-edit mode, find/replace operates on the loaded chunk only; offsets
        // must never be applied to the full draft (they would select the wrong text).
        let source_text: &str = if chunked { &self.editor.text } else { &tab.draft };
        let (id, len) = (tab.id, source_text.len());
        let query_changed = self.find.last_query != self.find.query.text;
        let same_target = self.find.tab_id == Some(id) && !query_changed;
        // Length plus a cheap content hash: a same-length edit keeps `len` but must still
        // recompute. The hash is only needed when everything else looks unchanged.
        let source_hash = if same_target && self.find.last_source_len == len {
            frame_content_hash(source_text)
        } else {
            0
        };
        let source_changed =
            self.find.last_source_len != len || (same_target && source_hash != self.find.last_source_hash);
        if same_target && !source_changed {
            return false;
        }
        // Borrow the source for the search only; no full clone of the note.
        let matches = find_matches(source_text, &self.find.query.text);
        let hash_now = if same_target && self.find.last_source_len == len {
            source_hash
        } else {
            frame_content_hash(source_text)
        };
        self.find.tab_id = Some(id);
        self.find.last_query = self.find.query.text.clone();
        self.find.last_source_len = len;
        self.find.last_source_hash = hash_now;
        self.find.matches = matches;
        if query_changed {
            self.find.index = 0;
            self.find_apply_current(tx);
        } else {
            self.find.index = self.find.index.min(self.find.matches.len().saturating_sub(1));
        }
        true
    }

    /// Replace the current match in the active editor buffer and select the next one.
    /// An empty replacement deletes the match. No-op with an empty query; a missing match
    /// only shows a toast. Poll copies the editor text into the tab draft (marking it dirty)
    /// so the normal save/autosave path persists it.
    pub fn replace_current_match(&mut self, tx: &mut rune::Tx) {
        if !self.find.open || self.find.query.text.is_empty() {
            return;
        }
        let Some(range) = self.find.current() else {
            self.set_toast("没有可替换的匹配");
            return;
        };
        let Some(tab) = self.active_tab() else { return };
        if tab.mode != EditorMode::Edit || self.editor_tab != Some(tab.id) {
            return;
        }
        let query = self.find.query.text.clone();
        let replacement = self.find.replace.text.clone();
        let source = self.editor.text.clone();
        let Some((text, matches, index)) = find_replace_one(&source, &query, range, &replacement) else {
            return;
        };
        self.editor.set_selection(range.0, range.1);
        self.editor.insert(&replacement);
        self.find.matches = matches;
        self.find.index = index;
        self.find.last_query = query;
        self.find.last_source_len = text.len();
        self.find_apply_current(tx);
    }

    /// Replace every match in the active editor buffer in one edit (one undo step) and
    /// refresh the match counter. No-op with an empty query or no match.
    pub fn replace_all_matches(&mut self, tx: &mut rune::Tx) {
        if !self.find.open || self.find.query.text.is_empty() {
            return;
        }
        let Some(tab) = self.active_tab() else { return };
        if tab.mode != EditorMode::Edit || self.editor_tab != Some(tab.id) {
            return;
        }
        let query = self.find.query.text.clone();
        let replacement = self.find.replace.text.clone();
        let (text, count) = find_replace_all(&self.editor.text, &query, &replacement);
        if count == 0 {
            self.set_toast("没有可替换的匹配");
            return;
        }
        let len = self.editor.text.len();
        self.editor.set_selection(0, len);
        self.editor.insert(&text);
        self.find.matches = find_matches(&self.editor.text, &query);
        self.find.index = 0;
        self.find.last_query = query;
        self.find.last_source_len = self.editor.text.len();
        self.find_apply_current(tx);
        self.set_toast(format!("已替换 {count} 处"));
    }

    pub fn begin_rename_active(&mut self) {
        if let Some((rel, title)) = self.active_tab().map(|t| (t.note_path.clone(), t.title.clone())) {
            self.rename_target = Some(rel);
            self.rename_edit = TextEdit::new(&title);
            self.rename_open = true;
        }
    }

    pub fn confirm_rename(&mut self) {
        let Some(rel) = self.rename_target.clone() else {
            self.rename_open = false;
            return;
        };
        let new_name = self.rename_edit.text.trim().to_string();
        if new_name.is_empty() {
            self.set_toast("名称不能为空");
            return;
        }
        self.rename_note(&rel, &new_name);
        self.rename_open = false;
        self.rename_target = None;
    }

    pub fn begin_delete_active(&mut self) {
        if let Some(tab) = self.active_tab() {
            self.delete_target = Some(tab.note_path.clone());
            self.delete_confirm = true;
        }
    }

    pub fn confirm_delete(&mut self) {
        if let Some(rel) = self.delete_target.clone() {
            self.delete_note(&rel);
        }
        self.delete_confirm = false;
        self.delete_target = None;
    }

    /// Follow a `[[target]]` link. `target` may carry a `#heading` anchor, in which case the
    /// caret lands on that heading line; `[[#heading]]` jumps inside the current note.
    pub fn open_wikilink(&mut self, target: &str) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let notes = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
        let (note_part, anchor) = vault::split_wikilink_anchor(target);
        if note_part.is_empty() {
            if let Some(heading) = anchor {
                if let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) {
                    self.open_note_at_heading(&rel, Some(heading));
                }
            }
            return;
        }
        if let Some(rel) = vault::resolve_wikilink(&notes, note_part) {
            self.open_note_at_heading(&rel, anchor);
        } else {
            let rel = vault::wikilink_new_rel(note_part);
            if vault::note_path(&root, &rel).is_some() {
                let _ = vault::write_note(&root, &rel, "");
                self.refresh_vault();
                self.open_note(&rel);
                self.set_toast(format!("已新建笔记 {rel}"));
            }
        }
    }

    /// #50: whether a preview link points outside the vault (internal wikilinks use the
    /// `runenote://` scheme and get no hover target).
    pub fn is_external_link(url: &str) -> bool {
        let url = url.trim();
        !url.is_empty() && !url.starts_with("runenote://")
    }

    /// #50: record the link the pointer hovers in the preview. Leaving the link, an empty
    /// href or an internal wikilink clears it; the URL is only shown, never opened.
    pub fn set_link_hover(&mut self, url: Option<&str>) {
        self.link_hover = url
            .map(str::trim)
            .filter(|u| Self::is_external_link(u))
            .map(str::to_string);
    }

    /// Handle a click on a link in the Markdown preview: internal wikilinks open in the
    /// vault, `http(s)`/`mailto` links are copied (there is no embedded browser), anything
    /// else is reported, never panicked on.
    pub fn handle_link(&mut self, url: &str) {
        let url = url.trim();
        if let Some(target) = url.strip_prefix("runenote://wikilink/") {
            self.open_wikilink(target);
        } else if url.starts_with("http://") || url.starts_with("https://") {
            self.clipboard_copy = Some(url.to_string());
            self.set_toast(format!("已复制链接: {}", crate::ai::truncate_chars(url, 80)));
        } else if let Some(addr) = url.strip_prefix("mailto:") {
            self.clipboard_copy = Some(addr.to_string());
            self.set_toast(format!("已复制邮箱: {}", crate::ai::truncate_chars(addr, 80)));
        } else if url.is_empty() {
            // Nothing to do for an empty href.
        } else {
            self.set_toast(format!("不支持的链接: {}", crate::ai::truncate_chars(url, 60)));
        }
    }

    /// Follow a link clicked inside an AI answer: internal wikilinks open the note when it
    /// exists and only toast when it does not — unlike [`Self::open_wikilink`] this never
    /// creates a note, because citations are AI-generated and may be hallucinated.
    pub fn handle_ai_link(&mut self, url: &str) {
        let url = url.trim();
        if let Some(target) = url.strip_prefix("runenote://wikilink/") {
            self.open_wikilink_readonly(target);
        } else {
            self.handle_link(url);
        }
    }

    /// Open a `[[target]]` that exists in the vault; a missing one is reported, never created.
    fn open_wikilink_readonly(&mut self, target: &str) {
        let notes = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
        let (note_part, anchor) = vault::split_wikilink_anchor(target);
        if note_part.is_empty() {
            if let Some(heading) = anchor {
                if let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) {
                    self.open_note_at_heading(&rel, Some(heading));
                }
            }
            return;
        }
        match vault::resolve_wikilink(&notes, note_part) {
            Some(rel) => self.open_note_at_heading(&rel, anchor),
            None => self.set_toast(format!(
                "笔记不存在：{}",
                crate::ai::truncate_chars(note_part, 60)
            )),
        }
    }

    /// Queue `text` for the OS clipboard (flushed by `app::poll`) and confirm with a toast.
    pub fn copy_text(&mut self, text: impl Into<String>, label: &str) {
        let text = text.into();
        self.clipboard_copy = Some(text.clone());
        self.set_toast(format!("已复制{label}: {}", crate::ai::truncate_chars(&text, 80)));
    }

    /// Copy the active note's wikilink: `[[标题]]` at the vault root, `[[目录/标题]]` inside a
    /// folder so the link always resolves.
    pub fn copy_active_wikilink(&mut self) {
        let Some(tab) = self.active_tab() else {
            self.set_toast("没有打开的笔记");
            return;
        };
        let rel = tab.note_path.clone();
        let title = Path::new(&rel).file_stem().and_then(|s| s.to_str()).unwrap_or(&rel).to_string();
        let link = match rel.rsplit_once('/') {
            Some((dir, _)) => format!("[[{dir}/{title}]]"),
            None => format!("[[{title}]]"),
        };
        self.copy_text(link, "wikilink");
    }

    /// Reveal the active note in the system file manager.
    pub fn reveal_active_in_folder(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) else {
            self.set_toast("没有打开的笔记");
            return;
        };
        let Some(path) = vault::note_path(&root, &rel) else { return };
        match reveal_in_file_manager(&path) {
            Ok(()) => self.set_toast(format!("已在文件夹中显示 {rel}")),
            Err(e) => self.set_toast(format!("无法打开文件夹: {e}")),
        }
    }

    /// Copy the active note's full Markdown to the OS clipboard. When the active tab is being
    /// edited, the live editor buffer wins over the stale in-memory draft; otherwise the note is
    /// (re)read from disk so the clipboard always holds the complete current content.
    pub fn copy_active_note(&mut self) {
        let Some(tab) = self.active_tab().cloned() else {
            self.set_toast("没有打开的笔记");
            return;
        };
        let text = if Some(tab.id) == self.editor_tab && tab.mode == EditorMode::Edit {
            format!("{}{}", tab.frontmatter, self.editor.text)
        } else {
            let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
                self.set_toast("没有打开的笔记");
                return;
            };
            match vault::read_note(&root, &tab.note_path) {
                Ok(content) => content,
                Err(_) => tab.full_text(),
            }
        };
        self.copy_text(text, "当前笔记");
    }

    /// Copy one message's reasoning trace only (never the answer text). Empty traces are a
    /// no-op, matching the hidden controls in the AI panel.
    pub fn copy_ai_reasoning(&mut self, index: usize) {
        let Some(reasoning) = self.ai.messages.get(index).map(|m| m.reasoning.clone()) else {
            return;
        };
        if reasoning.trim().is_empty() {
            return;
        }
        self.copy_text(reasoning, "推理过程");
    }

    /// Copy the whole conversation as Markdown. An empty conversation only toasts; the
    /// clipboard is left untouched.
    pub fn copy_ai_conversation(&mut self) {
        let markdown = crate::ai::conversation_markdown(&self.ai.messages);
        if markdown.trim().is_empty() {
            self.set_toast("当前对话为空");
            return;
        }
        self.clipboard_copy = Some(markdown);
        self.set_toast("已复制当前对话 Markdown");
    }

    /// Export the active note's AI conversation as a plain Markdown note under
    /// `<vault>/AI对话/<note stem>.md`. An existing file is never overwritten: a timestamp
    /// (and a counter) is appended instead. Returns the written vault-relative path.
    /// Missing vault/note, an empty conversation and write errors only toast.
    pub fn export_ai_conversation_to_note(&mut self) -> Option<String> {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的 vault，无法导出对话");
            return None;
        };
        let Some(tab) = self.active_tab() else {
            self.set_toast("没有打开的笔记，无法导出对话");
            return None;
        };
        let title = tab.title.clone();
        let stem = vault::sanitize_file_name(
            Path::new(&tab.note_path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("对话"),
        );
        let Some(content) = crate::ai::conversation_note(&title, &self.ai.messages) else {
            self.set_toast("当前对话为空，无法导出");
            return None;
        };
        let rel = unique_ai_export_rel(&root, &stem);
        match vault::write_note(&root, &rel, &content) {
            Ok(_) => {
                self.refresh_vault();
                self.set_toast(format!("已导出对话到 {rel}"));
                Some(rel)
            }
            Err(e) => {
                self.set_toast(format!("导出对话失败: {e}"));
                None
            }
        }
    }

    /// 「追加到笔记」: kept for the existing UI call site, but it **never writes** any
    /// more — it only builds the diff preview. Call
    /// [`Self::confirm_apply_preview`] to actually write and save.
    pub fn append_ai_message_to_note(&mut self, index: usize) -> bool {
        self.preview_append_ai_message(index)
    }

    /// Put selected text into the AI input as context (the user adds the question and
    /// sends it). Switches to the AI panel and focuses the input; an empty selection only
    /// toasts. Existing input text is kept.
    pub fn ask_ai_about_selection(&mut self, selected: &str) {
        let selected = selected.trim();
        if selected.is_empty() {
            self.set_toast("请先选中文本");
            return;
        }
        self.view = View::Notes;
        self.right_tab = RightTab::Ai;
        let prompt = crate::ai::selection_prompt(selected);
        let existing = self.ai.input.text.trim_end().to_string();
        let text = if existing.is_empty() { prompt } else { format!("{existing}\n\n{prompt}") };
        self.ai.input = TextEdit::new(&text);
        let end = self.ai.input.text.len();
        self.ai.input.set_selection(end, end);
        self.ai.input.focused = true;
        self.editor.focused = false;
        self.set_toast("已把选中内容带入 AI 输入框");
    }

    /// 从剪贴板纯文本派生标题：优先第一个 `# ` 标题，否则第一条非空行（剥常见
    /// Markdown 前缀/后缀，截断至 24 字符）；全空则 None。
    fn title_from_clipboard(text: &str) -> Option<String> {
        const MAX_LEN: usize = 24;
        let strip_md = |s: &str| -> String {
            let mut t = s.trim().trim_start_matches('#').trim();
            t = t.trim_start_matches(['-', '*', '+']).trim();
            t = t.strip_prefix('>').unwrap_or(t).trim();
            t.trim_end_matches(|c: char| c.is_whitespace() || c == '.' || c == '!' || c == '?').to_string()
        };
        // 1. 第一个 `# ` 一级标题。
        for line in text.lines() {
            if let Some(rest) = line.trim().strip_prefix("# ") {
                let rest = rest.trim();
                if !rest.is_empty() {
                    return Some(rest.chars().take(MAX_LEN).collect::<String>().trim_end().to_string());
                }
            }
        }
        // 2. 第一条非空行。
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            let t = strip_md(line);
            if !t.is_empty() {
                return Some(t.chars().take(MAX_LEN).collect::<String>().trim_end().to_string());
            }
        }
        None
    }

    /// 从剪贴板纯文本新建笔记：标题派生、重名自动追 `-2`/`-3`…、以 `# ` 开头则原样
    /// 否则加一级标题包裹，写入 vault 根目录并打开。可独立于 UI 测试。
    pub fn create_note_from_clipboard_text(&mut self, text: &str) -> Result<String, String> {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            return Err("没有打开的 vault".into());
        };
        let text = text.trim();
        if text.is_empty() {
            return Err("剪贴板为空".into());
        }
        let title = AppState::title_from_clipboard(text)
            .unwrap_or_else(|| format!("剪贴板-{}", crate::daily::today()));
        let clean = vault::sanitize_file_name(&title);
        let mut rel = format!("{clean}.md");
        let mut n = 2;
        while root.join(&rel).exists() {
            rel = format!("{clean}-{n}.md");
            n += 1;
        }
        let content = if text.starts_with("# ") {
            text.to_string()
        } else {
            format!("# {title}\n\n{text}\n")
        };
        vault::write_note(&root, &rel, &content).map_err(|e| e.to_string())?;
        self.refresh_vault();
        self.open_note(&rel);
        self.set_toast(format!("已从剪贴板新建 {rel}"));
        Ok(rel)
    }

    /// 打开应用数据目录（`app_dir`，`RUNENOTE_APP_DIR` 可覆盖）。
    pub fn open_app_dir(&mut self) {
        match open_folder_in_file_manager(&self.app_dir) {
            Ok(()) => self.set_toast(format!("已打开 {}", self.app_dir.display())),
            Err(e) => self.set_toast(format!("无法打开应用数据目录: {e}")),
        }
    }

    /// 打开当前 Vault 根目录。
    pub fn open_vault_dir(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的 vault");
            return;
        };
        match open_folder_in_file_manager(&root) {
            Ok(()) => self.set_toast(format!("已打开 {}", root.display())),
            Err(e) => self.set_toast(format!("无法打开 Vault 目录: {e}")),
        }
    }

    pub fn open_daily(&mut self) {
        let date = crate::daily::today();
        self.open_daily_date(&date);
    }

    /// Open (creating if needed) `daily/<date>.md` and focus the editor at the end.
    pub fn open_daily_date(&mut self, date: &str) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        if let Ok(rel) = crate::daily::ensure_daily(&root, date) {
            self.refresh_vault();
            self.open_note(&rel);
            if let Some(idx) = self.active_tab {
                if let Some(tab) = self.tabs.get_mut(idx) {
                    tab.mode = EditorMode::Edit;
                }
            }
            self.load_editor_for_active();
            self.editor.focused = true;
            let end = self.editor.text.len();
            self.editor.anchor = end;
            self.editor.focus = end;
        }
    }

    /// Open the daily note `delta` days away from the active daily note (or from today).
    pub fn shift_daily(&mut self, delta: i64) {
        let base = self
            .active_tab()
            .and_then(|t| crate::daily::date_from_rel(&t.note_path))
            .unwrap_or_else(crate::daily::today);
        if let Some(date) = crate::daily::shift_date(&base, delta) {
            self.open_daily_date(&date);
        }
    }

    /// 清空当前笔记的对话（只删这一条，其他笔记的对话保留）。
    pub fn clear_ai(&mut self) {
        self.stop_ai();
        self.ai.messages.clear();
        self.ai.last_error = None;
        self.ai.streaming = false;
        self.ai.task = None;
        self.ai.last_prompt = None;
        self.ai.notice = None;
        self.ai.usage = None;
        self.ai.duration_ms = None;
        self.ai.models_open = false;
        self.ai.reasoning_open.clear();
        self.ai.clear_sources();
        let key = self.ai_chat_key.clone().unwrap_or_else(|| AI_CHAT_UNBOUND_KEY.to_string());
        if self.ai_chats.remove(&key).is_some() {
            let root = self.ai_chats_io_root();
            let _ = save_ai_chats(&root, &self.ai_chats);
        }
    }

    /// Open/close the model dropdown; fetch `/models` the first time it is opened.
    pub fn toggle_ai_models(&mut self) {
        if self.ai.models.is_empty() {
            self.ai.models_open = true;
            self.start_ai_test();
        } else {
            self.ai.models_open = !self.ai.models_open;
        }
    }

    /// Pick a model from the `/models` dropdown.
    pub fn select_ai_model(&mut self, model: &str) {
        let model = model.trim().to_string();
        if model.is_empty() {
            return;
        }
        self.config.ai.model = model.clone();
        self.edits.ai_model = TextEdit::new(&model);
        self.ai.models_open = false;
        self.persist_config();
        self.set_toast(format!("模型已切换为 {model}"));
    }

    /// Re-send the last prompt after a failure, replacing the failed bubble.
    pub fn retry_ai(&mut self) {
        if self.ai.streaming {
            return;
        }
        let Some(prompt) = self.ai.last_prompt.clone() else {
            self.set_toast("没有可重试的请求");
            return;
        };
        while self.ai.messages.last().is_some_and(|m| m.error) {
            self.ai.messages.pop();
        }
        if self.ai.messages.last().is_some_and(|m| m.role == "user" && m.content == prompt) {
            self.ai.messages.pop();
        }
        self.ai.last_error = None;
        // A failed 「查笔记」 question must be retried with the very same related notes,
        // otherwise the retry would answer without the snippets it was asked about.
        let related = self.ai.last_related.clone();
        // A failed cross-note rewrite keeps its target/sha so the retried answer can still
        // be previewed (send_ai_inner clears it, so it is restored with the new index).
        let cross = self.ai.cross_target.clone();
        self.send_ai_inner(prompt, false, related);
        if let Some(mut target) = cross {
            if self.ai.messages.last().is_some_and(|m| m.role == "assistant" && !m.error) {
                target.message_index = self.ai.messages.len() - 1;
                self.ai.cross_target = Some(target);
            }
        }
    }

    pub fn start_ai_test(&mut self) {
        self.ai_test_result = Some("测试中…".into());
        // The start time lives with the background test; the duration lands in the shared
        // slot before the result does, so the settings label can always pair the two.
        let started = std::time::Instant::now();
        let duration_ms = Arc::new(AtomicU64::new(crate::ai::AI_TEST_MS_NONE));
        self.ai_test_ms = Arc::clone(&duration_ms);
        let base = self.config.ai.base_url.clone();
        let key = self.config.ai.api_key.clone();
        self.ai_test_slot = Some(crate::ai::spawn_test_models(base, key, started, duration_ms));
    }

    /// Measured duration of the last connection test, `None` while it runs or before the first.
    pub fn ai_test_duration_ms(&self) -> Option<u64> {
        match self.ai_test_ms.load(Ordering::Relaxed) {
            crate::ai::AI_TEST_MS_NONE => None,
            ms => Some(ms),
        }
    }

    pub fn toggle_skill_by_slug(&mut self, slug: &str) {
        let dir = skills_dir(&self.app_dir);
        let mut now = false;
        if let Some(sk) = self.skills.iter_mut().find(|s| s.slug == slug) {
            sk.enabled = !sk.enabled;
            now = sk.enabled;
            let _ = skills::save_skill(&dir, sk);
        }
        skills::sort_skills(&mut self.skills);
        if self.skills_selected.as_deref() == Some(slug) {
            self.skill_enabled = now;
        }
        self.set_toast(if now { "已启用 skill" } else { "已停用 skill" });
    }

    /// Turn every skill on or off in one go (the list is re-sorted so enabled ones stay on top).
    pub fn set_all_skills_enabled(&mut self, enabled: bool) {
        let dir = skills_dir(&self.app_dir);
        let total = self.skills.len();
        for sk in self.skills.iter_mut() {
            sk.enabled = enabled;
            let _ = skills::save_skill(&dir, sk);
        }
        skills::sort_skills(&mut self.skills);
        if let Some(selected) = self.skills_selected.as_deref() {
            let now = self.skills.iter().find(|s| s.slug == selected).map(|s| s.enabled);
            if let Some(now) = now {
                self.skill_enabled = now;
            }
        }
        self.set_toast(if enabled {
            format!("已启用全部 skill（{total} 个）")
        } else {
            format!("已停用全部 skill（{total} 个）")
        });
    }

    /// Rescan `app_dir/plugins` (startup, window focus, opening settings, manual refresh).
    /// Deliberately never called per frame.
    pub fn reload_plugins(&mut self) {
        self.plugins = crate::plugins::scan_plugins(&self.app_dir);
        self.ensure_plugin_config_edits();
        // A pending confirmation for a plugin that disappeared (uninstalled
        // outside the app) must not linger and enable something later.
        if let Some(id) = &self.plugin_enable_confirm {
            if !self.plugins.iter().any(|entry| entry.id() == *id) {
                self.plugin_enable_confirm = None;
            }
        }
    }

    /// Seed `plugin_config_edits` from effective config values for every plugin
    /// that has a valid manifest and declared config fields. Existing edits are
    /// never overwritten so in-flight typing is not swallowed.
    pub fn ensure_plugin_config_edits(&mut self) {
        for entry in &self.plugins {
            let Some(manifest) = &entry.manifest else {
                continue;
            };
            // A valid manifest means entry.errors is empty (see scan_plugins).
            let id = entry.id();
            let Ok(effective) = crate::plugins::effective_plugin_config(&self.app_dir, manifest)
            else {
                continue;
            };
            let Some(object) = effective.as_object() else {
                continue;
            };
            for field in &manifest.config {
                let key = format!("{id}:{}", field.key);
                if self.plugin_config_edits.contains_key(&key) {
                    continue;
                }
                let text = object
                    .get(&field.key)
                    .map(|v| match v {
                        serde_json::Value::String(s) => s.clone(),
                        _ => v.to_string(),
                    })
                    .unwrap_or_else(|| {
                        field
                            .default
                            .as_ref()
                            .map(|d| match d {
                                serde_json::Value::String(s) => s.clone(),
                                _ => d.to_string(),
                            })
                            .unwrap_or_default()
                    });
                self.plugin_config_edits
                    .insert(key, TextEdit::new(&text));
            }
        }
    }

    /// Save pending edits for one plugin's declared config fields to
    /// `plugin-data/<id>/config.json`. On any parse failure toast and write
    /// nothing; on success flush the file and toast confirmation.
    pub fn save_plugin_config_for(&mut self, id: &str) {
        let Some(entry) = self.plugins.iter().find(|e| e.id() == id) else {
            self.set_toast(format!("找不到插件: {id}"));
            return;
        };
        let Some(manifest) = &entry.manifest else {
            self.set_toast(format!("插件 {id} 清单无效"));
            return;
        };
        if !entry.errors.is_empty() {
            self.set_toast(format!("插件 {id} 清单无效: {}", entry.errors.join("; ")));
            return;
        }

        let mut values = serde_json::Map::new();
        for field in &manifest.config {
            let edit_key = format!("{id}:{}", field.key);
            let raw = self
                .plugin_config_edits
                .get(&edit_key)
                .map(|e| e.text.clone())
                .unwrap_or_default();
            match crate::plugins::parse_config_input(&field.kind, &raw) {
                Ok(value) => {
                    values.insert(field.key.clone(), value);
                }
                Err(e) => {
                    self.set_toast(format!("保存插件配置失败: {e}"));
                    return;
                }
            }
        }

        if let Err(e) = crate::plugins::save_plugin_config(&self.app_dir, manifest, &values) {
            self.set_toast(format!("保存插件配置失败: {e}"));
            return;
        }

        // Re-seed edits from disk so the UI shows persisted values.
        if let Ok(effective) = crate::plugins::effective_plugin_config(&self.app_dir, manifest) {
            if let Some(object) = effective.as_object() {
                for field in &manifest.config {
                    let edit_key = format!("{id}:{}", field.key);
                    if let Some(v) = object.get(&field.key) {
                        let text = match v {
                            serde_json::Value::String(s) => s.clone(),
                            _ => v.to_string(),
                        };
                        self.plugin_config_edits
                            .insert(edit_key, TextEdit::new(&text));
                    }
                }
            }
        }
        self.set_toast(format!("已保存插件配置: {id}"));
    }

    /// Reload `mcp.json` and `skills/` when another program edited them (#32). Runs on window
    /// focus; returns true only when something actually changed.
    pub fn reload_mcp_skills_if_changed(&mut self) -> bool {
        let sig = mcp_skills_signature(&self.app_dir);
        if self.mcp_skills_sig == Some(sig) {
            return false;
        }
        self.mcp = mcp::load_mcp(&mcp_path(&self.app_dir));
        mcp::apply_test_summaries(&mut self.mcp, &self.mcp_test_cache);
        self.skills = skills::scan_skills(&skills_dir(&self.app_dir));
        skills::sort_skills(&mut self.skills);
        self.mcp_skills_sig = Some(sig);
        // The selected skill may have been deleted or renamed outside the app: never keep a
        // stale selection pointing at a slug that no longer exists.
        if let Some(slug) = self.skills_selected.clone() {
            if !self.skills.iter().any(|s| s.slug == slug) {
                self.skills_selected = None;
                self.skill_name = TextEdit::new("");
                self.skill_desc = TextEdit::new("");
                self.skill_body = TextEdit::new("");
                self.skill_slug = TextEdit::new("");
                self.skill_enabled = false;
                self.skill_delete_confirm = false;
            }
        }
        // #68: a normal reload is not a log event; the toast is enough.
        self.set_toast("已重新加载 MCP 与 Skills");
        true
    }

    /// Persist one plugin's enabled flag, refresh the list and report the result.
    pub fn set_plugin_enabled(&mut self, id: &str, enabled: bool) {
        match crate::plugins::set_enabled(&self.app_dir, id, enabled) {
            Ok(()) => {
                self.reload_plugins();
                self.set_toast(format!(
                    "{} {}",
                    if enabled { "已启用插件" } else { "已停用插件" },
                    id
                ));
            }
            Err(e) => self.set_toast(format!("插件状态保存失败: {e}")),
        }
    }

    /// Toggle from the settings UI. Enabling a plugin that declares anything
    /// beyond `vault.read` opens an inline confirmation instead of persisting
    /// immediately; disabling (and safe plugins) apply right away.
    pub fn request_plugin_toggle(&mut self, id: &str, enabled: bool) {
        if !enabled {
            self.plugin_enable_confirm = None;
            self.set_plugin_enabled(id, false);
            return;
        }
        let permissions = self
            .plugins
            .iter()
            .find(|entry| entry.id() == id)
            .and_then(|entry| entry.manifest.as_ref())
            .map(|manifest| manifest.permissions.clone())
            .unwrap_or_default();
        if crate::plugins::requires_permission_confirmation(&permissions) {
            self.plugin_enable_confirm = Some(id.to_string());
        } else {
            self.plugin_enable_confirm = None;
            self.set_plugin_enabled(id, true);
        }
    }

    pub fn confirm_plugin_enable(&mut self) {
        if let Some(id) = self.plugin_enable_confirm.take() {
            self.set_plugin_enabled(&id, true);
        }
    }

    pub fn cancel_plugin_enable(&mut self) {
        self.plugin_enable_confirm = None;
    }

    pub fn open_skills_import(&mut self) {
        self.skills_import_dir = TextEdit::new("");
        self.skills_import_open = true;
    }

    /// Import every `SKILL.md` found (recursively) under the pasted directory.
    pub fn apply_skills_import(&mut self) {
        let raw = self.skills_import_dir.text.trim().to_string();
        if raw.is_empty() {
            self.set_toast("请填写要导入的目录路径");
            return;
        }
        let dir = skills_dir(&self.app_dir);
        match skills::import_dir(Path::new(&raw), &dir) {
            Ok(report) => {
                self.skills = skills::scan_skills(&dir);
                if let Some(slug) = self.skills_selected.clone() {
                    if self.skills.iter().any(|s| s.slug == slug) {
                        self.select_skill(&slug);
                    }
                }
                self.skills_import_open = false;
                self.set_toast(report.message());
            }
            Err(e) => self.set_toast(format!("导入 skill 失败: {e}")),
        }
    }

    pub fn open_skill_preview(&mut self) {
        self.skill_preview_text = crate::ai::build_system_prompt(&self.skills, None);
        self.skill_preview_open = true;
    }

    pub fn open_note_menu(&mut self, rel: &str) {
        self.note_menu_target = Some(rel.to_string());
        self.note_menu_open = true;
    }

    pub fn close_note_menu(&mut self) {
        self.note_menu_open = false;
        self.note_menu_target = None;
    }

    /// v0.5.0 Lane A: open/close the sidebar `⋯` overflow menu.
    pub fn open_sidebar_menu(&mut self) {
        self.sidebar_menu_open = true;
    }

    pub fn close_sidebar_menu(&mut self) {
        self.sidebar_menu_open = false;
    }

    /// #47: open the target-folder picker for `rel` (the note menu closes behind it).
    pub fn open_move_note(&mut self, rel: &str) {
        self.note_menu_open = false;
        self.note_menu_target = None;
        self.move_note_target = Some(rel.to_string());
        self.move_note_open = true;
    }

    pub fn close_move_note(&mut self) {
        self.move_note_open = false;
        self.move_note_target = None;
    }

    /// #47: move `rel` into `target_dir` ("" = vault root). A dirty buffer is saved first;
    /// when that save fails nothing is moved. On success every open tab, the last-note
    /// pointer, the body/preview caches and the vault/search state follow the new path.
    pub fn move_note_to(&mut self, rel: &str, target_dir: &str) -> bool {
        self.flush_editor_to_tab();
        if let Some(idx) = self.tabs.iter().position(|t| t.note_path == rel) {
            // `save_tab_if_dirty` is false for a clean tab too, so only a dirty tab that
            // failed to save aborts the move.
            if self.tabs[idx].dirty && !self.save_tab_if_dirty(idx) {
                return false;
            }
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("移动失败: 未打开 vault");
            return false;
        };
        match vault::move_note(&root, rel, target_dir) {
            Ok(new_rel) => {
                for t in self.tabs.iter_mut() {
                    if t.note_path == rel {
                        t.note_path = new_rel.clone();
                        t.title = Path::new(&new_rel)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&new_rel)
                            .to_string();
                    }
                }
                self.body_cache.remove(rel);
                self.body_cache.remove(&new_rel);
                self.invalidate_search_sync();
                self.preview_cache.borrow_mut().invalidate_rel(rel);
                self.preview_cache.borrow_mut().invalidate_rel(&new_rel);
                if let Some(pos) = self.recent_notes.iter().position(|r| r == rel) {
                    self.recent_notes[pos] = new_rel.clone();
                }
                if self.config.last_note.as_deref() == Some(rel) {
                    self.config.last_note = Some(new_rel.clone());
                    self.persist_config();
                }
                self.refresh_vault();
                // Reveal the moved note: expand the destination and its parents.
                if let Some(v) = &mut self.vault {
                    let mut prefix = String::new();
                    for part in target_dir.split('/').filter(|p| !p.is_empty()) {
                        if !prefix.is_empty() {
                            prefix.push('/');
                        }
                        prefix.push_str(part);
                        v.expanded_dirs.insert(prefix.clone());
                    }
                }
                self.remember_last_note();
                self.close_move_note();
                self.set_toast(format!("已移动到 {new_rel}"));
                true
            }
            Err(e) => {
                self.set_toast(format!("移动失败: {e}"));
                false
            }
        }
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        // Toasts can echo server errors, so credentials never reach the screen (#86).
        let msg = crate::log::redact(&msg.into());
        // Mirror error-like toasts into the app log (normal reload/refresh chatter stays
        // out of the log); redaction above already ran before anything is written.
        if !crate::app::headless_scene_run() && is_error_like_toast(&msg) {
            crate::log::log_line(&self.app_dir, &format!("toast: {msg}"));
        }
        self.toast = Some(msg);
        self.toast_until = None;
    }

    // --- #8 file tree ordering ------------------------------------------------

    pub fn toggle_tree_sort(&mut self) {
        self.tree_sort = self.tree_sort.toggled();
        self.set_toast(format!("文件树排序: {}", self.tree_sort.label()));
    }

    /// Paint one more page of the sidebar file tree (#65).
    pub fn show_more_tree_rows(&mut self) {
        self.tree_limit = self.tree_limit.saturating_add(TREE_PAGE_SIZE);
    }

    /// #46 「折叠全部」: collapse every folder and return to the first page. Notes and
    /// directories are untouched, so root-level rows stay visible and expanding restores.
    pub fn collapse_all_tree(&mut self) {
        if let Some(v) = &mut self.vault {
            v.expanded_dirs.clear();
        }
        self.tree_limit = TREE_PAGE_SIZE;
        self.set_toast("已折叠全部文件夹");
    }

    // --- #79 clipboard helpers ------------------------------------------------

    /// `[[title]]` wikilink text for a note.
    pub fn copy_wikilink_for(&self, rel: &str) -> String {
        let title = Path::new(rel).file_stem().and_then(|s| s.to_str()).unwrap_or(rel);
        format!("[[{title}]]")
    }

    /// Absolute on-disk path for a note (vault root joined with the relative path).
    pub fn copy_path_for(&self, rel: &str) -> String {
        match &self.vault {
            Some(v) => v.root.join(rel).to_string_lossy().to_string(),
            None => rel.to_string(),
        }
    }

    // --- #80 tab context menu -------------------------------------------------

    pub fn open_tab_menu(&mut self, id: u64) {
        self.tab_menu_target = Some(id);
        self.tab_menu_open = true;
    }

    pub fn close_tab_menu(&mut self) {
        self.tab_menu_open = false;
        self.tab_menu_target = None;
    }

    fn tab_index_for(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Close every tab except `id`.
    pub fn close_other_tabs(&mut self, id: u64) {
        let Some(keep) = self.tab_index_for(id) else {
            self.close_tab_menu();
            return;
        };
        for idx in (0..self.tabs.len()).rev() {
            if idx != keep {
                self.close_tab(idx);
            }
        }
        self.close_tab_menu();
    }

    /// Close every tab to the right of `id`.
    pub fn close_tabs_right(&mut self, id: u64) {
        let Some(keep) = self.tab_index_for(id) else {
            self.close_tab_menu();
            return;
        };
        for idx in (keep + 1..self.tabs.len()).rev() {
            self.close_tab(idx);
        }
        self.close_tab_menu();
    }

    // --- #81 empty search -----------------------------------------------------

    pub fn clear_search(&mut self) {
        self.search.query = TextEdit::new("");
        self.search.body_hits.clear();
        self.search.pending_at = None;
        self.search.pending_id = None;
        self.search.searching = false;
    }

    // --- #82 focus mode / #83 shortcut cheat sheet ----------------------------

    pub fn toggle_focus_mode(&mut self) {
        self.focus_mode = !self.focus_mode;
        self.set_toast(if self.focus_mode { "专注模式：已隐藏左右栏（⌘\\ 退出）" } else { "专注模式已关闭" });
    }

    pub fn open_keys_help(&mut self) {
        self.keys_help_open = true;
    }

    pub fn close_keys_help(&mut self) {
        self.keys_help_open = false;
    }

    // --- #75 编辑器字号快捷键 -------------------------------------------------

    /// ⌘+ / ⌘-：步长 1，夹紧到 [`EDITOR_FONT_SIZE_MIN`]..=[`EDITOR_FONT_SIZE_MAX`]；
    /// ⌘0：回到默认字号。持久化并 toast 当前值；不碰普通文本输入（由 `app::on_key`
    /// 只在 `Key::Command` 上触发，无修饰键的 `+`/`-`/`0` 照常交给编辑器）。
    pub fn adjust_editor_font_size(&mut self, delta: f32) {
        let size = if delta == 0.0 {
            Config::default().editor_font_size
        } else {
            (self.config.editor_font_size + delta)
                .clamp(EDITOR_FONT_SIZE_MIN, EDITOR_FONT_SIZE_MAX)
        };
        self.config.editor_font_size = size;
        self.persist_config();
        self.set_toast(format!("编辑器字号：{size:.0} pt"));
    }

    // --- #80 设置分区恢复默认 -------------------------------------------------

    /// v0.5.0: the single settings entry. Every door (⌘, / top button / ribbon / command
    /// palette / status bar) goes through here so the target section is explicit and the
    /// search box starts empty. `open-settings` and the default buttons pass
    /// [`SettingsSection::General`].
    pub fn open_settings(&mut self, section: SettingsSection) {
        self.settings_open = true;
        self.settings_section = section;
        self.settings_search = TextEdit::new("");
        self.reload_plugins();
    }

    /// 把 `sec` 对应的 Config 字段与同步的 `SettingsEdits` 回到默认值并持久化。
    /// 只碰该分区自己的配置：不动 vault 笔记，不动插件安装/启用状态，不动其他分区。
    pub fn reset_settings_section(&mut self, sec: SettingsSection) {
        let def = Config::default();
        match sec {
            SettingsSection::General => {
                self.config.theme = def.theme;
                self.config.left_width = def.left_width;
                self.config.right_width = def.right_width;
                self.config.autosave = def.autosave;
                self.config.editor_font_size = def.editor_font_size;
                self.config.editor_line_height = def.editor_line_height;
                self.config.open_existing_in_preview = def.open_existing_in_preview;
                self.config.search = def.search;
                self.edits.search_max_hits =
                    TextEdit::new(&self.config.search.max_hits.to_string());
                self.theme = self.config.theme;
            }
            SettingsSection::Ai => {
                self.config.ai = def.ai;
                self.config.ai_search = def.ai_search;
                self.edits.ai_search_auto_attach = self.config.ai_search.auto_attach;
                self.edits.ai_search_current_folder =
                    self.config.ai_search.scope == AiSearchScope::CurrentFolder;
                self.edits.ai_search_top_k =
                    TextEdit::new(&self.config.ai_search.top_k.to_string());
                self.edits.ai_search_snippet_chars =
                    TextEdit::new(&self.config.ai_search.snippet_chars.to_string());
                self.edits.ai_search_total_chars =
                    TextEdit::new(&self.config.ai_search.total_chars.to_string());
                self.edits.ai_base_url = TextEdit::new(&self.config.ai.base_url);
                self.edits.ai_api_key = TextEdit::new(&self.config.ai.api_key);
                self.edits.ai_model = TextEdit::new(&self.config.ai.model);
                self.edits.ai_max_tokens = TextEdit::new(&self.config.ai.max_tokens.to_string());
                self.edits.ai_temperature =
                    TextEdit::new(&self.config.ai.temperature.to_string());
                self.edits.ai_confirm_before_send = self.config.ai.confirm_before_send;
                self.edits.ai_embedding_base_url = TextEdit::new(&self.config.ai.embedding.base_url);
                self.edits.ai_embedding_api_key = TextEdit::new(&self.config.ai.embedding.api_key);
                self.edits.ai_embedding_model = TextEdit::new(&self.config.ai.embedding.model);
                self.edits.ai_vision_base_url = TextEdit::new(&self.config.ai.vision.base_url);
                self.edits.ai_vision_api_key = TextEdit::new(&self.config.ai.vision.api_key);
                self.edits.ai_vision_model = TextEdit::new(&self.config.ai.vision.model);
            }
            SettingsSection::Sync => {
                self.config.sync = def.sync;
                self.edits.sync_endpoint = TextEdit::new(&self.config.sync.endpoint);
                self.edits.sync_region = TextEdit::new(&self.config.sync.region);
                self.edits.sync_bucket = TextEdit::new(&self.config.sync.bucket);
                self.edits.sync_prefix = TextEdit::new(&self.config.sync.prefix);
                self.edits.sync_access_key = TextEdit::new(&self.config.sync.access_key);
                self.edits.sync_secret_key = TextEdit::new(&self.config.sync.secret_key);
                self.edits.sync_hub_url = TextEdit::new(&self.config.sync.hub_url);
                self.edits.sync_hub_token = TextEdit::new(&self.config.sync.hub_token);
            }
            SettingsSection::Notify => {
                self.config.notify = def.notify;
                self.edits.tg_token = TextEdit::new(&self.config.notify.bot_token);
                self.edits.tg_chat_id = TextEdit::new(&self.config.notify.chat_id);
            }
            SettingsSection::Git => {
                self.config.git = def.git;
                self.edits.git_template = TextEdit::new(&self.config.git.commit_template);
                self.edits.git_debounce = TextEdit::new(&self.config.git.debounce_secs.to_string());
                self.git.auto_commit = self.config.git.auto_commit && self.git.is_repo;
            }
            SettingsSection::Plugins => {
                // 只丢弃尚未保存的插件配置草稿，不动插件安装与启用状态。
                self.plugin_config_edits.clear();
            }
            SettingsSection::About => {}
        }
        self.persist_config();
        self.set_toast(format!("已恢复 {} 默认", sec.label()));
    }

    // --- #76 external modification detection ----------------------------------

    /// Ask `poll` to re-check the vault on disk after the window regains focus.
    pub fn request_focus_check(&mut self) {
        self.focus_check_at = Some(f64::NEG_INFINITY);
    }

    /// Re-scan when the vault changed underneath us (edited by another program). Dirty tabs are
    /// left alone so unsaved edits are never thrown away. Returns true when a refresh happened.
    pub fn check_external_changes(&mut self) -> bool {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.vault_sig = None;
            return false;
        };
        let sig = scan_signature(&root);
        if self.vault_sig.is_none() {
            self.vault_sig = Some(sig);
            return false;
        }
        if self.vault_sig == Some(sig) {
            return false;
        }
        if self.tabs.iter().any(|t| t.dirty) {
            // Keep the stale signature so the next focus check retries once edits are saved.
            return false;
        }
        self.refresh_vault();
        // #68: a normal refresh is not a log event; the toast is enough.
        self.set_toast("检测到外部修改，已刷新 vault");
        true
    }

    /// Status-bar text for the last successful save (#84).
    pub fn last_saved_label(&self) -> String {
        match &self.last_saved_at {
            Some(t) => format!("上次保存 {t}"),
            None => "尚未保存".to_string(),
        }
    }

    /// #73: full sync status text for the cloud chip hover tooltip.
    pub fn sync_status_full(&self) -> String {
        if self.sync.running {
            return "同步中…".to_string();
        }
        if let Some(chip) = self.sync.failure_chip() {
            let mut out = format!("{chip} · 连续 {} 次失败", self.sync.consecutive_failures);
            if let Some(err) = self.sync.last_error() {
                out.push_str(": ");
                out.push_str(&crate::sync::truncate_error(err, 160));
            }
            if let Some(ts) = self.sync.last_success_at {
                out.push_str(&format!("；上次成功 {}", SyncState::stamp(ts)));
            }
            return out;
        }
        if !self.sync.last_summary.is_empty()
            || !self.sync.status_short.trim().is_empty()
            || !self.sync.last_sync_display.trim().is_empty()
        {
            return format!("云: {} （{}）", self.sync.status_short, self.sync.last_sync_display);
        }
        "云: 未同步".to_string()
    }

    /// #73: full git status text for the git chip hover tooltip.
    pub fn git_status_full(&self) -> String {
        if !self.git.is_repo {
            return "当前 vault 不是 Git 仓库".to_string();
        }
        let sha = self.git.last_commit.as_deref().unwrap_or("-");
        let mut out = format!("Git 分支 HEAD: {sha}（短 SHA 点击可复制）");
        if self.git.auto_commit {
            out.push_str("；自动提交已开启");
        }
        if self.git.missing_identity {
            out.push_str("；未配置 git user.name / user.email，自动提交会被拒绝");
        }
        out
    }

    pub fn select_skill(&mut self, slug: &str) {
        if let Some(s) = self.skills.iter().find(|s| s.slug == slug) {
            self.skills_selected = Some(s.slug.clone());
            self.skill_name = TextEdit::new(&s.name);
            self.skill_desc = TextEdit::new(&s.description);
            self.skill_body = TextEdit::new(&s.body);
            self.skill_slug = TextEdit::new(&s.slug);
            self.skill_enabled = s.enabled;
            self.skill_delete_confirm = false;
        }
    }

    /// Save the editor fields. When the slug field changed, the skill file is renamed
    /// (write the new file first, then delete the old one).
    pub fn save_selected_skill(&mut self) {
        let Some(slug) = self.skills_selected.clone() else { return };
        let dir = skills_dir(&self.app_dir);
        let mut target_slug = slug.clone();
        let wanted_slug = self.skill_slug.text.trim().to_string();
        if !wanted_slug.is_empty() && wanted_slug != slug {
            match skills::rename_skill(&dir, &slug, &wanted_slug) {
                Ok(new_slug) => {
                    if let Some(s) = self.skills.iter_mut().find(|s| s.slug == slug) {
                        s.slug = new_slug.clone();
                    }
                    self.skills_selected = Some(new_slug.clone());
                    target_slug = new_slug;
                }
                Err(e) => {
                    self.set_toast(format!("改 slug 失败: {e}"));
                    return;
                }
            }
        }
        let mut saved_name = None;
        let mut err = None;
        if let Some(s) = self.skills.iter_mut().find(|s| s.slug == target_slug) {
            s.name = self.skill_name.text.trim().to_string();
            s.description = self.skill_desc.text.trim().to_string();
            s.body = self.skill_body.text.clone();
            s.enabled = self.skill_enabled;
            match skills::save_skill(&dir, s) {
                Ok(()) => saved_name = Some(s.name.clone()),
                Err(e) => err = Some(e.to_string()),
            }
        }
        self.skill_slug = TextEdit::new(&target_slug);
        skills::sort_skills(&mut self.skills);
        if let Some(e) = err {
            self.set_toast(format!("保存 skill 失败: {e}"));
        } else if let Some(n) = saved_name {
            self.set_toast(format!("已保存 skill: {n}"));
        }
    }

    pub fn toggle_selected_skill(&mut self) {
        self.skill_enabled = !self.skill_enabled;
        self.save_selected_skill();
    }

    pub fn new_skill(&mut self) {
        let dir = skills_dir(&self.app_dir);
        let slug = skills::unique_slug(&dir, "new-skill");
        let skill = Skill::template(slug.clone());
        if let Err(e) = skills::save_skill(&dir, &skill) {
            self.set_toast(format!("新建 skill 失败: {e}"));
            return;
        }
        self.skills = skills::scan_skills(&dir);
        self.select_skill(&slug);
        self.set_toast("已新建 skill");
    }

    pub fn delete_selected_skill(&mut self) {
        let Some(slug) = self.skills_selected.clone() else { return };
        let _ = skills::delete_skill(&skills_dir(&self.app_dir), &slug);
        self.skills = skills::scan_skills(&skills_dir(&self.app_dir));
        self.skills_selected = None;
        self.skill_delete_confirm = false;
        if let Some(first) = self.skills.first().map(|s| s.slug.clone()) {
            self.select_skill(&first);
        }
        self.set_toast("已删除 skill");
    }

    pub fn open_mcp_form(&mut self, edit: Option<&McpServer>) {
        match edit {
            Some(server) => {
                self.mcp_form.editing = Some(server.name.clone());
                self.mcp_form.name = TextEdit::new(&server.name);
                self.mcp_form.command = TextEdit::new(&server.command);
                self.mcp_form.args = TextEdit::new(server.args.join(" "));
                self.mcp_form.env = TextEdit::new(
                    server.env.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("\n"),
                );
                self.mcp_form.cwd = TextEdit::new(server.cwd.clone().unwrap_or_default());
            }
            None => {
                self.mcp_form.editing = None;
                self.mcp_form.name = TextEdit::new("");
                self.mcp_form.command = TextEdit::new("python3");
                self.mcp_form.args = TextEdit::new("tests/mock_mcp.py");
                self.mcp_form.env = TextEdit::new("");
                self.mcp_form.cwd = TextEdit::new("");
            }
        }
        self.mcp_form.open = true;
    }

    pub fn reload_mcp_from_disk(&mut self) {
        self.mcp = mcp::load_mcp(&mcp_path(&self.app_dir));
        mcp::apply_test_summaries(&mut self.mcp, &self.mcp_test_cache);
        self.mcp_skills_sig = Some(mcp_skills_signature(&self.app_dir));
    }

    pub fn persist_mcp(&mut self) {
        if let Err(e) = mcp::save_mcp(&mcp_path(&self.app_dir), &self.mcp) {
            self.set_toast(format!("保存 mcp.json 失败: {e}"));
        }
        self.persist_mcp_test_cache();
        // Our own write must not look like an external change on the next focus.
        self.mcp_skills_sig = Some(mcp_skills_signature(&self.app_dir));
    }

    /// Write the test-result cache, pruning entries whose server was deleted. Cache IO failures
    /// never surface as a toast: the cache is an optimization and a broken/absent file must not
    /// affect the app.
    fn persist_mcp_test_cache(&mut self) {
        self.mcp_test_cache.retain(|name, _| self.mcp.iter().any(|s| &s.name == name));
        let _ = mcp::save_mcp_state(&mcp_state_path(&self.app_dir), &self.mcp_test_cache);
    }

    /// Forget cached results for servers whose status was reset by a config edit or import.
    fn drop_reset_mcp_cache(&mut self) {
        let reset: Vec<String> = self
            .mcp
            .iter()
            .filter(|s| s.status == McpStatus::Untested)
            .map(|s| s.name.clone())
            .collect();
        for name in reset {
            self.mcp_test_cache.remove(&name);
        }
    }

    /// Save the edit dialog. Creating never overwrites an existing entry: a taken name gets a
    /// `-2`, `-3` … suffix. Editing keeps the original name as identity, and refuses to steal
    /// another server's name.
    pub fn add_or_update_mcp_from_form(&mut self) {
        let name = self.mcp_form.name.text.trim().to_string();
        let command = self.mcp_form.command.text.trim().to_string();
        if name.is_empty() || command.is_empty() {
            self.set_toast("请填写 name 和 command");
            return;
        }
        let args = mcp::parse_args_field(&self.mcp_form.args.text);
        let env = mcp::parse_env_field(&self.mcp_form.env.text);
        let cwd = Some(self.mcp_form.cwd.text.trim().to_string()).filter(|c| !c.is_empty());
        let saved = match self.mcp_form.editing.clone() {
            Some(original) => {
                let target = if name == original {
                    original.clone()
                } else if self.mcp.iter().any(|s| s.name == name) {
                    self.set_toast(format!("名称已存在: {name}"));
                    return;
                } else {
                    name.clone()
                };
                if let Some(existing) = self.mcp.iter_mut().find(|s| s.name == original) {
                    existing.name = target.clone();
                    existing.command = command;
                    existing.args = args;
                    existing.env = env;
                    existing.cwd = cwd;
                    existing.status = McpStatus::Untested;
                    existing.last_ms = None;
                }
                target
            }
            None => {
                let unique = mcp::unique_server_name(&self.mcp, &name);
                let server = McpServer::new(unique.clone(), command, args, env)
                    .with_cwd(cwd.clone().unwrap_or_default());
                self.mcp.push(server);
                unique
            }
        };
        self.mcp.sort_by(|a, b| a.name.cmp(&b.name));
        self.drop_reset_mcp_cache();
        self.persist_mcp();
        self.mcp_form.open = false;
        self.mcp_form.editing = None;
        self.set_toast(format!("已保存 MCP server: {saved}"));
    }

    pub fn delete_mcp(&mut self, name: &str) {
        self.mcp.retain(|s| s.name != name);
        self.persist_mcp();
        self.set_toast(format!("已删除 MCP server: {name}"));
    }

    pub fn open_mcp_import(&mut self) {
        self.mcp_import_text = TextEdit::new("");
        self.mcp_import_open = true;
    }

    /// Parse the pasted JSON and merge it into mcp.json (same-name servers are updated in place).
    pub fn apply_mcp_import(&mut self) {
        let text = self.mcp_import_text.text.clone();
        match mcp::parse_import_json(&text) {
            Ok(incoming) => {
                let (added, updated) = mcp::merge_servers(&mut self.mcp, incoming);
                self.drop_reset_mcp_cache();
                self.persist_mcp();
                self.mcp_import_open = false;
                self.set_toast(format!("已导入 MCP server：新增 {added} 个，更新 {updated} 个"));
            }
            Err(e) => self.set_toast(format!("导入失败: {e}")),
        }
    }

    /// Start one connection test. Ignored while the same server is already being tested.
    fn start_mcp_test(&mut self, index: usize) {
        let Some(server) = self.mcp.get(index).cloned() else { return };
        if server.status.is_testing() {
            return;
        }
        if let Some(s) = self.mcp.get_mut(index) {
            s.status = McpStatus::Testing;
        }
        let slot: McpTask = Arc::new(Mutex::new(None));
        let slot2 = Arc::clone(&slot);
        let name = server.name.clone();
        std::thread::spawn(move || {
            let outcome = mcp::run_test(&name, &server);
            if let Ok(mut s) = slot2.lock() {
                *s = Some(outcome);
            }
        });
        self.mcp_tasks.push(slot);
    }

    pub fn test_mcp(&mut self, name: &str) {
        let Some(index) = self.mcp.iter().position(|s| s.name == name) else { return };
        if self.mcp[index].status.is_testing() {
            self.set_toast(format!("{name} 正在测试中…"));
            return;
        }
        self.start_mcp_test(index);
    }

    /// Test every server that is not already being tested, in parallel.
    pub fn test_all_mcp(&mut self) {
        let targets: Vec<usize> = self
            .mcp
            .iter()
            .enumerate()
            .filter(|(_, s)| !s.status.is_testing())
            .map(|(i, _)| i)
            .collect();
        if targets.is_empty() {
            self.set_toast("没有可测试的 MCP server");
            return;
        }
        let n = targets.len();
        for index in targets {
            self.start_mcp_test(index);
        }
        self.set_toast(format!("正在测试 {n} 个 MCP server…"));
    }

    /// Apply finished connection tests. Returns `true` when any server changed.
    pub fn drain_mcp_tasks(&mut self) -> bool {
        let mut changed = false;
        let mut pending: Vec<McpTask> = Vec::new();
        for slot in std::mem::take(&mut self.mcp_tasks) {
            let taken = slot.lock().ok().and_then(|mut g| g.take());
            match taken {
                Some(outcome) => {
                    let name = outcome.name;
                    let elapsed_ms = outcome.elapsed_ms;
                    let status = match outcome.result {
                        Ok(tools) => McpStatus::Connected(tools),
                        Err(e) => McpStatus::Error(e),
                    };
                    if let Some(srv) = self.mcp.iter_mut().find(|x| x.name == name) {
                        srv.status = status;
                        srv.last_ms = Some(elapsed_ms);
                        let summary = mcp::summary_from_status(&srv.status, elapsed_ms);
                        self.mcp_test_cache.insert(name, summary);
                        changed = true;
                    }
                }
                None => pending.push(slot),
            }
        }
        self.mcp_tasks = pending;
        if changed {
            self.persist_mcp_test_cache();
        }
        changed
    }

    pub fn start_update_check(&mut self, manual: bool) {
        if self.update.checking {
            return;
        }
        let url = self.config.update.url.trim().to_string();
        if url.is_empty() {
            if manual {
                self.set_toast("未配置更新源（设置 → 关于 → 更新源 URL）");
            }
            return;
        }
        self.update.checking = true;
        self.update.manual = manual;
        self.update.error = None;
        if manual {
            self.update.last_note = Some("正在检查更新…".into());
        }
        let ignored = crate::update::load_pointer(&self.app_dir).ignored;
        self.update.task = Some(crate::update::spawn_check(
            self.app_dir.clone(),
            url,
            APP_VERSION.to_string(),
            ignored,
        ));
    }

    /// Apply a finished background check/download event (called from `app::poll`).
    pub fn apply_update_event(&mut self, ev: crate::update::UpdateEvent) {
        self.update.checking = false;
        self.update.task = None;
        self.update.last_check = Some(chrono::Local::now().format("%Y-%m-%d %H:%M").to_string());
        let manual = self.update.manual;
        match ev {
            crate::update::UpdateEvent::UpToDate { version } => {
                let ignored = crate::update::load_pointer(&self.app_dir)
                    .ignored
                    .map(|v| crate::update::normalize_version(&v))
                    == Some(version.clone());
                self.update.available = None;
                self.update.ready = None;
                self.update.error = None;
                self.update.last_note = Some(if ignored {
                    format!("已忽略版本 {version}")
                } else {
                    format!("已是最新版本 {version}")
                });
                if manual {
                    if let Some(n) = self.update.last_note.clone() {
                        self.set_toast(n);
                    }
                }
            }
            crate::update::UpdateEvent::Ready { release, path } => {
                let ver = release.version.clone();
                self.update.error = None;
                self.update.last_note = Some(format!("新版本 {ver} 已下载，点「重启更新」生效"));
                self.update.available = Some(release);
                self.update.ready = Some(ReadyUpdate { version: ver.clone(), path });
                self.set_toast(format!("新版本 {ver} 已就绪，点击「重启更新」"));
            }
            crate::update::UpdateEvent::Error(e) => {
                self.update.error = Some(e.clone());
                self.update.last_note = None;
                if manual {
                    self.set_toast(format!("更新检查失败: {}", crate::ai::truncate_chars(&e, 120)));
                }
            }
        }
        self.update.manual = false;
    }

    /// Spawn the selected installed version (or the just-downloaded one) and exit this process.
    pub fn restart_into_version(&mut self, version: &str) {
        let ver = crate::update::normalize_version(version);
        let path = self
            .update
            .ready
            .as_ref()
            .filter(|r| crate::update::normalize_version(&r.version) == ver)
            .map(|r| r.path.clone())
            .unwrap_or_else(|| crate::update::version_path(&self.app_dir, &ver));
        if !path.is_file() {
            self.set_toast(format!("找不到已下载的版本 {ver}"));
            return;
        }
        let mut p = crate::update::load_pointer(&self.app_dir);
        let current_is_ver = p
            .current
            .as_deref()
            .map(crate::update::normalize_version)
            .as_deref()
            == Some(ver.as_str());
        if !current_is_ver {
            if let Some(cur) = p.current.clone() {
                let cur = crate::update::normalize_version(&cur);
                if cur != ver {
                    p.previous = Some(cur);
                }
            } else {
                p.previous = Some(APP_VERSION.to_string());
            }
            p.current = Some(ver.clone());
            let _ = crate::update::save_pointer(&self.app_dir, &p);
        }
        self.save_all_tabs();
        let mut cmd = std::process::Command::new(&path);
        if let Some(v) = &self.vault {
            cmd.arg("--vault").arg(&v.root);
        }
        cmd.env("RUNENOTE_APP_DIR", &self.app_dir);
        match cmd.spawn() {
            Ok(_) => std::process::exit(0),
            Err(e) => self.set_toast(format!("启动新版本失败: {e}")),
        }
    }

    pub fn ignore_available_version(&mut self) {
        let Some(av) = self.update.available.clone() else { return };
        let ver = crate::update::normalize_version(&av.version);
        let mut p = crate::update::load_pointer(&self.app_dir);
        p.ignored = Some(ver.clone());
        let _ = crate::update::save_pointer(&self.app_dir, &p);
        self.update.available = None;
        self.update.ready = None;
        self.update.last_note = Some(format!("已忽略版本 {ver}"));
        self.set_toast(format!("已忽略版本 {ver}"));
    }

    pub fn start_sync(&mut self) {
        if self.sync.running {
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        self.sync.running = true;
        self.sync.progress = Arc::new(sync::SyncProgress::default());
        self.sync.progress.start();
        let progress = Arc::clone(&self.sync.progress);
        self.sync.slot = Some(sync::spawn_sync(
            root,
            self.config.sync.clone(),
            sync_state_path(&self.app_dir),
            progress,
        ));
    }

    /// Interval auto-sync (#56): start a run when `sync.interval_minutes` has elapsed since
    /// the last attempt. Never overlaps a running sync, and a failed run is retried only
    /// after the next full interval (no per-frame retry spam). Driven by [`Self::notify_tick`]
    /// because that is the hook `app::poll` calls on every frame.
    pub fn auto_sync_tick(&mut self, now: i64) -> bool {
        let interval = self.config.sync.interval_minutes;
        if interval == 0
            || !self.config.sync.enabled
            || !self.config.sync.configured()
            || self.vault.is_none()
        {
            return false;
        }
        let last = match (self.sync.last_sync_at, self.sync.last_auto_try) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if !sync::auto_sync_due(now, last, interval, self.sync.running) {
            return false;
        }
        self.sync.last_auto_try = Some(now);
        self.start_sync();
        true
    }

    /// Ask the running sync to stop after the current file (safe: no half-written note).
    pub fn cancel_sync(&mut self) {
        if self.sync.running {
            self.sync.progress.cancel();
            self.set_toast("正在取消同步…");
        }
    }

    pub fn finish_sync_ui(&mut self, report: &SyncReport) {
        self.sync.running = false;
        let now = sync::now_secs();
        if report.errors.is_empty() {
            self.sync.record_success(now);
        } else {
            let err = report.errors.first().map(String::as_str).unwrap_or("同步失败");
            self.sync.record_failure(now, err);
        }
        self.sync.last_summary = report.summary();
        self.sync.last_sync_display = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.sync.status_short =
            self.sync.failure_chip().unwrap_or_else(|| report.status_short());
        self.sync.last_sync_at = Some(now);
        self.sync.last_duration_ms = report.duration_ms;
        self.sync.last_uploaded_bytes = report.uploaded_bytes;
        self.sync.last_downloaded_bytes = report.downloaded_bytes;
        self.sync.push_log(format!(
            "{} · {} · 已处理 {}",
            self.sync.last_sync_display,
            report.summary(),
            report.progress_label()
        ));
        self.set_toast(report.summary());
        self.manifest = sync::load_manifest(&sync_state_path(&self.app_dir));
    }

    /// Land a hard sync error (spawn/transport) in the same state the report path uses, so
    /// the status chip, its tooltip and the settings banner agree.
    pub fn finish_sync_error_ui(&mut self, error: &str) {
        self.sync.running = false;
        let now = sync::now_secs();
        self.sync.last_summary = format!("同步失败: {error}");
        self.sync.last_sync_display = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
        self.sync.record_failure(now, error);
        self.sync.status_short = self.sync.failure_chip().unwrap_or_else(|| "云: 失败".into());
        self.sync.last_sync_at = Some(now);
        self.sync.push_log(format!(
            "{} · 同步失败: {}",
            self.sync.last_sync_display,
            crate::sync::truncate_error(error, 160)
        ));
        self.set_toast(format!("同步失败: {error}"));
    }

    pub fn send_telegram_text(&mut self, text: String) {
        // `RUNENOTE_TG_BOT_TOKEN` (non-empty) wins over config; the token is never logged.
        let cfg = self.config.notify.with_effective_token();
        if cfg.bot_token.trim().is_empty() || cfg.chat_id.trim().is_empty() {
            self.notify_result = Some("失败: Telegram 未配置 token 或 chat id".into());
            self.set_toast("Telegram 未配置 token 或 chat id");
            return;
        }
        self.spawn_telegram_send(cfg, text);
        self.set_toast("正在发送到 Telegram…");
    }

    /// Send on a background thread; the result lands in `notify_slot` for `app::poll`.
    fn spawn_telegram_send(&mut self, cfg: NotifyConfig, text: String) {
        let slot = Arc::clone(&self.notify_slot);
        std::thread::spawn(move || {
            let res = crate::notify::send_with_config(&cfg, &text);
            if let Ok(mut s) = slot.lock() {
                *s = Some(res);
            }
        });
    }

    /// Settings "send test message": `getMe` first so the message names the bot.
    pub fn send_telegram_test(&mut self) {
        let cfg = self.config.notify.with_effective_token();
        let slot = Arc::clone(&self.notify_slot);
        std::thread::spawn(move || {
            let res = crate::notify::send_test(&cfg).map(|_| ());
            if let Ok(mut s) = slot.lock() {
                *s = Some(res);
            }
        });
        self.set_toast("正在发送测试消息…");
    }

    pub fn send_note_rel_to_telegram(&mut self, rel: &str) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        match vault::read_note(&root, rel) {
            Ok(content) => {
                if content.trim().is_empty() {
                    self.set_toast("笔记内容为空");
                } else {
                    self.send_telegram_text(content);
                }
            }
            Err(e) => self.set_toast(format!("读取笔记失败: {e}")),
        }
    }

    pub fn send_current_note_to_telegram(&mut self) {
        let Some((title, rel, body)) = self
            .active_tab()
            .map(|t| (t.title.clone(), t.note_path.clone(), t.draft.clone()))
        else {
            self.set_toast("当前没有笔记内容");
            return;
        };
        if body.trim().is_empty() {
            self.set_toast("当前没有笔记内容");
            return;
        }
        // #58: title / path / counts header; the body keeps the normal Telegram splitter.
        let msg = crate::notify::note_message(&title, &rel, &body);
        self.send_telegram_text(msg);
    }

    pub fn notify_event(&mut self, event: crate::notify::NotifyEvent, text: String) {
        let cfg = self.config.notify.with_effective_token();
        if !crate::notify::should_notify(&cfg, event) {
            return;
        }
        // The first event goes out at once; further events inside the 60 s window are merged
        // into one message that `notify_tick` flushes when the window closes.
        if let Some(msg) = self.notify_batch.push(sync::now_secs(), text) {
            self.spawn_telegram_send(cfg, msg);
        }
    }

    /// Flush a merged notification once the merge window closed (called from `app::poll`).
    /// Also drives the interval auto-sync: this is the per-frame tick hook poll already calls.
    pub fn notify_tick(&mut self, now: i64) -> bool {
        let changed = self.auto_sync_tick(now);
        if !self.notify_batch.has_pending() {
            return changed;
        }
        let Some(text) = self.notify_batch.flush_due(now) else { return changed };
        let cfg = self.config.notify.with_effective_token();
        if cfg.ready() {
            self.spawn_telegram_send(cfg, text);
        }
        true
    }

    pub fn send_ai(&mut self, prompt: String) {
        // P1: an ordinary custom question also carries the locally retrieved notes, unless
        // the user turned that off. No hits (or no vault) keeps the old behaviour exactly.
        let related = self.auto_related_for(&prompt);
        self.send_ai_inner(prompt, false, related);
    }

    /// How long an auto-attach lookup is reused for an unchanged question, retrieval
    /// settings and vault generation. Short enough that an edit is picked up quickly (a
    /// save also drops its body-cache entry), long enough that re-asking or retrying the
    /// same question does not re-validate the whole vault.
    const AUTO_ATTACH_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(30);

    /// Related notes for an ordinary question when `ai_search.auto_attach` is on. The
    /// lookup is memoized: an identical signature within [`Self::AUTO_ATTACH_CACHE_TTL`]
    /// on the same vault generation is served from [`AiState::auto_cache`] without
    /// touching the vault, while a different question/setting or any rescan/switch misses.
    /// Logs only metadata (query, hit/note counts, rels, snippet chars, truncation, elapsed
    /// ms, cached) and returns `None` on zero hits so the request proceeds unchanged.
    fn auto_related_for(&mut self, prompt: &str) -> Option<crate::ai::RelatedNotes> {
        if !self.config.ai_search.auto_attach {
            return None;
        }
        let query = prompt.trim();
        if query.is_empty() || self.vault.is_none() {
            return None;
        }
        let sig = self.auto_attach_signature(query);
        if let Some(c) = &self.ai.auto_cache {
            if c.sig == sig
                && c.vault_generation == self.vault_generation
                && c.at.elapsed() < Self::AUTO_ATTACH_CACHE_TTL
            {
                let (hits, cached) = (c.hits, c.related.clone());
                self.log_auto_attach(query, &cached, hits, 0, true);
                return cached;
            }
        }
        let started = std::time::Instant::now();
        let (bundle, hits) = self.related_notes_for(query);
        let search_ms = started.elapsed().as_millis();
        let related = (!bundle.notes.is_empty()).then_some(bundle);
        self.ai.auto_cache = Some(AutoAttachCache {
            sig,
            vault_generation: self.vault_generation,
            at: std::time::Instant::now(),
            hits,
            related: related.clone(),
        });
        self.log_auto_attach(query, &related, hits, search_ms, false);
        related
    }

    /// Identity of one auto-attach lookup: the question plus every input that can change
    /// its result (scope, budgets, hit cap, current-note inclusion and which note is open).
    /// The vault generation is compared separately.
    fn auto_attach_signature(&self, query: &str) -> String {
        let cfg = &self.config.ai_search;
        format!(
            "{query:?}|{:?}|{}|{}|{}|{}|{}|{}",
            cfg.scope,
            cfg.effective_top_k(),
            cfg.effective_snippet_chars(),
            cfg.effective_total_chars(),
            self.config.search.effective_max_hits(),
            self.ai.search_include_current,
            self.active_note_rel().unwrap_or_default(),
        )
    }

    /// Metadata-only log for an auto-attach lookup (never note text or keys).
    fn log_auto_attach(
        &self,
        query: &str,
        related: &Option<crate::ai::RelatedNotes>,
        hits: usize,
        search_ms: u128,
        cached: bool,
    ) {
        let notes = related.as_ref().map(|b| b.notes.as_slice()).unwrap_or(&[]);
        let snippet_chars: usize = notes.iter().map(|n| n.snippet.chars().count()).sum();
        let rels: Vec<&str> = notes.iter().take(20).map(|n| n.rel.as_str()).collect();
        let truncated = related.as_ref().is_some_and(|b| b.truncated);
        crate::log::log_line(
            &self.app_dir,
            &format!(
                "自动附相关笔记: query={:?} scope={} hits={} notes={} rels=[{}] snippet_chars={} truncated={} search_ms={} cached={}",
                crate::ai::truncate_chars(query, 80),
                self.config.ai_search.scope.label(),
                hits,
                notes.len(),
                rels.join(", "),
                snippet_chars,
                truncated,
                search_ms,
                cached
            ),
        );
    }

    /// Like [`Self::send_ai`], but always attaches the active note and goes through the
    /// pre-send confirmation. Used by 「检查当前笔记」, which must see the note even when
    /// 附加当前笔记 is off. Kept as a public entry point for the UI.
    #[allow(dead_code)]
    pub fn send_ai_with_note(&mut self, prompt: String) {
        let (target_rel, target_title) = self
            .active_tab()
            .map(|t| (t.note_path.clone(), t.title.clone()))
            .unwrap_or_default();
        let chars = prompt.chars().count();
        self.request_ai(AiRequest {
            kind: crate::ai_confirm::PendingKind::Ask,
            prompt,
            target_rel,
            target_title,
            scope: crate::ai_confirm::PendingScope::CurrentNote,
            char_count: chars,
            selection_len: None,
            selection_preview: None,
            related_query: None,
            include_note: true,
            meta: PendingAiMeta { force_note: true, ..Default::default() },
        });
    }

    /// AI panel 「查笔记」: search the vault for the keyword in the input box and ask the AI to
    /// answer from the top related notes (read-only — nothing is written to any note). An
    /// empty keyword only toasts, and zero hits never reach the AI at all.
    pub fn send_ai_search_notes(&mut self) {
        if self.ai.streaming {
            return;
        }
        let query = self.ai.input.text.trim().to_string();
        if query.is_empty() {
            self.set_toast("请输入关键词");
            return;
        }
        if self.vault.is_none() {
            self.set_toast("没有打开的笔记库");
            return;
        }
        let started = std::time::Instant::now();
        let (bundle, hits) = self.related_notes_for(&query);
        let search_ms = started.elapsed().as_millis();
        let snippet_chars: usize = bundle.notes.iter().map(|n| n.snippet.chars().count()).sum();
        // 只记检索元数据：关键词、命中/片段字符数与耗时，绝不写笔记正文或 API Key。
        crate::log::log_line(
            &self.app_dir,
            &format!(
                "查笔记: query={:?} scope={} top_k={} snippet_limit={} total_limit={} hits={} notes={} snippet_chars={} truncated={} search_ms={}",
                crate::ai::truncate_chars(&query, 80),
                self.config.ai_search.scope.label(),
                self.config.ai_search.effective_top_k(),
                self.config.ai_search.effective_snippet_chars(),
                self.config.ai_search.effective_total_chars(),
                hits,
                bundle.notes.len(),
                snippet_chars,
                bundle.truncated,
                search_ms
            ),
        );
        if bundle.notes.is_empty() {
            self.set_toast("库里没找到相关笔记，试试换关键词");
            return;
        }
        self.ai.input = TextEdit::new("");
        let prompt = crate::ai::search_notes_prompt(&query);
        self.send_ai_inner(prompt, false, Some(bundle));
    }

    /// Direct send used by the manual input box and 「查笔记」: no pre-send confirmation,
    /// because the user already typed (or explicitly asked for) that text.
    fn send_ai_inner(
        &mut self,
        prompt: String,
        force_note: bool,
        related: Option<crate::ai::RelatedNotes>,
    ) {
        self.send_ai_request(
            prompt,
            PendingAiMeta { related, force_note, images: Vec::new(), ..Default::default() },
        );
    }

    /// AI panel 「检查当前笔记」: run the `check-note` rules on the active note and send
    /// their kind + hints to the AI as a check/complete prompt. The note is always
    /// attached so the AI can actually fill the gaps. Goes through the pre-send
    /// confirmation when `ai.confirm_before_send` is on.
    pub fn send_ai_check_note(&mut self) {
        self.stage_ai_check_note();
    }

    pub fn stop_ai(&mut self) {
        if let Some(task) = &self.ai.task {
            crate::ai::stop_task(task);
        }
    }
}

// ---------------------------------------------------------------------------
// v0.4.0 double confirmation: pre-send draft + apply-before-write diff
// ---------------------------------------------------------------------------
//
// The Wave 2b UI lanes render these structures and call the confirms; every side
// effect lives here, so dropping a draft or a preview is guaranteed to send nothing
// and write nothing. Until the UI is wired up the entry points below have no caller
// outside tests, hence the `allow(dead_code)` on this block.
#[allow(dead_code)]
impl AppState {
    // --- v0.4.0 pre-send confirmation ----------------------------------------

    /// Whether AI actions must be staged for confirmation before any request.
    pub fn ai_confirm_before_send(&self) -> bool {
        self.config.ai.confirm_before_send
    }

    /// The staged pre-send action, if any. The UI renders
    /// [`crate::ai_confirm::PendingAction::summary_lines`] from it.
    pub fn pending_ai(&self) -> Option<&PendingAi> {
        self.ai_pending.as_ref()
    }

    /// One-string summary of the staged request (no key ever appears).
    pub fn pending_ai_summary(&self) -> Option<String> {
        self.ai_pending.as_ref().map(|p| p.action.summary_text())
    }

    /// The active editor's selection as ordered byte offsets, when it is non-empty.
    pub fn editor_selection_range(&self) -> Option<(usize, usize)> {
        if self.editor.anchor == self.editor.focus {
            return None;
        }
        let (start, end) = if self.editor.anchor <= self.editor.focus {
            (self.editor.anchor, self.editor.focus)
        } else {
            (self.editor.focus, self.editor.anchor)
        };
        let len = self.editor.text.len();
        let (start, end) = (start.min(len), end.min(len));
        (start < end).then_some((start, end))
    }

    /// The text an AI text action reads: the selection when there is one, else the
    /// whole active note. `None` when there is no note text to work with.
    fn ai_action_source(&self) -> Option<(String, crate::ai_confirm::PendingScope, Option<String>)> {
        let idx = self.active_tab?;
        let tab = self.tabs.get(idx)?;
        // While editing, the live buffer is a frame ahead of the tab draft.
        let editing = Some(tab.id) == self.editor_tab && tab.mode == EditorMode::Edit;
        if editing {
            if let Some((start, end)) = self.editor_selection_range() {
                if let Some(selected) = self.editor.text.get(start..end) {
                    if !selected.trim().is_empty() {
                        return Some((
                            selected.to_string(),
                            crate::ai_confirm::PendingScope::Selection { start, end },
                            Some(crate::ai::truncate_chars(selected, 60).to_string()),
                        ));
                    }
                }
            }
        }
        let body = if editing { self.editor.text.clone() } else { tab.draft.clone() };
        if body.trim().is_empty() {
            return None;
        }
        Some((body, crate::ai_confirm::PendingScope::CurrentNote, None))
    }

    /// Shared entry for an AI text action (改写 / 总结 / 翻译) over the selection or the
    /// whole note.
    fn ai_text_action(&mut self, kind: crate::ai_confirm::PendingKind, build: fn(&str) -> String) -> bool {
        let Some(idx) = self.active_tab else {
            self.set_toast("没有打开的笔记");
            return false;
        };
        let rel = self.tabs[idx].note_path.clone();
        let title = self.tabs[idx].title.clone();
        let Some((text, scope, selection_preview)) = self.ai_action_source() else {
            self.set_toast("当前笔记为空，没有可处理的文本");
            return false;
        };
        let chars = text.chars().count();
        let prompt = build(&text);
        let selection_len = match scope {
            crate::ai_confirm::PendingScope::Selection { .. } => Some(chars),
            _ => None,
        };
        let include_note = self.ai.include_note;
        self.request_ai(AiRequest {
            kind,
            prompt,
            target_rel: rel,
            target_title: title,
            scope,
            char_count: chars,
            selection_len,
            selection_preview,
            related_query: None,
            include_note,
            meta: PendingAiMeta::default(),
        })
    }

    /// 「改写」: stage (or send) a rewrite of the selection, or of the whole note.
    pub fn stage_ai_rewrite(&mut self) -> bool {
        self.ai_text_action(crate::ai_confirm::PendingKind::Rewrite, crate::ai::rewrite_prompt)
    }

    /// 「总结」: stage (or send) a bullet summary of the selection or the whole note.
    pub fn stage_ai_summarize(&mut self) -> bool {
        self.ai_text_action(crate::ai_confirm::PendingKind::Summarize, crate::ai::summarize_prompt)
    }

    /// 「翻译」: stage (or send) a translate request for the selection or the whole note.
    pub fn stage_ai_translate(&mut self) -> bool {
        self.ai_text_action(crate::ai_confirm::PendingKind::Translate, crate::ai::translate_prompt)
    }

    /// 「检查笔记」: run the `check-note` rules on the active note and stage (or send)
    /// their kind + hints. The note is always attached so the AI can fill the gaps.
    pub fn stage_ai_check_note(&mut self) -> bool {
        let Some(idx) = self.active_tab else {
            self.set_toast("没有打开的笔记");
            return false;
        };
        let (rel, title, content) = {
            let tab = &self.tabs[idx];
            let editing = Some(tab.id) == self.editor_tab && tab.mode == EditorMode::Edit;
            let content = if editing {
                format!("{}{}", tab.frontmatter, self.editor.text)
            } else {
                tab.full_text()
            };
            (tab.note_path.clone(), tab.title.clone(), content)
        };
        let checked = crate::check::check_text(&rel, &content);
        let hints: Vec<String> = checked
            .hints
            .iter()
            .map(|hint| format!("{} [{}]", hint.message, hint.rule))
            .collect();
        let prompt = crate::ai::check_note_prompt(&checked.kind, &hints);
        let chars = content.chars().count();
        self.request_ai(AiRequest {
            kind: crate::ai_confirm::PendingKind::CheckNote,
            prompt,
            target_rel: rel,
            target_title: title,
            scope: crate::ai_confirm::PendingScope::CurrentNote,
            char_count: chars,
            selection_len: None,
            selection_preview: None,
            related_query: None,
            include_note: true,
            meta: PendingAiMeta { force_note: true, ..Default::default() },
        })
    }

    /// 「让 AI 看这张图」: stage (or send) a vision request for a vault image. The image
    /// bytes are only read when the request is actually sent.
    pub fn ask_ai_view_image(&mut self, image_rel: &str) -> bool {
        let rel = image_rel.trim();
        if rel.is_empty() {
            self.set_toast("请先选择一张图片");
            return false;
        }
        let vision = self.config.ai.role(crate::ai_config::AiRole::Vision);
        if !vision.is_enabled() {
            let why = vision.disabled_reason().map(|r| r.message().to_string()).unwrap_or_default();
            let msg = format!("vision {why}：不会发送请求");
            self.ui_log(&format!("vision 请求未发送: {msg}"));
            self.set_toast(msg);
            return false;
        }
        let (target_rel, target_title) = self
            .active_tab()
            .map(|t| (t.note_path.clone(), t.title.clone()))
            .unwrap_or_default();
        let prompt = format!("请看这张图片并描述内容；如果图中有文字，请一并提取：{rel}");
        let chars = prompt.chars().count();
        self.request_ai(AiRequest {
            kind: crate::ai_confirm::PendingKind::ViewImage,
            prompt,
            target_rel,
            target_title,
            scope: crate::ai_confirm::PendingScope::None,
            char_count: chars,
            selection_len: None,
            selection_preview: None,
            related_query: None,
            include_note: false,
            meta: PendingAiMeta { images: vec![rel.to_string()], ..Default::default() },
        })
    }

    /// 「发送」: send the staged request (exactly one request, no re-staging).
    pub fn confirm_pending_ai(&mut self) -> bool {
        let Some(pending) = self.ai_pending.take() else {
            self.set_toast("没有待发送的 AI 动作");
            return false;
        };
        self.send_ai_request(pending.action.prompt.clone(), pending.meta)
    }

    /// 「本次不发送」/ 取消: drop the staged request. Zero side effects — no request, no
    /// message, no file change.
    pub fn cancel_pending_ai(&mut self) {
        self.ai_pending = None;
    }

    /// Stage for confirmation or send right away, depending on `ai.confirm_before_send`.
    fn request_ai(&mut self, req: AiRequest) -> bool {
        let prompt = req.prompt.trim().to_string();
        if prompt.is_empty() {
            self.set_toast("没有可发送的内容");
            return false;
        }
        if self.ai.streaming {
            self.set_toast("AI 正在回复中…");
            return false;
        }
        let meta = PendingAiMeta {
            related: req.meta.related,
            force_note: req.meta.force_note,
            images: req.meta.images,
            cross: req.meta.cross,
        };
        if !self.config.ai.confirm_before_send {
            return self.send_ai_request(prompt, meta);
        }
        let vision = !meta.images.is_empty();
        let role_kind = if vision {
            crate::ai_config::AiRole::Vision
        } else {
            crate::ai_config::AiRole::Chat
        };
        let resolved = self.config.ai.role(role_kind);
        let kind_label = req.kind.label().to_string();
        let action = crate::ai_confirm::PendingAction {
            kind: req.kind,
            target_rel: req.target_rel,
            target_title: req.target_title,
            scope: req.scope,
            char_count: req.char_count,
            role: role_kind.as_str().to_string(),
            model: resolved.model().to_string(),
            base_url_host: crate::ai_confirm::sanitize_base_url(resolved.base_url()),
            include_note: req.include_note || meta.force_note,
            prompt,
            selection_len: req.selection_len,
            selection_preview: req.selection_preview,
            related_query: req.related_query,
        };
        if let Err(e) = action.validate() {
            self.set_toast(e);
            return false;
        }
        self.ai_pending = Some(PendingAi { action, meta });
        self.set_toast(format!("AI {kind_label} 待确认：点「发送」才会发出请求"));
        true
    }

    /// The one place that sends an AI request. Resolves the role (chat or vision) from
    /// `config.ai` inheritance so a disabled slot never reaches the network.
    fn send_ai_request(&mut self, prompt: String, meta: PendingAiMeta) -> bool {
        let prompt = prompt.trim().to_string();
        if prompt.is_empty() || self.ai.streaming {
            return false;
        }
        let vision = !meta.images.is_empty();
        let role_kind = if vision {
            crate::ai_config::AiRole::Vision
        } else {
            crate::ai_config::AiRole::Chat
        };
        let resolved = self.config.ai.role(role_kind);
        if !resolved.is_enabled() {
            let why = resolved.disabled_reason().map(|r| r.message().to_string()).unwrap_or_default();
            let msg = format!("{} 模型未配置（{why}），未发送请求", role_kind.label());
            self.ui_log(&format!("AI 请求未发送: role={} reason={}", role_kind.as_str(), why));
            self.ai.last_error = Some(msg.clone());
            self.ai.messages.push(AiMessage::error(msg.clone()));
            self.notify_event(crate::notify::NotifyEvent::AiError, msg);
            self.flush_ai_chat();
            return false;
        }
        // Vision: read the images only now, right before sending.
        let images = if vision {
            let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
                self.set_toast("没有打开的 vault，无法读取图片");
                return false;
            };
            let rels: Vec<&str> = meta.images.iter().map(String::as_str).collect();
            match crate::ai_vision::load_images(&root, &rels) {
                Ok(images) => images,
                Err(e) => {
                    let msg = format!("无法读取图片：{e}");
                    self.ui_log(&format!("vision 图片读取失败: {e}"));
                    self.set_toast(msg);
                    return false;
                }
            }
        } else {
            Vec::new()
        };
        // Expansion state is index-based; drop entries that no longer point at a message.
        self.ai.reasoning_open.retain(|&i| i < self.ai.messages.len());
        self.ai.messages.push(AiMessage::user(prompt.clone()));
        self.ai.last_prompt = Some(prompt.clone());
        // 来源属于这一次提问：先清掉上一轮的，再由 `related` 重新填上（重试同样走这里）。
        self.ai.clear_sources();
        if let Some(r) = &meta.related {
            self.ai.sources = r.notes.clone();
            self.ai.sources_truncated = r.truncated;
            self.ai.sources_query = Some(r.query.clone());
            self.ai.last_related = Some(r.clone());
        }
        let note = if meta.force_note || self.ai.include_note {
            Some(self.active_body())
        } else {
            None
        };
        if note.as_deref().is_some_and(crate::ai::note_truncated) {
            self.set_toast(format!(
                "当前笔记超过 {} 字符，已截断后附加",
                crate::ai::NOTE_CHAR_LIMIT
            ));
        }
        let system = self.ai_system_prompt_with_related(note.as_deref(), meta.related.as_ref());
        let history: Vec<AiMessage> = self.ai.messages[..self.ai.messages.len() - 1].to_vec();
        let mut body = crate::ai::build_request(
            resolved.model(),
            &system,
            &history,
            &prompt,
            self.config.ai.effective_max_tokens(),
            self.config.ai.effective_temperature(),
        );
        if !images.is_empty() {
            // The last user turn carries the images as OpenAI-style content parts; the
            // stored chat message keeps the plain text so history stays readable.
            let parts = crate::ai_vision::content_parts(&prompt, &images);
            if let Ok(value) = serde_json::to_value(&parts) {
                if let Some(messages) = body.get_mut("messages").and_then(|m| m.as_array_mut()) {
                    if let Some(last) = messages.last_mut() {
                        last["content"] = value;
                    }
                }
            }
        }
        let task = crate::ai::spawn_chat(
            resolved.base_url().to_string(),
            resolved.api_key().to_string(),
            body,
        );
        let empty_msg = {
            let task_guard = task.lock().unwrap();
            task_guard.error.is_some() && task_guard.done
        };
        if empty_msg {
            let err = task.lock().unwrap().error.clone().unwrap_or_default();
            self.ai.last_error = Some(err.clone());
            self.ai.messages.push(AiMessage::error(err.clone()));
            self.notify_event(crate::notify::NotifyEvent::AiError, err);
            self.flush_ai_chat();
            return false;
        }
        self.ai.messages.push(AiMessage::assistant(""));
        if let Some(seed) = meta.cross.as_ref() {
            // The answer bubble just pushed is the one the 「预览改写」 button will read.
            self.ai.cross_target = Some(CrossTarget {
                rel: seed.rel.clone(),
                base_sha: seed.base_sha.clone(),
                message_index: self.ai.messages.len() - 1,
            });
        }
        self.ai.streaming = true;
        self.ai.task = Some(task);
        self.ai.last_error = None;
        self.ai.notice = None;
        self.ai.usage = None;
        self.ai.duration_ms = None;
        self.flush_ai_chat();
        true
    }

    // --- v0.4.0 apply-before-write diff confirmation --------------------------

    /// The staged write-back, if any (UI renders `preview.diff_text()` / `summary_line()`).
    pub fn pending_apply(&self) -> Option<&ApplyPreviewState> {
        self.apply_preview.as_ref()
    }

    /// Snapshot of the text a write-back would change: (tab id, rel, original text).
    fn apply_target(&self) -> Option<(u64, String, String)> {
        let idx = self.active_tab?;
        let tab = self.tabs.get(idx)?;
        let editing = Some(tab.id) == self.editor_tab && tab.mode == EditorMode::Edit;
        let text = if editing {
            if let Some(chunk) = self.editor_chunk.as_ref().filter(|c| c.tab_id == tab.id) {
                // Chunked edit: the live editor holds only one slice; build the full note
                // snapshot so diff ranges address the whole draft.
                let start = chunk.start.min(tab.draft.len());
                let end = chunk.end.min(tab.draft.len()).max(start);
                let mut full = String::with_capacity(
                    tab.draft.len().saturating_sub(end - start) + self.editor.text.len(),
                );
                full.push_str(&tab.draft[..start]);
                full.push_str(&self.editor.text);
                full.push_str(&tab.draft[end..]);
                full
            } else {
                self.editor.text.clone()
            }
        } else {
            tab.draft.clone()
        };
        Some((tab.id, tab.note_path.clone(), text))
    }

    fn store_apply_preview(
        &mut self,
        preview: Result<crate::ai_confirm::ApplyPreview, String>,
        tab_id: u64,
        rel: &str,
        message_index: Option<usize>,
    ) -> bool {
        match preview {
            Ok(preview) => {
                self.set_toast(format!("已生成 diff 预览：{}", preview.summary_line()));
                self.apply_preview =
                    Some(ApplyPreviewState { preview, tab_id, rel: rel.to_string(), message_index });
                true
            }
            Err(e) => {
                self.set_toast(e);
                false
            }
        }
    }

    /// 「追加到笔记」: build the diff preview for appending AI reply `index`. Nothing is
    /// written — the caller must call [`Self::confirm_apply_preview`].
    pub fn preview_append_ai_message(&mut self, index: usize) -> bool {
        let Some(message) = self.ai.messages.get(index).cloned() else {
            self.set_toast("找不到这条 AI 回答");
            return false;
        };
        if message.role != "assistant" || message.error {
            self.set_toast("只能追加 AI 回答");
            return false;
        }
        let Some((tab_id, rel, original)) = self.apply_target() else {
            self.set_toast("没有打开的笔记，无法追加");
            return false;
        };
        let preview = crate::ai_confirm::ApplyPreview::from_message(
            &original,
            rel.clone(),
            crate::ai_confirm::ApplyKind::AppendToNote,
            &message,
        );
        self.store_apply_preview(preview, tab_id, &rel, Some(index))
    }

    /// 「替换选区」/「追加到末尾」for 改写 / 翻译: build the diff preview that replaces the
    /// half-open byte range `start..end` of the active note with AI reply `index`.
    pub fn preview_replace_ai_message(&mut self, index: usize, start: usize, end: usize) -> bool {
        let Some(message) = self.ai.messages.get(index).cloned() else {
            self.set_toast("找不到这条 AI 回答");
            return false;
        };
        if message.role != "assistant" || message.error {
            self.set_toast("只能应用 AI 回答");
            return false;
        }
        let Some((tab_id, rel, original)) = self.apply_target() else {
            self.set_toast("没有打开的笔记，无法替换选区");
            return false;
        };
        let (start, end) = if start <= end { (start, end) } else { (end, start) };
        let preview = crate::ai_confirm::ApplyPreview::from_message(
            &original,
            rel.clone(),
            crate::ai_confirm::ApplyKind::ReplaceSelection { start, end },
            &message,
        );
        self.store_apply_preview(preview, tab_id, &rel, Some(index))
    }

    /// 「替换选区」: [`Self::preview_replace_ai_message`] using the active editor
    /// selection as the range. Toasts when nothing is selected.
    pub fn preview_replace_selection_ai_message(&mut self, index: usize) -> bool {
        let Some((start, end)) = self.editor_selection_range() else {
            self.set_toast("请先选中要替换的文本");
            return false;
        };
        // Selection offsets are chunk-relative in chunked edit mode; the diff preview
        // addresses the whole note draft.
        let offset = self
            .editor_chunk
            .as_ref()
            .filter(|c| Some(c.tab_id) == self.editor_tab)
            .map(|c| c.start)
            .unwrap_or(0);
        self.preview_replace_ai_message(index, start + offset, end + offset)
    }

    /// 「转为链接」/「插入链接」: replace `start..end` with `[[target]]` through the same
    /// diff confirmation. The target note is never created here.
    pub fn preview_insert_link(&mut self, target: &str, start: usize, end: usize) -> bool {
        let Some((tab_id, rel, original)) = self.apply_target() else {
            self.set_toast("没有打开的笔记，无法插入链接");
            return false;
        };
        let (start, end) = if start <= end { (start, end) } else { (end, start) };
        let preview = crate::ai_confirm::ApplyPreview::new(
            &original,
            rel.clone(),
            crate::ai_confirm::ApplyKind::InsertLink { start, end, target: target.trim().to_string() },
            "",
        );
        self.store_apply_preview(preview, tab_id, &rel, None)
    }

    /// 「应用并保存」: verify the note still matches the preview, then write it through the
    /// normal tab save path (dirty flag, atomic write, link invalidation).
    pub fn confirm_apply_preview(&mut self) -> bool {
        let Some(state) = self.apply_preview.take() else {
            self.set_toast("没有待应用的修改");
            return false;
        };
        let Some(idx) = self.active_tab else {
            self.set_toast("没有打开的笔记，已取消应用");
            return false;
        };
        if self.tabs[idx].id != state.tab_id {
            self.set_toast("笔记已切换，已取消应用（请重新生成预览）");
            return false;
        }
        let editing = Some(state.tab_id) == self.editor_tab && self.tabs[idx].mode == EditorMode::Edit;
        let chunked = editing
            && self
                .editor_chunk
                .as_ref()
                .is_some_and(|c| c.tab_id == state.tab_id);
        let original = if let Some(chunk) = (editing && chunked)
            .then(|| self.editor_chunk.clone())
            .flatten()
        {
            let draft = &self.tabs[idx].draft;
            let start = chunk.start.min(draft.len());
            let end = chunk.end.min(draft.len()).max(start);
            let mut full = String::with_capacity(
                draft.len().saturating_sub(end - start) + self.editor.text.len(),
            );
            full.push_str(&draft[..start]);
            full.push_str(&self.editor.text);
            full.push_str(&draft[end..]);
            full
        } else if editing {
            self.editor.text.clone()
        } else {
            self.tabs[idx].draft.clone()
        };
        let applied = match state.preview.apply_to(&original) {
            Ok(applied) => applied,
            Err(e) => {
                self.set_toast(e);
                return false;
            }
        };
        self.tabs[idx].draft = applied.text;
        self.tabs[idx].dirty = true;
        if editing {
            if chunked {
                // Reload only the current chunk from the new full draft (keep its anchor).
                self.load_editor_for_active();
            } else {
                self.editor.text = self.tabs[idx].draft.clone();
            }
        }
        let title = self.tabs[idx].title.clone();
        let rel = state.rel.clone();
        let has_vault = self.vault.is_some();
        self.invalidate_links();
        if self.save_tab_if_dirty(idx) {
            self.set_toast(format!(
                "已应用到 {title}（{rel}）并保存（+{} / -{} 行）",
                applied.added_lines, applied.removed_lines
            ));
            true
        } else if !has_vault {
            self.set_toast(format!("已应用到 {title}（无 vault，未保存）"));
            true
        } else {
            false
        }
    }

    /// 「取消」: drop the preview. Zero writes — the note file stays byte-identical.
    pub fn cancel_apply_preview(&mut self) {
        if self.apply_preview.take().is_some() {
            self.set_toast("已取消应用，笔记未修改");
        }
    }

    /// 「仅复制」: queue the proposed text for the clipboard without writing the note.
    pub fn copy_apply_preview_text(&mut self) -> bool {
        let Some(state) = self.apply_preview.as_ref() else {
            return false;
        };
        self.clipboard_copy = Some(state.preview.proposed().to_string());
        self.set_toast("已复制预览文本（未写入笔记）");
        true
    }

    // --- P1 cross-note rewrite ------------------------------------------------

    /// Stage (or send) a whole-note rewrite of `rel`, a note picked from the 来源 list.
    /// The request carries the note body in its prompt (so the model sees the *target*, not
    /// the active note) and remembers the disk sha for the later optimistic-lock check.
    pub fn stage_cross_note_rewrite(&mut self, rel: &str) -> bool {
        if self.ai.streaming {
            self.set_toast("AI 正在回复中…");
            return false;
        }
        let rel = rel.trim().to_string();
        if rel.is_empty() {
            self.set_toast("请选择要改写的笔记");
            return false;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的笔记库");
            return false;
        };
        let content = match vault::read_note(&root, &rel) {
            Ok(text) => text,
            Err(e) => {
                self.set_toast(format!("无法读取 {rel}：{e}"));
                return false;
            }
        };
        if content.trim().is_empty() {
            self.set_toast(format!("{rel} 是空笔记，没有可改写的内容"));
            return false;
        }
        let base_sha = crate::sync::sha256_hex(content.as_bytes());
        let prompt = crate::ai::cross_rewrite_prompt(&rel, &content);
        let chars = prompt.chars().count();
        let title = rel
            .trim_end_matches(".md")
            .rsplit('/')
            .next()
            .unwrap_or(&rel)
            .to_string();
        self.request_ai(AiRequest {
            kind: crate::ai_confirm::PendingKind::CrossRewrite,
            prompt,
            target_rel: rel.clone(),
            target_title: title,
            scope: crate::ai_confirm::PendingScope::None,
            char_count: chars,
            selection_len: None,
            selection_preview: None,
            related_query: None,
            include_note: false,
            meta: PendingAiMeta {
                cross: Some(CrossSeed { rel, base_sha }),
                ..Default::default()
            },
        })
    }

    /// Build the diff preview for a cross-note rewrite answer `index`.
    ///
    /// Read-only: it parses the candidate, re-reads the target from disk and refuses when
    /// the sha no longer matches the one captured when the rewrite was requested. Nothing is
    /// written until [`Self::confirm_cross_apply`].
    pub fn preview_cross_note_rewrite(&mut self, index: usize) -> bool {
        let Some(target) = self.ai.cross_target.clone() else {
            self.set_toast("没有跨笔记改写的上下文，请先从来源列表发起改写");
            return false;
        };
        if target.message_index != index {
            self.set_toast("这条回答不是跨笔记改写的候选");
            return false;
        }
        let Some(message) = self.ai.messages.get(index).cloned() else {
            self.set_toast("找不到这条 AI 回答");
            return false;
        };
        if message.role != "assistant" || message.error {
            self.set_toast("只能应用成功的 AI 回答");
            return false;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的笔记库");
            return false;
        };
        let original = match vault::read_note(&root, &target.rel) {
            Ok(text) => text,
            Err(e) => {
                self.set_toast(format!("无法读取 {}：{e}", target.rel));
                return false;
            }
        };
        let disk_sha = crate::sync::sha256_hex(original.as_bytes());
        if disk_sha != target.base_sha {
            self.set_toast(format!(
                "{} 在生成改写期间已变化（sha 不一致），请重新发起改写",
                target.rel
            ));
            return false;
        }
        let candidate = match crate::ai::parse_cross_rewrite_candidate(&message.content) {
            Ok(text) => text,
            Err(e) => {
                self.set_toast(e);
                return false;
            }
        };
        if candidate.trim() == original.trim() {
            self.set_toast("AI 回答与原笔记相同，没有可应用的改写");
            return false;
        }
        let preview = match crate::ai_confirm::ApplyPreview::new(
            &original,
            target.rel.clone(),
            crate::ai_confirm::ApplyKind::ReplaceSelection { start: 0, end: original.len() },
            &candidate,
        ) {
            Ok(preview) => preview,
            Err(e) => {
                self.set_toast(e);
                return false;
            }
        };
        self.set_toast(format!("已生成跨笔记 diff 预览：{}", preview.summary_line()));
        self.cross_apply = Some(CrossApplyState {
            preview,
            rel: target.rel,
            base_sha: target.base_sha,
            message_index: index,
        });
        true
    }

    /// 「应用并保存」 for a cross-note rewrite: re-check the disk sha (and any open tab's
    /// unsaved draft), then write atomically. A conflict drops the preview and writes
    /// nothing; cancel is [`Self::cancel_cross_apply`].
    pub fn confirm_cross_apply(&mut self) -> bool {
        let Some(state) = self.cross_apply.take() else {
            self.set_toast("没有待应用的跨笔记改写");
            return false;
        };
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的笔记库，已取消应用");
            return false;
        };
        let disk = match vault::read_note(&root, &state.rel) {
            Ok(text) => text,
            Err(e) => {
                self.set_toast(format!("无法读取 {}：{e}，已取消应用", state.rel));
                return false;
            }
        };
        if crate::sync::sha256_hex(disk.as_bytes()) != state.base_sha {
            self.set_toast(format!(
                "{} 已被外部修改（sha 不一致），已取消应用；请重新生成预览",
                state.rel
            ));
            return false;
        }
        if let Some(idx) = self.tabs.iter().position(|t| t.note_path == state.rel) {
            if Some(self.tabs[idx].id) == self.editor_tab && self.tabs[idx].mode == EditorMode::Edit {
                self.flush_editor_to_tab();
            }
            if self.tabs[idx].dirty {
                self.set_toast(format!(
                    "{} 有未保存的修改，已取消应用；先保存或放弃修改再重试",
                    state.rel
                ));
                return false;
            }
            if self.tabs[idx].draft != disk {
                self.set_toast(format!(
                    "{} 的打开内容与磁盘不一致（有未保存修改），已取消应用",
                    state.rel
                ));
                return false;
            }
            let applied = match state.preview.apply_to(&self.tabs[idx].draft) {
                Ok(applied) => applied,
                Err(e) => {
                    self.set_toast(e);
                    return false;
                }
            };
            self.tabs[idx].draft = applied.text.clone();
            self.tabs[idx].dirty = true;
            if Some(self.tabs[idx].id) == self.editor_tab {
                let chunked = self
                    .editor_chunk
                    .as_ref()
                    .is_some_and(|c| c.tab_id == self.tabs[idx].id);
                if chunked {
                    self.load_editor_for_active();
                } else {
                    // Keep the live buffer in step first: save_tab_if_dirty flushes it back.
                    self.editor.text = applied.text.clone();
                    let len = self.editor.text.len();
                    self.editor.anchor = self.editor.anchor.min(len);
                    self.editor.focus = self.editor.focus.min(len);
                }
            }
            let title = self.tabs[idx].title.clone();
            if self.save_tab_if_dirty(idx) {
                self.clear_cross_target(state.message_index);
                self.set_toast(format!(
                    "已跨笔记改写 {title}（{}）并保存（+{} / -{} 行）",
                    state.rel, applied.added_lines, applied.removed_lines
                ));
                return true;
            }
            return false;
        }
        // Not open in a tab: write the whole file through the same atomic path.
        let applied = match state.preview.apply_to(&disk) {
            Ok(applied) => applied,
            Err(e) => {
                self.set_toast(e);
                return false;
            }
        };
        match vault::write_note(&root, &state.rel, &applied.text) {
            Ok(_) => {
                self.body_cache.remove(&state.rel);
                self.preview_cache.borrow_mut().invalidate_rel(&state.rel);
                self.invalidate_links();
                self.refresh_vault();
                self.clear_cross_target(state.message_index);
                self.set_toast(format!(
                    "已跨笔记改写 {} 并保存（+{} / -{} 行）",
                    state.rel, applied.added_lines, applied.removed_lines
                ));
                true
            }
            Err(e) => {
                self.set_toast(format!("写入 {} 失败：{e}", state.rel));
                false
            }
        }
    }

    /// Drop the pending cross-note target once its answer has been written.
    fn clear_cross_target(&mut self, message_index: usize) {
        if self.ai.cross_target.as_ref().is_some_and(|t| t.message_index == message_index) {
            self.ai.cross_target = None;
        }
    }

    /// 「取消」: drop the cross-note preview. Zero writes.
    pub fn cancel_cross_apply(&mut self) {
        if self.cross_apply.take().is_some() {
            self.set_toast("已取消跨笔记改写，笔记未修改");
        }
    }

    /// 「仅复制」: queue the proposed rewrite without writing the target note.
    pub fn copy_cross_apply_text(&mut self) -> bool {
        let Some(state) = self.cross_apply.as_ref() else {
            return false;
        };
        self.clipboard_copy = Some(state.preview.proposed().to_string());
        self.set_toast("已复制改写文本（未写入笔记）");
        true
    }
}

/// First 8 hex characters of a sha256, for compact UI labels.
pub fn short_sha(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}

impl AppState {
    pub fn run_command(&mut self, cmd: &str) {
        match cmd {
            "new-note" => {
                self.view = View::Notes;
                self.new_note();
            }
            "new-from-clipboard" => {
                self.clipboard_new_pending = true;
            }
            "new-folder" => {
                self.view = View::Notes;
                self.new_folder();
            }
            "toggle-mode" => {
                self.view = View::Notes;
                self.toggle_mode();
            }
            "toggle-theme" => {
                self.theme = match self.theme {
                    ThemePref::Dark => ThemePref::Light,
                    ThemePref::Light => ThemePref::Dark,
                    ThemePref::System => ThemePref::Dark,
                };
                self.config.theme = self.theme;
                self.persist_config();
            }
            "open-settings" => self.open_settings(SettingsSection::General),
            "settings-general" => self.open_settings(SettingsSection::General),
            "settings-ai" => self.open_settings(SettingsSection::Ai),
            "settings-sync" => self.open_settings(SettingsSection::Sync),
            "settings-notify" => self.open_settings(SettingsSection::Notify),
            "settings-git" => self.open_settings(SettingsSection::Git),
            "settings-plugins" => self.open_settings(SettingsSection::Plugins),
            "settings-about" => self.open_settings(SettingsSection::About),
            "ai-panel" => {
                self.view = View::Notes;
                self.right_tab = RightTab::Ai;
            }
            "mcp" => self.view = View::Mcp,
            "skills" => self.view = View::Skills,
            "refresh" => self.refresh_vault(),
            "save" => {
                self.save_active();
            }
            "sync" => self.start_sync(),
            "send-tg" => self.send_current_note_to_telegram(),
            "daily" => {
                self.view = View::Notes;
                self.open_daily();
            }
            "daily-prev" => {
                self.view = View::Notes;
                self.shift_daily(-1);
            }
            "daily-next" => {
                self.view = View::Notes;
                self.shift_daily(1);
            }
            "copy-wikilink" => self.copy_active_wikilink(),
            "copy-note" => self.copy_active_note(),
            "copy-ai-chat" => self.copy_ai_conversation(),
            "delete-note" => {
                self.view = View::Notes;
                self.begin_delete_active();
            }
            "reveal-in-folder" => self.reveal_active_in_folder(),
            "open-app-dir" => self.open_app_dir(),
            "quick-open" => self.quick_open = true,
            "switch-vault" => self.open_vault_switcher(),
            "palette" => self.palette_open = true,
            "focus-mode" => self.toggle_focus_mode(),
            "keys-help" => self.open_keys_help(),
            "tree-sort" => self.toggle_tree_sort(),
            "collapse-tree" => self.collapse_all_tree(),
            "move-note" => match self.active_tab().map(|t| t.note_path.clone()) {
                Some(rel) => self.open_move_note(&rel),
                None => self.set_toast("没有打开的笔记"),
            },
            "onboarding" => self.open_onboarding(),
            "ai-takeover" => {
                self.begin_ai_takeover();
            }
            _ => {}
        }
    }
}

/// v0.5.0: prompt pre-filled by 「AI 接管当前笔记」. Editable and never sent automatically.
pub const AI_TAKEOVER_PROMPT: &str =
    "请先阅读当前笔记，总结要点并给出可继续补充的建议；不要直接修改文件。";

/// v0.5.1 single-page onboarding + AI takeover state helpers. The onboarding only ever
/// writes `config.json`; opening a note for the takeover is the one vault read.
impl AppState {
    /// Whether the chat role has enough configuration to send a request (model + base URL;
    /// a local gateway may legitimately run without a key, same rule as `send_ai_request`).
    pub fn ai_chat_ready(&self) -> bool {
        self.config.ai.role(crate::ai_config::AiRole::Chat).is_enabled()
    }

    /// (Re)open the first-run guide with the AI form seeded from `config.ai`.
    pub fn open_onboarding(&mut self) {
        self.onboarding_ai_base = TextEdit::new(&self.config.ai.base_url);
        self.onboarding_ai_key = TextEdit::new(&self.config.ai.api_key);
        self.onboarding_ai_model = TextEdit::new(&self.config.ai.model);
        self.onboarding_ai_error = None;
        self.onboarding_open = true;
    }

    /// Skip or finish the guide: close it, remember it in `config.json` (never the vault)
    /// and persist so it does not pop up again on the next start.
    pub fn finish_onboarding(&mut self) {
        self.onboarding_open = false;
        self.onboarding_ai_error = None;
        self.config.onboarding_done = true;
        self.persist_config();
    }

    /// 「保存并让 AI 接管」: validate the three drafts, copy them into `config.ai`, keep the
    /// Settings form in sync and persist, then run the takeover. With Base URL or model
    /// missing it sets the inline error and keeps the guide open (`config.json` untouched).
    pub fn onboarding_save_ai(&mut self) {
        let base = self.onboarding_ai_base.text.trim().to_string();
        let model = self.onboarding_ai_model.text.trim().to_string();
        if base.is_empty() || model.is_empty() {
            self.onboarding_ai_error = Some("Base URL 和模型都要填（本地网关 Key 可空）".into());
            return;
        }
        self.onboarding_ai_error = None;
        self.config.ai.base_url = base;
        self.config.ai.api_key = self.onboarding_ai_key.text.trim().to_string();
        self.config.ai.model = model;
        self.edits.ai_base_url = TextEdit::new(&self.config.ai.base_url);
        self.edits.ai_api_key = TextEdit::new(&self.config.ai.api_key);
        self.edits.ai_model = TextEdit::new(&self.config.ai.model);
        self.persist_config();
        self.onboarding_start_takeover();
    }

    /// 「让 AI 接管当前笔记」 from the guide: opens a welcome/recent note first when nothing
    /// is open (creating `欢迎.md` in an empty vault), then runs the takeover. Only closes
    /// the guide when the takeover actually started; a failed one keeps it open.
    pub fn onboarding_start_takeover(&mut self) {
        self.ensure_note_for_takeover();
        if self.begin_ai_takeover() {
            self.finish_onboarding();
        }
    }

    /// Make sure the takeover has a note: keep the active tab, else open the last note, the
    /// welcome note, or the first note, else create `欢迎.md`. A no-op when a tab is open.
    fn ensure_note_for_takeover(&mut self) {
        if self.active_tab.is_some() {
            return;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let notes = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
        let target = self
            .config
            .last_note
            .clone()
            .filter(|rel| notes.iter().any(|n| &n.rel == rel))
            .or_else(|| vault::resolve_wikilink(&notes, "欢迎"))
            .or_else(|| notes.first().map(|n| n.rel.clone()));
        match target {
            Some(rel) => self.open_note(&rel),
            None => {
                let content = "# 欢迎使用 RuneNote\n\n";
                if vault::write_note(&root, "欢迎.md", content).is_ok() {
                    self.refresh_vault();
                    self.open_note("欢迎.md");
                }
            }
        }
    }

    /// Put the takeover prompt in the AI box for the active note. Never sends a request
    /// and never writes a file: it only switches panels and pre-fills editable text.
    /// Returns false (with a toast / Settings CTA) when there is nothing to take over.
    pub fn begin_ai_takeover(&mut self) -> bool {
        if self.active_tab.is_none() {
            self.set_toast("先打开一篇笔记，再让 AI 接管");
            return false;
        }
        if !self.ai_chat_ready() {
            self.set_toast("AI 未配置：先去设置 → AI 填好地址与模型");
            self.settings_open = true;
            self.settings_section = SettingsSection::Ai;
            return false;
        }
        self.view = View::Notes;
        self.right_tab = RightTab::Ai;
        self.ai.include_note = true;
        self.ai.input = TextEdit::new(AI_TAKEOVER_PROMPT);
        self.ai.input.focused = true;
        self.set_toast("已把接管提示词放进 AI 输入框（不会自动发送）");
        true
    }
}

/// Open the OS file manager with `path` selected. Best-effort: returns the spawn error.
pub fn reveal_in_file_manager(path: &Path) -> Result<(), String> {
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("open");
        c.arg("-R").arg(path);
        c
    } else if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("explorer");
        c.arg(format!("/select,{}", path.display()));
        c
    } else {
        let dir = path.parent().unwrap_or(path);
        let mut c = std::process::Command::new("xdg-open");
        c.arg(dir);
        c
    };
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// Error-like toast text that should be mirrored into `runenote.log` for later inspection.
fn is_error_like_toast(msg: &str) -> bool {
    const KEYS: &[&str] = &[
        "失败", "错误", "无法", "异常", "超时", "不可用", "未配置", "警告", "冲突", "error",
        "failed", "unavailable", "timeout",
    ];
    let lower = msg.to_ascii_lowercase();
    KEYS.iter().any(|k| msg.contains(k) || lower.contains(k))
}

/// Open a *directory* in the OS file manager (`open` / `explorer` / `xdg-open`), showing the
/// directory itself rather than revealing a specific file inside it.
pub fn open_folder_in_file_manager(path: &Path) -> Result<(), String> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program)
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法启动文件管理器（{program}）: {e}"))
}

pub const COMMANDS: &[(&str, &str, &str)] = &[
    ("new-note", "新建笔记", "⌘N"),
    ("new-from-clipboard", "从剪贴板新建笔记", "⌘⇧V"),
    ("new-folder", "新建文件夹", ""),
    ("toggle-mode", "切换编辑/预览", "⌘E"),
    ("toggle-theme", "切换主题", ""),
    ("open-settings", "打开设置", "⌘,"),
    ("settings-general", "设置：通用", ""),
    ("settings-ai", "设置：AI", ""),
    ("settings-sync", "设置：同步", ""),
    ("settings-notify", "设置：通知", ""),
    ("settings-git", "设置：Git", ""),
    ("settings-plugins", "设置：插件", ""),
    ("settings-about", "设置：关于", ""),
    ("onboarding", "首次引导 / 使用引导", ""),
    ("ai-panel", "AI 面板", ""),
    ("ai-takeover", "AI 接管当前笔记", ""),
    ("mcp", "MCP 管理器", ""),
    ("skills", "Skill 管理器", ""),
    ("refresh", "刷新 vault", ""),
    ("save", "保存", "⌘S"),
    ("sync", "立即同步", ""),
    ("send-tg", "把当前笔记发到 TG", "⌘⇧M"),
    ("daily", "打开/新建今天的每日笔记", "⌘D"),
    ("daily-prev", "上一天的每日笔记", ""),
    ("daily-next", "下一天的每日笔记", ""),
    ("copy-wikilink", "复制当前笔记的 wikilink", ""),
    ("copy-note", "复制当前笔记 Markdown", ""),
    ("copy-ai-chat", "复制当前对话 Markdown", ""),
    ("delete-note", "删除当前笔记", ""),
    ("reveal-in-folder", "在文件夹中显示当前笔记", ""),
    ("open-app-dir", "打开应用数据目录（日志/配置）", ""),
    ("quick-open", "快速切换", "⌘O"),
    ("switch-vault", "切换 Vault…", "⌘⇧O"),
    ("palette", "命令面板", "⌘K"),
    ("focus-mode", "专注模式（隐藏左右栏）", "⌘\\"),
    ("keys-help", "快捷键一览", "⌘/"),
    ("tree-sort", "切换文件树排序（名称/最近修改）", ""),
    ("collapse-tree", "折叠全部文件夹", ""),
    ("move-note", "移动当前笔记到文件夹", ""),
];

pub fn filtered_commands(query: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return COMMANDS.to_vec();
    }
    COMMANDS
        .iter()
        .filter(|(id, label, _)| {
            crate::search::fuzzy_score(&q, &label.to_lowercase()).is_some()
                || crate::search::fuzzy_score(&q, id).is_some()
        })
        .copied()
        .collect()
}

pub fn default_vault_path() -> PathBuf {
    let home = std::env::var("HOME")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .or_else(|| std::env::var("USERPROFILE").ok().filter(|v| !v.trim().is_empty()))
        .unwrap_or_else(|| ".".into());
    PathBuf::from(home).join("Documents/RuneVault")
}

fn is_default_vault_path(path: &Path) -> bool {
    path == default_vault_path()
}

/// v0.3.8: 规范化 vault 路径字符串（`Config::recent_vaults` 的去重键）：相对路径按当前
/// 目录补成绝对路径，折叠 `.` 与重复/尾部分隔符；不解析符号链接（不会给 Windows 路径加
/// `\\?\` 前缀）。空路径返回空串，调用方据此忽略。
pub fn vault_path_key(path: &Path) -> String {
    if path.as_os_str().is_empty() {
        return String::new();
    }
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|cwd| cwd.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    abs.components().collect::<PathBuf>().to_string_lossy().to_string()
}

/// v0.4.0: stable, path-free key for the embedding index directory. Derived from the
/// canonical vault path so two vaults never share an index, while the digest keeps the
/// absolute path out of logs, docs and the index directory name.
pub fn vault_index_key(root: &Path) -> String {
    let key = vault_path_key(root);
    let digest = crate::sync::sha256_hex(key.as_bytes());
    digest.chars().take(16).collect()
}

/// v0.4.0: `app_dir/ai-index/<vault-key>/` — where one vault's embedding index lives.
/// Outside the vault (never synced, rebuildable at will).
pub fn embed_index_dir(app_dir: &Path, vault_root: &Path) -> PathBuf {
    app_dir.join(EMBED_INDEX_DIR).join(vault_index_key(vault_root))
}

/// v0.6: `app_dir/link-cache/<vault-key>/` — persistent incremental link-graph
/// cache (one entry per note). Derived data: never synced, safe to delete.
pub const LINK_CACHE_DIR: &str = "link-cache";

pub fn link_cache_dir(app_dir: &Path, vault_root: &Path) -> PathBuf {
    app_dir
        .join(LINK_CACHE_DIR)
        .join(vault_index_key(vault_root))
}

/// Refresh mtimes for notes written recently (or with unknown mtime) before the
/// link cache validates entries. A just-saved note may still carry the mtime of
/// the last scan in `vault.notes`; trusting it would reuse a stale entry.
fn links_notes_with_fresh_mtimes(root: &Path, notes: &[NoteMeta]) -> Vec<NoteMeta> {
    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut out = notes.to_vec();
    for note in &mut out {
        if note.mtime > 0
            && now_ns.saturating_sub(note.mtime) > AppState::BODY_CACHE_RECENT_NS
        {
            continue;
        }
        if let Ok(meta) = std::fs::metadata(root.join(&note.rel)) {
            note.mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
        }
    }
    out
}

/// `app_dir/search-index/<vault-key>/` — the persistent derived full-text search
/// index ([`crate::search_index`]). Outside the vault (never synced, rebuildable
/// from the Markdown at any time).
pub fn search_index_dir(app_dir: &Path, vault_root: &Path) -> PathBuf {
    app_dir
        .join(crate::search_index::SEARCH_INDEX_DIR)
        .join(vault_index_key(vault_root))
}

/// Cheap content fingerprint of one file (mtime + size), used to detect external edits
/// to `layouts.json` on focus without re-parsing it every time.
fn file_signature(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let meta = fs::metadata(path).ok();
    let mtime = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    mtime.hash(&mut hasher);
    len.hash(&mut hasher);
    hasher.finish()
}

/// v0.4.0: one functional line for the embedding index state, never containing a key.
pub fn describe_embed_status(status: &EmbedIndexStatus, processed: usize, total: usize, building: bool) -> String {
    let base = status.label();
    if building {
        format!("{base} · 构建中 {processed}/{total}")
    } else {
        base
    }
}

// ---------------------------------------------------------------------------
// v0.4.0 state layer: layouts, links, embedding index, virtual views
// ---------------------------------------------------------------------------
//
// The Wave 2b UI lanes read these; several accessors therefore have no caller in
// this wave yet, hence the `allow(dead_code)` on this block.
#[allow(dead_code)]
impl AppState {
    /// Write a UI-facing log line unless this is a headless scene render (those must
    /// leave no files behind in the app dir).
    fn ui_log(&self, message: &str) {
        if !crate::app::headless_scene_run() {
            crate::log::log_line(&self.app_dir, message);
        }
    }

    // --- AI 设置表单 ---------------------------------------------------------

    /// v0.4.0: copy the AI edit fields (chat + embedding + vision + 发送前确认) into
    /// `config.ai` and persist. The Settings form can call this instead of writing the
    /// AI fields by hand; `view::settings::apply_settings` keeps covering the other
    /// sections. Keys are stored as typed but never logged.
    pub fn apply_ai_settings_from_edits(&mut self) {
        let before = self.config.ai.embedding.clone();
        let e = &self.edits;
        let role = |base: &str, key: &str, model: &str| AiRoleSettings {
            base_url: base.trim().to_string(),
            api_key: key.trim().to_string(),
            model: model.trim().to_string(),
        };
        self.config.ai = AiConfig {
            base_url: e.ai_base_url.text.trim().to_string(),
            api_key: e.ai_api_key.text.trim().to_string(),
            model: e.ai_model.text.trim().to_string(),
            max_tokens: e
                .ai_max_tokens
                .text
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|v| *v > 0)
                .unwrap_or(crate::ai_config::DEFAULT_MAX_TOKENS),
            temperature: crate::ai_config::clamp_temperature(
                e.ai_temperature
                    .text
                    .trim()
                    .parse::<f32>()
                    .unwrap_or(crate::ai_config::DEFAULT_TEMPERATURE),
            ),
            confirm_before_send: e.ai_confirm_before_send,
            embedding: role(
                &e.ai_embedding_base_url.text,
                &e.ai_embedding_api_key.text,
                &e.ai_embedding_model.text,
            ),
            vision: role(&e.ai_vision_base_url.text, &e.ai_vision_api_key.text, &e.ai_vision_model.text),
        };
        // P1 retrieval settings: parsed, then clamped so a typo can never ask for a
        // 10 000-note / 1 MB context.
        let parse_budget = |edit: &TextEdit, default: usize| {
            edit.text.trim().parse::<usize>().ok().unwrap_or(default)
        };
        let defaults = AiSearchConfig::default();
        self.config.ai_search = AiSearchConfig {
            auto_attach: e.ai_search_auto_attach,
            scope: if e.ai_search_current_folder {
                AiSearchScope::CurrentFolder
            } else {
                AiSearchScope::Vault
            },
            top_k: parse_budget(&e.ai_search_top_k, defaults.top_k),
            snippet_chars: parse_budget(&e.ai_search_snippet_chars, defaults.snippet_chars),
            total_chars: parse_budget(&e.ai_search_total_chars, defaults.total_chars),
        }
        .sanitized();
        self.persist_config();
        // A changed embedding slot invalidates the loaded index state (status/model).
        if before != self.config.ai.embedding {
            self.embed_index.vault_key = None;
            self.embed_index.index = None;
            self.embed_index.cancel.store(true, Ordering::Relaxed);
            self.embed_index.task = None;
            self.embed_index.building = false;
        }
    }

    // --- 三套布局 -------------------------------------------------------------

    /// The layout that is currently in effect (resolves to a real preset).
    pub fn effective_layout(&self) -> &crate::layout::LayoutPreset {
        self.layout_config.effective_preset()
    }

    /// Name of the active layout (`workbench` / `reading` / `studio` / a custom one).
    pub fn active_layout_name(&self) -> &str {
        self.layout_config.active_name()
    }

    /// Every selectable layout name, built-ins first then custom ones.
    pub fn layout_preset_names(&self) -> Vec<String> {
        self.layout_config.preset_names().into_iter().map(str::to_string).collect()
    }

    /// Diagnostics of the last `layouts.json` load (empty for a clean file).
    pub fn layout_diagnostics(&self) -> &[String] {
        self.layout_config.notes()
    }

    /// Keep the sidebar/right-panel widths the view reads in sync with the active preset.
    fn sync_layout_widths(&mut self) {
        let preset = self.effective_layout();
        let (left, right) = (preset.left.width as f32, preset.right.width as f32);
        self.left_width = left;
        self.right_width = right;
    }

    /// Switch the active layout: saves `layouts.json`, logs, toasts and re-syncs the
    /// panel widths. An unknown name returns `false` and changes nothing.
    pub fn set_layout(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !self.layout_config.set_active(name) {
            self.set_toast(format!("没有名为 {name} 的布局"));
            return false;
        }
        self.sync_layout_widths();
        let path = crate::layout::layout_path(&self.app_dir);
        if let Err(e) = self.layout_config.save(&self.app_dir) {
            self.set_toast(format!("保存布局失败：{e}"));
            self.ui_log(&format!("布局切换为 {name}，但写入 layouts.json 失败：{e}"));
        } else {
            self.set_toast(format!("布局：{}", self.effective_layout().label));
            self.ui_log(&format!("布局切换 -> {name}"));
        }
        self.layout_sig = Some(file_signature(&path));
        true
    }

    /// Re-read `app_dir/layouts.json`. Returns `true` when the file changed (or the first
    /// load) and the layout in effect may differ. Called on focus, so an external edit
    /// applies without a restart.
    pub fn reload_layout_config(&mut self) -> bool {
        let path = crate::layout::layout_path(&self.app_dir);
        let sig = file_signature(&path);
        if self.layout_sig == Some(sig) {
            return false;
        }
        self.layout_config = crate::layout::LayoutConfig::load(&self.app_dir);
        self.layout_sig = Some(sig);
        self.sync_layout_widths();
        let notes: Vec<String> = self.layout_config.notes().to_vec();
        for note in &notes {
            self.ui_log(&format!("layouts.json: {note}"));
        }
        true
    }

    // --- 自动链接（出链 / 反链 / 未提及 / 相关） ------------------------------

    /// Mark the cached link graph stale while keeping the old graph visible (the
    /// links panel shows 待更新 instead of blanking); a later request rebuilds it.
    ///
    /// A background build that is already running is **not** discarded: it keeps its
    /// task slot so no second build is started for the same vault (saving a note while
    /// the graph builds used to run two full builds, ~2× CPU). Its result is tagged with
    /// the old generation and dropped by [`Self::poll_link_build`] if it finishes after
    /// this invalidation; the links panel then asks for a fresh build if it is open.
    pub fn invalidate_links(&mut self) {
        self.link_graph_sig = None;
        self.link_build_generation = self.link_build_generation.wrapping_add(1);
        self.link_build_error = None;
    }

    /// Drop the cached graph entirely (vault switch / no vault): nothing from the
    /// previous vault may be shown.
    pub fn clear_links(&mut self) {
        self.link_graph = None;
        self.link_building = false;
        self.link_task = None;
        self.link_build_error = None;
        self.link_graph_sig = None;
        self.link_build_generation = self.link_build_generation.wrapping_add(1);
    }

    /// True when the cached link graph no longer matches the open vault.
    pub fn links_stale(&self) -> bool {
        if self.vault.is_none() {
            return false;
        }
        self.link_graph.is_none() || self.link_graph_sig != self.vault_sig
    }

    /// Build the link graph for the open vault if it is missing or stale. Returns
    /// `true` when a rebuild happened. Never touches the network or writes anything.
    pub fn ensure_links(&mut self) -> bool {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.clear_links();
            return false;
        };
        let sig = self.vault_sig.unwrap_or_else(|| scan_signature(&root));
        if self.link_graph.is_some() && self.link_graph_sig == Some(sig) {
            return false;
        }
        let started = std::time::Instant::now();
        let notes = {
            let raw = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
            links_notes_with_fresh_mtimes(&root, &raw)
        };
        let cache_dir = link_cache_dir(&self.app_dir, &root);
        let mtimes: std::collections::HashMap<String, u128> =
            notes.iter().map(|n| (n.rel.clone(), n.mtime)).collect();
        // The cache only asks for bodies of new/changed notes; reuse the body
        // cache for those and read the rest from disk without warming it whole.
        let (graph, report) = {
            let body_cache = &mut self.body_cache;
            let mut read = |rel: &str| -> Option<String> {
                if let Some(entry) = body_cache.get(rel) {
                    let mtime_ok =
                        mtimes.get(rel).is_none_or(|&mtime| mtime == 0 || entry.mtime_ns == mtime);
                    if mtime_ok {
                        return Some(entry.body.clone());
                    }
                }
                let content = crate::vault::read_note(&root, rel).ok()?;
                let meta = std::fs::metadata(root.join(rel)).ok();
                let mtime_ns = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let (frontmatter, body) = crate::vault::split_frontmatter(&content);
                body_cache.insert(
                    rel.to_string(),
                    BodyCacheEntry { mtime_ns, len, frontmatter, body: body.clone() },
                );
                Some(body)
            };
            crate::links::links_cache::build_with_cache(&notes, &cache_dir, Some(sig), &mut read)
        };
        self.link_graph = Some(graph);
        self.link_graph_sig = Some(sig);
        self.link_graph_ms = started.elapsed().as_millis();
        self.link_build_error = None;
        let notes_len = self.link_graph.as_ref().map(|g| g.len()).unwrap_or(0);
        self.ui_log(&format!(
            "链接图重建: notes={} {} ms={}",
            notes_len,
            report.summary(),
            self.link_graph_ms
        ));
        true
    }

    /// Load the persisted link graph at vault-install time, before anything asks
    /// for the links panel. Only a fully trustworthy cache is used; otherwise this
    /// is a no-op and [`Self::ensure_links`] takes the incremental/full path later.
    fn preload_links_cache(&mut self) {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else { return };
        let notes = {
            let raw = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
            links_notes_with_fresh_mtimes(&root, &raw)
        };
        let sig = self.vault_sig.unwrap_or_else(|| scan_signature(&root));
        let dir = link_cache_dir(&self.app_dir, &root);
        if let Some((graph, report)) =
            crate::links::links_cache::preload_cached_graph(&notes, &dir, Some(sig))
        {
            self.link_graph = Some(graph);
            self.link_graph_sig = Some(sig);
            self.link_graph_ms = report.load_ms;
            self.ui_log(&format!(
                "链接图缓存预载: notes={} ms={}",
                notes.len(),
                report.load_ms
            ));
        }
    }

    /// Force a rebuild now (the links panel's 「刷新」).
    pub fn refresh_links(&mut self) -> bool {
        self.invalidate_links();
        self.ensure_links()
    }

    /// Start building the link graph without blocking the UI:
    /// - small vaults (<= 64 notes) build synchronously for instant results/tests;
    /// - large vaults read all bodies and build on a background thread, polled by
    ///   [`Self::poll_link_build`] from `app::poll` (200 ms wake-ups while running).
    /// If a fresh graph already exists or a build is running, returns false.
    pub fn request_links_build(&mut self) -> bool {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.clear_links();
            return false;
        };
        let sig = self.vault_sig.unwrap_or_else(|| scan_signature(&root));
        if self.link_graph.is_some() && self.link_graph_sig == Some(sig) {
            return false;
        }
        if self.link_building {
            return false;
        }
        let notes = {
            let raw = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
            links_notes_with_fresh_mtimes(&root, &raw)
        };
        if notes.len() <= 64 {
            return self.ensure_links();
        }
        let slot: Arc<Mutex<Option<LinkBuildOutcome>>> = Arc::new(Mutex::new(None));
        self.link_task = Some(Arc::clone(&slot));
        self.link_building = true;
        self.link_build_error = None;
        let generation = self.link_build_generation;
        let total = notes.len();
        let app_dir = self.app_dir.clone();
        self.ui_log(&format!("链接图后台构建开始: notes={total}"));
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let cache_dir = link_cache_dir(&app_dir, &root);
            let mut error: Option<String> = None;
            let mut reads = 0usize;
            let mut read = |rel: &str| -> Option<String> {
                // v0.5 (#2): yield every `LINKS_BUILD_YIELD_EVERY` notes so a background
                // build over 8k SMB files does not monopolize I/O while the user is
                // opening a note.
                if reads > 0 && reads % LINKS_BUILD_YIELD_EVERY == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(LINKS_BUILD_YIELD_MS));
                }
                reads += 1;
                match crate::vault::read_note(&root, rel) {
                    Ok(content) => Some(crate::vault::split_frontmatter(&content).1),
                    Err(e) => {
                        if error.is_none() {
                            error = Some(format!("读取 .md 失败 {rel}: {e}"));
                        }
                        None
                    }
                }
            };
            let (graph, report) =
                crate::links::links_cache::build_with_cache(&notes, &cache_dir, Some(sig), &mut read);
            let outcome = LinkBuildOutcome {
                graph: Some(graph),
                sig,
                generation,
                elapsed_ms: started.elapsed().as_millis(),
                notes: notes.len(),
                bodies: report.reused + report.recomputed,
                error,
                cache: Some(report.summary()),
            };
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(outcome);
            }
        });
        true
    }

    /// Force an async rebuild (the links panel's 「刷新」): old graph stays visible
    /// until the new one is ready.
    pub fn request_links_refresh(&mut self) -> bool {
        self.invalidate_links();
        self.request_links_build()
    }

    /// Collect a finished background link-graph build (called from `app::poll`).
    /// Returns true when the installed graph changed (so the UI repaints).
    pub fn poll_link_build(&mut self) -> bool {
        let Some(task) = self.link_task.clone() else {
            return false;
        };
        let taken = task.lock().ok().and_then(|mut guard| guard.take());
        let Some(outcome) = taken else {
            return false;
        };
        self.link_task = None;
        self.link_building = false;
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            return false;
        };
        let current_sig = self.vault_sig.unwrap_or_else(|| scan_signature(&root));
        if outcome.generation != self.link_build_generation || current_sig != outcome.sig {
            // The vault changed while this build was running: never install stale data.
            // If the links panel is open, start one fresh build right away instead of
            // leaving it on 待更新 until the user clicks 刷新.
            self.link_build_error = None;
            if self.right_tab == RightTab::Backlinks {
                self.request_links_build();
            }
            return false;
        }
        self.link_build_error = outcome.error.clone();
        if let Some(graph) = outcome.graph {
            self.link_graph = Some(graph);
            self.link_graph_sig = Some(outcome.sig);
            self.link_graph_ms = outcome.elapsed_ms;
        }
        self.ui_log(&format!(
            "链接图后台重建完成: notes={} bodies={} ms={}{}",
            outcome.notes,
            outcome.bodies,
            outcome.elapsed_ms,
            outcome
                .error
                .as_deref()
                .map(|e| format!(" err={e}"))
                .unwrap_or_default()
        ));
        if let Some(cache) = outcome.cache {
            self.ui_log(&format!("链接图后台重建缓存: {cache}"));
        }
        true
    }

    /// 出链 / 反链 / 未链接提及 of the active note (empty without a note or vault).
    pub fn current_links(&mut self) -> crate::links::CurrentLinks {
        self.ensure_links();
        let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) else {
            return crate::links::CurrentLinks::default();
        };
        self.link_graph
            .as_ref()
            .map(|g| g.links_for_current(&rel))
            .unwrap_or_default()
    }

    /// 相关笔记 of the active note: semantic hits from the local embedding index when
    /// the note has a vector, merged with the keyword/link fallback. No network.
    pub fn related_notes_current(&mut self, limit: usize) -> Vec<crate::links::RelatedNote> {
        let Some(rel) = self.active_tab().map(|t| t.note_path.clone()) else {
            return Vec::new();
        };
        self.ensure_links();
        let semantic = self.semantic_related(&rel);
        let Some(graph) = self.link_graph.as_ref() else { return Vec::new() };
        graph.related_for_current(&rel, &semantic, limit)
    }

    /// Semantic candidates for `rel` from the cached embedding index. Uses the note's
    /// own stored vector as the query, so this never sends a request; a note without
    /// a vector yields nothing and the caller falls back to keyword related.
    fn semantic_related(&mut self, rel: &str) -> Vec<crate::links::RelatedNote> {
        if self.vault.is_none() {
            return Vec::new();
        }
        self.ensure_embed_index();
        let hits: Vec<(String, f32)> = match self.embed_index.index.as_ref() {
            Some(index) => match index.entry(rel) {
                Some(entry) if !entry.vector.is_empty() => index
                    .search_top_k(&entry.vector, SEMANTIC_RELATED_K + 1)
                    .into_iter()
                    .filter(|hit| hit.rel != rel)
                    .take(SEMANTIC_RELATED_K)
                    .map(|hit| (hit.rel, hit.score))
                    .collect(),
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        if hits.is_empty() {
            return Vec::new();
        }
        let titles: std::collections::HashMap<String, String> = self
            .vault
            .as_ref()
            .map(|v| v.notes.iter().map(|n| (n.rel.clone(), n.title.clone())).collect())
            .unwrap_or_default();
        hits.into_iter()
            .map(|(rel, score)| {
                let title = titles.get(&rel).cloned().unwrap_or_else(|| note_title(&rel));
                crate::links::RelatedNote::semantic(rel, title, score)
            })
            .collect()
    }

    // --- Embedding 索引 -------------------------------------------------------

    /// Load `<app_dir>/ai-index/<vault-key>/` into memory once per vault. Returns
    /// `true` when an index was actually (re)loaded.
    pub fn ensure_embed_index(&mut self) -> bool {
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.embed_index.index = None;
            self.embed_index.dir = None;
            self.embed_index.vault_key = None;
            self.embed_index.status = EmbedIndexStatus::Disabled("尚未打开笔记库".to_string());
            return false;
        };
        let key = vault_index_key(&root);
        if self.embed_index.index.is_some() && self.embed_index.vault_key.as_deref() == Some(key.as_str()) {
            return false;
        }
        let index = crate::embed::EmbedIndex::open(embed_index_dir(&self.app_dir, &root));
        let status = match index.status() {
            crate::embed::IndexStatus::Loaded => EmbedIndexStatus::Ready,
            crate::embed::IndexStatus::Missing => EmbedIndexStatus::Missing,
            crate::embed::IndexStatus::Damaged(why) => EmbedIndexStatus::Damaged(why.clone()),
        };
        self.embed_index.model = index.model().to_string();
        self.embed_index.status = status;
        self.embed_index.vault_key = Some(key);
        self.embed_index.dir = Some(index.dir().to_path_buf());
        // A disabled role is reported as 「未启用」 unless vectors are already on disk:
        // stored vectors still power 相关笔记 without any request.
        if !self.embedding_role_enabled() && index.is_empty() {
            self.embed_index.status = EmbedIndexStatus::Disabled(self.embedding_disabled_hint());
            self.embed_index.model = self.config.ai.embedding.model.trim().to_string();
        }
        self.embed_index.index = Some(index);
        true
    }

    /// Drop the embedding index state of the vault that just closed: cancel a running
    /// build and forget the loaded index, so the next vault loads its own.
    fn reset_embed_index_for_vault(&mut self) {
        self.embed_index.cancel.store(true, Ordering::Relaxed);
        self.embed_index.task = None;
        self.embed_index.building = false;
        self.embed_index.index = None;
        self.embed_index.dir = None;
        self.embed_index.vault_key = None;
        self.embed_index.model.clear();
        self.embed_index.total = 0;
        self.embed_index.error = None;
        self.embed_index.last_summary = None;
        self.embed_index.processed = Arc::new(AtomicUsize::new(0));
        self.embed_index.cancel = Arc::new(AtomicBool::new(false));
        self.embed_index.status = EmbedIndexStatus::Disabled("尚未打开笔记库".to_string());
    }

    /// Whether the embedding role resolves to a usable model + address.
    pub fn embedding_role_enabled(&self) -> bool {
        self.config.ai.role(crate::ai_config::AiRole::Embedding).is_enabled()
    }

    /// Chinese reason the embedding slot is unusable (never contains a key).
    fn embedding_disabled_hint(&self) -> String {
        let role = self.config.ai.role(crate::ai_config::AiRole::Embedding);
        match role.disabled_reason() {
            Some(reason) => format!("embedding {}", reason.message()),
            None => "未配置 embedding 模型".to_string(),
        }
    }

    /// One-line Chinese status of the embedding index for the AI panel / Settings.
    pub fn embedding_status_label(&self) -> String {
        let processed = self.embed_index.processed.load(Ordering::Relaxed);
        describe_embed_status(
            &self.embed_index.status,
            processed,
            self.embed_index.total,
            self.embed_index.building,
        )
    }

    /// Number of embedded notes currently in the loaded index.
    pub fn embedding_index_len(&self) -> usize {
        self.embed_index.index.as_ref().map(|i| i.len()).unwrap_or(0)
    }

    /// Start the background embedding build for the open vault. Read-only on the vault:
    /// only `app_dir/ai-index/<vault-key>/` is written. Returns `false` (with a Chinese
    /// toast + log, and no request) when there is no vault, the role is disabled or a
    /// build is already running.
    pub fn start_embedding_index_build(&mut self) -> bool {
        if self.embed_index.building {
            self.set_toast("embedding 索引正在构建中…");
            return false;
        }
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.set_toast("没有打开的 vault，无法建立 embedding 索引");
            return false;
        };
        let role = self.config.ai.role(crate::ai_config::AiRole::Embedding);
        if !role.is_enabled() {
            let why = self.embedding_disabled_hint();
            let msg = format!("{why}：不会发送请求");
            self.embed_index.status = EmbedIndexStatus::Disabled(why);
            self.embed_index.error = Some(msg.clone());
            self.ui_log(&format!("embedding 索引未构建：{msg}"));
            self.set_toast(msg);
            return false;
        }
        let dir = embed_index_dir(&self.app_dir, &root);
        let model = role.model().to_string();
        // Only snapshot the note list here: reading bodies, formatting, truncating and
        // hashing (the ~100–300 ms part) all happen on the worker thread, so the click
        // returns immediately. The worker only reads the vault; it never writes it.
        let notes = self.vault.as_ref().map(|v| v.notes.clone()).unwrap_or_default();
        let total = notes.len();
        let processed = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        self.embed_index.processed = Arc::clone(&processed);
        self.embed_index.cancel = Arc::clone(&cancel);
        self.embed_index.total = total;
        self.embed_index.building = true;
        self.embed_index.error = None;
        let slot: Arc<Mutex<Option<EmbedBuildOutcome>>> = Arc::new(Mutex::new(None));
        self.embed_index.task = Some(Arc::clone(&slot));
        let client = crate::embed::EmbeddingClient::new(role.base_url(), role.api_key(), role.model());
        self.ui_log(&format!(
            "embedding 索引构建开始: notes={} model={} dir={}",
            total,
            model,
            vault_index_key(&root)
        ));
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            // Prepare the note texts off the UI thread: read, title prefix, truncate, hash.
            let mut texts: Vec<crate::embed::NoteText> = Vec::with_capacity(notes.len());
            let mut aborted = false;
            for note in &notes {
                if cancel.load(Ordering::Relaxed) {
                    aborted = true;
                    break;
                }
                let Ok(content) = crate::vault::read_note(&root, &note.rel) else { continue };
                let body = crate::vault::split_frontmatter(&content).1;
                let text = format!("{}: {}", note.title, body);
                let text = crate::ai::truncate_chars(&text, EMBED_TEXT_CHAR_LIMIT).to_string();
                let sha = crate::sync::sha256_hex(text.as_bytes());
                texts.push(crate::embed::NoteText::new(note.rel.clone(), sha, text));
            }
            let prepared = texts.len();
            let (report, save_error) = if aborted {
                // Cancelled during preparation: nothing was embedded, nothing to save.
                (None, None)
            } else {
                // Re-open the directory so an existing index is updated incrementally.
                let mut index = crate::embed::EmbedIndex::open(&dir);
                index.ensure_model(&model);
                let mut failures_in_a_row = 0usize;
                let report = index.update(&texts, &mut |text| {
                    if aborted || cancel.load(Ordering::Relaxed) {
                        aborted = true;
                        return Err("已取消或连续失败，停止请求".to_string());
                    }
                    processed.fetch_add(1, Ordering::Relaxed);
                    match client.embed(text) {
                        Ok(vector) => {
                            failures_in_a_row = 0;
                            Ok(vector)
                        }
                        Err(e) => {
                            failures_in_a_row += 1;
                            if failures_in_a_row >= EMBED_MAX_CONSECUTIVE_FAILURES {
                                aborted = true;
                            }
                            Err(e)
                        }
                    }
                });
                (Some(report), index.save().err().map(|e| format!("保存 embedding 索引失败：{e}")))
            };
            let outcome = EmbedBuildOutcome {
                report,
                prepared,
                error: save_error,
                aborted,
                elapsed_ms: started.elapsed().as_millis(),
            };
            if let Ok(mut slot) = slot.lock() {
                *slot = Some(outcome);
            }
        });
        self.set_toast(format!("正在建立 embedding 索引（{total} 篇）…"));
        true
    }

    /// v0.4.0 「重建索引」: drop every stored vector for the open vault so the next build
    /// starts from zero. Only `app_dir/ai-index/<vault-key>/` is touched — the vault
    /// itself is never written.
    pub fn reset_embedding_index(&mut self) -> bool {
        if self.embed_index.building {
            self.set_toast("embedding 索引正在构建中…");
            return false;
        }
        if self.vault.is_none() {
            self.set_toast("没有打开的 vault");
            return false;
        }
        self.ensure_embed_index();
        let Some(index) = self.embed_index.index.as_mut() else { return false };
        index.reset();
        match index.save() {
            Ok(()) => {
                self.embed_index.status = EmbedIndexStatus::Missing;
                self.embed_index.last_summary = None;
                self.ui_log("embedding 索引已清空（等待重建）");
                self.set_toast("已清空 embedding 索引，可重新构建");
                true
            }
            Err(e) => {
                let msg = format!("清空 embedding 索引失败：{e}");
                self.embed_index.error = Some(msg.clone());
                self.set_toast(msg);
                false
            }
        }
    }

    /// Abort a running embedding build. The already-embedded notes are still saved.
    pub fn cancel_embedding_index_build(&mut self) {
        if !self.embed_index.building {
            return;
        }
        self.embed_index.cancel.store(true, Ordering::Relaxed);
        self.set_toast("正在取消 embedding 索引构建…");
    }

    /// Collect a finished background embedding build. Returns `true` when something
    /// changed (so the caller repaints). Driven by `app::poll`.
    pub fn poll_embedding_index(&mut self) -> bool {
        let Some(task) = self.embed_index.task.clone() else { return false };
        let taken = task.lock().ok().and_then(|mut g| g.take());
        let Some(outcome) = taken else { return false };
        self.embed_index.task = None;
        self.embed_index.building = false;
        let processed = self.embed_index.processed.load(Ordering::Relaxed);
        // The worker prepares texts in the background, so the click-time total is only
        // the note count; correct it to what was actually offered (unreadable skipped).
        self.embed_index.total = outcome.prepared.max(processed);
        let mut summary = match &outcome.report {
            Some(report) => report.summary(),
            None => "embedding 索引构建结束".to_string(),
        };
        if outcome.aborted {
            summary.push_str("（已提前停止）");
        }
        self.ui_log(&format!(
            "embedding 索引构建结束: {} ms={} processed={}",
            summary, outcome.elapsed_ms, processed
        ));
        if let Some(report) = &outcome.report {
            for failure in report.failures.iter().take(EMBED_MAX_CONSECUTIVE_FAILURES) {
                self.ui_log(&format!("embedding 失败 {}: {}", failure.rel, failure.error));
            }
        }
        self.embed_index.last_summary = Some(summary.clone());
        self.embed_index.error = outcome.error.clone();
        // Reload the on-disk index so 相关笔记 sees the fresh vectors.
        self.embed_index.index = None;
        self.embed_index.vault_key = None;
        self.ensure_embed_index();
        if let Some(err) = &outcome.error {
            // The vectors could not be persisted: report it instead of claiming 「就绪」.
            self.embed_index.status = EmbedIndexStatus::Damaged(err.clone());
        }
        self.invalidate_links();
        self.set_toast(match &outcome.error {
            Some(err) => format!("embedding 索引：{err}"),
            None => summary,
        });
        true
    }

    // --- 虚拟视图（保存的搜索） ----------------------------------------------

    /// (Re)load `<vault>/.runenote/views.json` for the open vault. Called on vault
    /// install and vault switch, so two vaults never see each other's views.
    pub fn load_views_for_vault(&mut self) {
        self.active_view_id = None;
        self.view_results.clear();
        self.view_results_for = None;
        // A form bound to the old vault's views must not survive a switch.
        self.views_form = ViewsForm::default();
        let Some(root) = self.vault.as_ref().map(|v| v.root.clone()) else {
            self.views_store = None;
            return;
        };
        if self.defer_config_saves && !crate::app::headless_scene_run() {
            // v0.6.1 startup-io: the SMB read runs on a worker; `poll_views_load`
            // installs it (empty on a missing/corrupt file, as the inline path).
            self.views_store = None;
            self.start_views_load(&root);
            return;
        }
        let store = crate::views::ViewsStore::load(&root)
            .unwrap_or_else(|_| crate::views::ViewsStore::new(&root));
        self.views_store = Some(store);
    }

    /// The saved views of the open vault (empty without a vault).
    pub fn saved_views(&self) -> &[crate::views::View] {
        self.views_store.as_ref().map(|s| s.views()).unwrap_or(&[])
    }

    /// The view whose results are on screen, if any.
    pub fn active_view(&self) -> Option<&crate::views::View> {
        let id = self.active_view_id.as_deref()?;
        self.views_store.as_ref()?.find_by_id(id)
    }

    /// Results of saved view `id` (`SAVED_VIEW_RESULT_LIMIT` rels, newest first). The
    /// active view's results are cached; anything else is computed on demand.
    pub fn view_results(&mut self, id: &str) -> Vec<String> {
        if self.view_results_for.as_deref() == Some(id) {
            return self.view_results.clone();
        }
        let Some(view) = self.views_store.as_ref().and_then(|s| s.find_by_id(id)).cloned() else {
            return Vec::new();
        };
        let results = self.compute_view_results(&view);
        if self.active_view_id.as_deref() == Some(id) {
            self.view_results = results.clone();
            self.view_results_for = Some(id.to_string());
        }
        results
    }

    /// Apply one saved view to the open vault's notes. Read-only.
    ///
    /// v0.4.3 perf: borrow bodies straight out of `body_cache` instead of cloning
    /// all 90 MB via `cached_bodies()`, and use the allocation-free borrowed
    /// matcher in `views` (B5: 1.1–1.2s -> 7–20ms for CJK queries, 177ms worst ASCII).
    fn compute_view_results(&mut self, view: &crate::views::View) -> Vec<String> {
        if self.vault.is_none() {
            return Vec::new();
        }
        let needs_body = !view.query.trim().is_empty() || view.tags.as_ref().is_some_and(|t| !t.is_empty());
        let spec = crate::views::ViewSpec::User(view.clone());
        if !needs_body {
            let Some(v) = self.vault.as_ref() else { return Vec::new() };
            return crate::views::apply_view_borrowed(&spec, &v.notes, &[], SAVED_VIEW_RESULT_LIMIT);
        }
        let unreadable = self.ensure_body_cache();
        // Narrow the matcher scan with the persistent index: a note can only match when,
        // for every term, its title/path or its body contains that term. Notes outside
        // the candidate set are handed over without a body and are rejected by the same
        // exact matcher, so results stay identical. Skipped when tag filters are set
        // (they read frontmatter from every body).
        let terms: Vec<String> =
            view.query.split_whitespace().map(|t| t.to_lowercase()).collect();
        let narrowed = if view.tags.as_ref().map_or(true, |t| t.is_empty()) && !terms.is_empty() {
            self.view_candidate_rels(&terms)
        } else {
            None
        };
        let Some(v) = self.vault.as_ref() else { return Vec::new() };
        let cache = &self.body_cache;
        let bodies: Vec<(&str, &str)> = v
            .notes
            .iter()
            .filter(|n| !unreadable.contains(&n.rel))
            .filter(|n| narrowed.as_ref().map_or(true, |c| c.contains(&n.rel)))
            .filter_map(|n| {
                cache
                    .get(n.rel.as_str())
                    .map(|entry| (n.rel.as_str(), entry.body.as_str()))
            })
            .collect();
        crate::views::apply_view_borrowed(&spec, &v.notes, &bodies, SAVED_VIEW_RESULT_LIMIT)
    }

    /// Candidate rels for a saved view's query terms (see [`Self::compute_view_results`]):
    /// intersection over terms of (title/path contains OR body contains). `None` when the
    /// index is unavailable, so the caller keeps the old full scan.
    fn view_candidate_rels(&mut self, terms: &[String]) -> Option<std::collections::HashSet<String>> {
        let root = self.vault.as_ref()?.root.clone();
        let generation = self.vault_generation;
        if !self.ensure_search_worker() {
            return None;
        }
        let mut candidates: Option<std::collections::HashSet<String>> = None;
        for term in terms {
            let in_body = {
                let notes = self.vault.as_ref()?.notes.as_slice();
                let worker = self.search_worker.as_mut()?;
                worker.notes_matching_blocking(&root, generation, notes, term)?
            };
            let v = self.vault.as_ref()?;
            let set: std::collections::HashSet<String> = v
                .notes
                .iter()
                .filter(|n| {
                    in_body.contains(&n.rel)
                        || n.title.to_lowercase().contains(term.as_str())
                        || n.rel.to_lowercase().contains(term.as_str())
                })
                .map(|n| n.rel.clone())
                .collect();
            candidates = Some(match candidates {
                None => set,
                Some(prev) => prev.intersection(&set).cloned().collect(),
            });
        }
        candidates
    }

    /// Open a saved view: it becomes the active one and its results are computed now.
    pub fn open_saved_view(&mut self, id: &str) -> bool {
        let Some(view) = self.views_store.as_ref().and_then(|s| s.find_by_id(id)).cloned() else {
            self.set_toast("视图不存在");
            return false;
        };
        self.active_view_id = Some(id.to_string());
        self.view_results_for = None;
        self.view_results.clear();
        let results = self.view_results(id);
        self.set_toast(format!("视图「{}」：{} 篇", view.name, results.len()));
        true
    }

    /// Stop filtering by a saved view (results are dropped, the store is untouched).
    pub fn clear_active_view(&mut self) {
        self.active_view_id = None;
        self.view_results.clear();
        self.view_results_for = None;
    }

    /// Add a saved view and persist `views.json` (0600, atomic). Returns its new id.
    pub fn add_saved_view(
        &mut self,
        name: &str,
        query: &str,
        folder: Option<String>,
        tags: Option<Vec<String>>,
    ) -> Result<String, String> {
        let Some(store) = self.views_store.as_mut() else {
            return Err("没有打开的 vault".into());
        };
        let view = crate::views::View {
            id: String::new(),
            name: name.to_string(),
            query: query.to_string(),
            folder,
            tags,
        };
        store.add(view).map_err(|e| match e {
            crate::views::AddError::EmptyName => "视图名称不能为空".to_string(),
            crate::views::AddError::DuplicateName => "已有同名视图".to_string(),
        })?;
        let id = store.find_by_name(name.trim()).map(|v| v.id.clone()).unwrap_or_default();
        store.save().map_err(|e| format!("保存视图失败：{e}"))?;
        self.set_toast(format!("已保存视图「{}」", name.trim()));
        Ok(id)
    }

    /// Replace a saved view and persist. The stored id stays stable.
    pub fn update_saved_view(&mut self, id: &str, view: crate::views::View) -> Result<(), String> {
        let Some(store) = self.views_store.as_mut() else {
            return Err("没有打开的 vault".into());
        };
        store.update(id, view).map_err(|e| match e {
            crate::views::UpdateError::NotFound => "视图不存在".to_string(),
            crate::views::UpdateError::EmptyName => "视图名称不能为空".to_string(),
            crate::views::UpdateError::DuplicateName => "已有同名视图".to_string(),
        })?;
        store.save().map_err(|e| format!("保存视图失败：{e}"))?;
        self.view_results_for = None;
        self.view_results.clear();
        if self.active_view_id.as_deref() == Some(id) {
            let results = self.view_results(id);
            self.set_toast(format!("视图已更新：{} 篇", results.len()));
        }
        Ok(())
    }

    /// Delete a saved view and persist. The active view is cleared when it was this one.
    pub fn remove_saved_view(&mut self, id: &str) -> bool {
        let Some(store) = self.views_store.as_mut() else { return false };
        let removed = store.remove(id);
        if removed.is_none() {
            return false;
        }
        if let Err(e) = store.save() {
            self.set_toast(format!("保存视图失败：{e}"));
            return false;
        }
        if self.active_view_id.as_deref() == Some(id) {
            self.clear_active_view();
        }
        self.view_results_for = None;
        self.set_toast("已删除视图");
        true
    }

    // --- 视图表单（侧栏新建 / 编辑 / 删除） ----------------------------------

    /// Open the sidebar form in create mode with empty fields.
    pub fn views_form_open_new(&mut self) {
        if self.views_store.is_none() {
            self.set_toast("没有打开的 vault");
            return;
        }
        self.views_form = ViewsForm { open: true, ..ViewsForm::default() };
    }

    /// Open the sidebar form pre-filled with the view `id` for editing.
    pub fn views_form_open_edit(&mut self, id: &str) {
        let Some(view) = self.views_store.as_ref().and_then(|s| s.find_by_id(id)).cloned() else {
            self.set_toast("视图不存在");
            return;
        };
        let tags = view.tags.as_ref().map(|t| t.join(", ")).unwrap_or_default();
        self.views_form = ViewsForm {
            open: true,
            editing: Some(view.id),
            name: TextEdit::new(&view.name),
            query: TextEdit::new(&view.query),
            folder: TextEdit::new(view.folder.as_deref().unwrap_or("")),
            tags: TextEdit::new(&tags),
            error: None,
            delete_armed: false,
        };
    }

    /// Close the form and drop its scratch state.
    pub fn views_form_close(&mut self) {
        self.views_form = ViewsForm::default();
    }

    /// Read the form fields (name, query, folder, tags) after trimming.
    fn views_form_values(&self) -> (String, String, Option<String>, Option<Vec<String>>) {
        let name = self.views_form.name.text.trim().to_string();
        let query = self.views_form.query.text.trim().to_string();
        let folder = self.views_form.folder.text.trim().to_string();
        let folder = (!folder.is_empty()).then_some(folder);
        let tags: Vec<String> = self
            .views_form
            .tags
            .text
            .split([',', '，'])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect();
        let tags = (!tags.is_empty()).then_some(tags);
        (name, query, folder, tags)
    }

    /// Validate and save the form: creates a view when `editing` is `None`, otherwise
    /// replaces that view in place (its id stays stable). On success the form closes;
    /// on failure it stays open with the message in `views_form.error`.
    pub fn views_form_submit(&mut self) {
        if !self.views_form.open {
            return;
        }
        let (name, query, folder, tags) = self.views_form_values();
        let editing = self.views_form.editing.clone();
        let outcome = match &editing {
            Some(id) => {
                let view = crate::views::View {
                    id: id.clone(),
                    name,
                    query,
                    folder,
                    tags,
                };
                self.update_saved_view(id, view)
            }
            None => self.add_saved_view(&name, &query, folder, tags).map(|_| ()),
        };
        match outcome {
            Ok(()) => {
                let was_edit = editing.is_some();
                self.views_form = ViewsForm::default();
                if was_edit && self.active_view_id != editing {
                    self.set_toast("视图已保存");
                }
            }
            Err(e) => {
                self.views_form.error = Some(e);
            }
        }
    }

    /// Two-step delete of the view being edited: the first call arms the button, the
    /// second removes the view and closes the form. Returns `true` when it was deleted.
    pub fn views_form_delete(&mut self) -> bool {
        let Some(id) = self.views_form.editing.clone() else { return false };
        if !self.views_form.delete_armed {
            self.views_form.delete_armed = true;
            return false;
        }
        if self.remove_saved_view(&id) {
            self.views_form = ViewsForm::default();
            true
        } else {
            self.views_form.error = Some("删除视图失败".to_string());
            false
        }
    }
}

/// File stem of a vault-relative note path (fallback title for a note the vault
/// snapshot does not know about).
fn note_title(rel: &str) -> String {
    Path::new(rel).file_stem().and_then(|s| s.to_str()).unwrap_or(rel).to_string()
}

pub fn create_default_vault(root: &Path) -> std::io::Result<()> {
    fs::create_dir_all(root)?;
    let welcome = root.join("欢迎.md");
    if !welcome.exists() {
        fs::write(
            &welcome,
            "# 欢迎使用 RuneNote\n\n这是一个兼容 Obsidian 的纯 Markdown vault：笔记就是磁盘上的 `.md` 文件，用别的编辑器也能改。\n\n- AI / 同步 / 通知 / 更新源：`⌘,` 打开设置，或改应用目录里的 `config.json`\n- MCP 服务器：设置 → MCP，或 `mcp.json`\n- 技能（Skills）：设置 → Skills，或 `skills/*.md`、`skills/<name>/SKILL.md`\n- 自动更新：设置 → 关于\n\n继续阅读 [[使用说明]]。\n",
        )?;
    }
    let guide = root.join("使用说明.md");
    if !guide.exists() {
        fs::write(
            &guide,
            "# 使用说明\n\n## 快捷键\n\n- ⌘K 命令面板\n- ⌘O 快速切换\n- ⌘D 每日笔记\n- ⌘E 编辑 / 预览切换\n- ⌘S 保存\n- ⌘, 设置\n\n## 自定义（文件就是接口）\n\n- 应用数据目录：设置 → 关于 里显示的路径（`RUNENOTE_APP_DIR` 可覆盖）\n- `config.json`：AI（base_url / api_key / model / max_tokens）、同步、Telegram、Git、更新源、左右栏宽度\n- `mcp.json`：MCP 服务器列表（设置 → MCP 可增删改、测试连接）\n- `skills/`：`<slug>.md` 或 `<slug>/SKILL.md`，启用后正文会拼进 AI 系统提示词\n- vault：本目录的 Markdown 文件，任意编辑器可改\n\n返回 [[欢迎]]。\n",
        )?;
    }
    Ok(())
}

/// Flat visible tree rows for the sidebar: directories then notes, honouring expansion.
pub enum TreeRow {
    Dir { rel: String, depth: usize, expanded: bool },
    Note { rel: String, title: String, depth: usize },
}

/// File-tree rows ordered by [`TreeSort`] (#8): directories stay alphabetical, notes are either
/// alphabetical by title or newest-modified first. At most `limit` rows are returned plus
/// whether more rows were cut off (#65); the walk stops as soon as the limit is reached, so a
/// huge vault stays cheap per frame.
pub fn tree_rows_page(v: &Vault, sort: TreeSort, limit: usize) -> (Vec<TreeRow>, bool) {
    let index = v.tree_index();
    let mut rows = Vec::new();
    let mut truncated = false;
    #[allow(clippy::too_many_arguments)]
    fn visit(
        parent: &str,
        depth: usize,
        v: &Vault,
        index: &vault::TreeIndex,
        sort: TreeSort,
        limit: usize,
        rows: &mut Vec<TreeRow>,
        truncated: &mut bool,
    ) {
        if *truncated {
            return;
        }
        if let Some(ds) = index.dir_children.get(parent) {
            for d in ds {
                if rows.len() >= limit {
                    *truncated = true;
                    return;
                }
                let expanded = v.expanded_dirs.contains(d);
                rows.push(TreeRow::Dir { rel: d.clone(), depth, expanded });
                if expanded {
                    visit(d, depth + 1, v, index, sort, limit, rows, truncated);
                }
            }
        }
        let notes = match sort {
            TreeSort::Name => index.notes_by_name.get(parent),
            TreeSort::Recent => index.notes_by_recent.get(parent),
        };
        if let Some(positions) = notes {
            for &i in positions {
                if rows.len() >= limit {
                    *truncated = true;
                    return;
                }
                let n = &v.notes[i];
                rows.push(TreeRow::Note { rel: n.rel.clone(), title: n.title.clone(), depth });
            }
        }
    }
    visit("", 0, v, index, sort, limit, &mut rows, &mut truncated);
    (rows, truncated)
}

/// Fingerprint of the externally editable MCP/skills files: `mcp.json` (missing counts too) and
/// every `.md` file under `skills/` (relative path + mtime + size, so additions, deletions and
/// renames are all visible). Used to reload them when another program edits them (#32).
pub fn mcp_skills_signature(app_dir: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    fn stamp(path: &Path) -> (u64, u64) {
        let meta = fs::metadata(path).ok();
        let mtime = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        (mtime, meta.as_ref().map(|m| m.len()).unwrap_or(0))
    }
    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    let mcp = mcp_path(app_dir);
    if mcp.exists() {
        let (mtime, len) = stamp(&mcp);
        entries.push(("mcp.json".to_string(), mtime, len));
    } else {
        entries.push(("mcp.json (missing)".to_string(), 0, 0));
    }
    let skills = skills_dir(app_dir);
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64, u64)>) {
        let Ok(read) = fs::read_dir(dir) else { return };
        for entry in read.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("md") {
                let rel = path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let (mtime, len) = stamp(&path);
                out.push((rel, mtime, len));
            }
        }
    }
    walk(&skills, &skills, &mut entries);
    entries.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hasher);
    hasher.finish()
}

/// Cheap fingerprint of the vault contents (relative path + mtime + size of every `.md`), used to
/// notice edits made by other programs (#76). Ignores hidden entries like [`vault::scan`].
pub fn scan_signature(root: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64, u64)>) {
        let Ok(read) = fs::read_dir(dir) else { return };
        for entry in read.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue };
            if vault::is_ignored_component(name) {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("md") {
                let rel = path
                    .strip_prefix(root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let meta = fs::metadata(&path).ok();
                let mtime = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0);
                let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                out.push((rel, mtime, len));
            }
        }
    }
    walk(root, root, &mut entries);
    entries.sort();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tree_rows_tests {
    use super::*;

    #[test]
    fn fixture_tree_shows_nested_note_when_folder_expanded() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/vault");
        let (notes, dirs) = vault::scan(&root);
        let mut expanded = BTreeSet::new();
        for d in &dirs { if !d.contains('/') { expanded.insert(d.clone()); } }
        let v = Vault { root, notes, dirs, expanded_dirs: expanded, ..Default::default() };
        let rows = tree_rows_page(&v, TreeSort::Name, usize::MAX).0;
        let labels: Vec<String> = rows.iter().map(|r| match r {
            TreeRow::Dir { rel, .. } => format!("D:{rel}"),
            TreeRow::Note { rel, .. } => format!("N:{rel}"),
        }).collect();
        assert!(labels.iter().any(|l| l == "N:文件夹/嵌套.md"), "{labels:?}");
    }

    /// P1-3: the Recent order comes from the scanned `NoteMeta.mtime`, never from a
    /// per-frame `fs::metadata`. Deleting the files after the scan must not change it
    /// (the old implementation re-stat'ed every note and fell back to the title order).
    #[test]
    fn recent_sort_reads_scanned_mtime_without_touching_disk() {
        let root = std::env::temp_dir().join(format!("runenote-tree-mtime-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.md"), "a").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(root.join("b.md"), "b").unwrap();
        let (notes, dirs) = vault::scan(&root);
        let v = Vault { root: root.clone(), notes, dirs, expanded_dirs: BTreeSet::new(), ..Default::default() };
        let titles = |rows: Vec<TreeRow>| -> Vec<String> {
            rows.into_iter()
                .filter_map(|r| match r {
                    TreeRow::Note { title, .. } => Some(title),
                    _ => None,
                })
                .collect()
        };
        let first = titles(tree_rows_page(&v, TreeSort::Recent, usize::MAX).0);
        assert_eq!(first, vec!["b", "a"], "newest note first");
        fs::remove_file(root.join("a.md")).unwrap();
        fs::remove_file(root.join("b.md")).unwrap();
        let second = titles(tree_rows_page(&v, TreeSort::Recent, usize::MAX).0);
        assert_eq!(second, first, "no per-frame stat: removing the files changes nothing");
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod ui_robust_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-ui-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_with_vault(name: &str) -> (PathBuf, AppState) {
        let root = tmp(name);
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let s = AppState::setup(app_dir, Some(vault_dir));
        (root, s)
    }

    /// Wait for the shell's queued snapshot writes (v0.6.1 startup-io: a cold scan
    /// hands the JSON encode + write to a worker, so tests that read the cache back
    /// must let it land first).
    fn drain_vault_cache_save(s: &mut AppState) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while (s.vault_cache_save.is_some() || s.vault_cache_save_next.is_some())
            && std::time::Instant::now() < deadline
        {
            s.poll_vault_cache_save();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    /// A GUI-shell state whose first cold scan has fully persisted its snapshot.
    fn warmed_shell(app_dir: PathBuf, vault_dir: PathBuf) -> AppState {
        let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
        s.flush_pending_vault();
        drain_vault_cache_save(&mut s);
        s
    }

    // #87 atomic config write: no temp file survives, content is complete.
    #[test]
    fn config_write_is_atomic_and_leaves_no_temp_files() {
        let dir = tmp("atomic");
        let mut cfg = Config::default();
        cfg.theme = ThemePref::Dark;
        save_config(&dir, &cfg).unwrap();
        let leftovers: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left behind: {leftovers:?}");
        assert_eq!(load_config(&dir), cfg);
        let _ = fs::remove_dir_all(&dir);
    }

    // #87 a failed write must never truncate the config that is already on disk.
    #[cfg(unix)]
    #[test]
    fn config_write_failure_keeps_previous_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("atomic-fail");
        let mut cfg = Config::default();
        cfg.theme = ThemePref::Dark;
        save_config(&dir, &cfg).unwrap();
        let before = fs::read_to_string(config_path(&dir)).unwrap();

        let mut broken = Config::default();
        broken.theme = ThemePref::Light;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        let res = save_config(&dir, &broken);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(res.is_err(), "write into a read-only dir must fail");
        assert_eq!(fs::read_to_string(config_path(&dir)).unwrap(), before);
        assert_eq!(load_config(&dir).theme, ThemePref::Dark);
        let _ = fs::remove_dir_all(&dir);
    }

    // #8 sorting the tree by "recently modified" puts the newest note first.
    #[test]
    fn tree_rows_recent_sort_puts_the_newest_note_first() {
        let root = tmp("sort");
        fs::write(root.join("old.md"), "old").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(root.join("new.md"), "new").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(root.join("newest.md"), "newest").unwrap();
        let (notes, dirs) = vault::scan(&root);
        let v = Vault { root: root.clone(), notes, dirs, expanded_dirs: BTreeSet::new(), ..Default::default() };

        let titles = |rows: Vec<TreeRow>| -> Vec<String> {
            rows.into_iter()
                .filter_map(|r| match r {
                    TreeRow::Note { title, .. } => Some(title),
                    _ => None,
                })
                .collect()
        };
        let by_name = titles(tree_rows_page(&v, TreeSort::Name, usize::MAX).0);
        assert_eq!(by_name, vec!["new", "newest", "old"], "name order is alphabetical");
        let by_recent = titles(tree_rows_page(&v, TreeSort::Recent, usize::MAX).0);
        assert_eq!(by_recent, vec!["newest", "new", "old"], "recent order is newest first");
        assert_eq!(TreeSort::Name.toggled(), TreeSort::Recent);
        assert_eq!(TreeSort::Recent.toggled(), TreeSort::Name);
        let _ = fs::remove_dir_all(&root);
    }

    // #8 toggling from state flips the sort and toasts the new mode.
    #[test]
    fn toggle_tree_sort_switches_between_name_and_recent() {
        let (root, mut s) = state_with_vault("toggle-sort");
        assert_eq!(s.tree_sort, TreeSort::Name);
        s.toggle_tree_sort();
        assert_eq!(s.tree_sort, TreeSort::Recent);
        assert!(s.toast.as_deref().unwrap_or("").contains("最近修改"));
        s.toggle_tree_sort();
        assert_eq!(s.tree_sort, TreeSort::Name);
        let _ = fs::remove_dir_all(&root);
    }

    // #71 the shell state paints first; the vault scan runs when asked.
    #[test]
    fn deferred_vault_scan_runs_on_demand() {
        let root = tmp("defer");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();

        let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
        assert!(s.vault.is_none(), "shell state must not scan the vault yet");
        assert!(s.vault_pending.is_some());
        assert!(s.tabs.is_empty());

        assert!(s.flush_pending_vault(), "first call performs the scan");
        let v = s.vault.as_ref().expect("vault loaded");
        assert_eq!(v.notes.len(), 1);
        assert!(s.vault_pending.is_none());
        assert!(!s.flush_pending_vault(), "second call is a no-op");
        let _ = fs::remove_dir_all(&root);
    }

    // #69/#61: stepping the first-screen scan in small budgets keeps the vault unset and
    // records progress; finishing installs it, clears the session and logs the timing.
    #[test]
    fn incremental_scan_reports_progress_then_completes() {
        let root = tmp("scan-steps");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..3 {
            fs::write(vault_dir.join(format!("n{i}.md")), "# n\n").unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir));
        let path = s.vault_pending.clone().unwrap();
        s.start_vault_scan(&path).unwrap();

        assert!(!s.step_vault_scan(1), "one entry cannot finish the walk");
        assert!(s.vault.is_none(), "the vault is installed only when the walk finishes");
        let session = s.scan_session.as_ref().expect("scan still running");
        assert_eq!(session.found(), 1);
        assert!(session.progress_label().contains("已 1 个文件"), "{}", session.progress_label());
        assert!(s.last_scan.is_none(), "no summary before the walk finishes");

        while !s.step_vault_scan(usize::MAX) {}
        assert!(s.scan_session.is_none(), "progress state is cleared on completion");
        assert!(s.scan_started.is_none());
        let v = s.vault.as_ref().expect("vault installed");
        assert_eq!(v.notes.len(), 3);
        let summary = s.last_scan.expect("timing recorded");
        assert_eq!(summary.notes, 3);
        let log = fs::read_to_string(crate::log::log_path(&app_dir)).unwrap();
        assert!(log.contains(&format!("scan 3 notes in {} ms", summary.ms)), "{log}");
        let _ = fs::remove_dir_all(&root);
    }

    // Lane 3: a warm start installs the cached metadata immediately (no scan session)
    // and the background rescan then reconciles external adds/removes.
    #[test]
    fn warm_vault_cache_installs_immediately_then_rescan_merges_changes() {
        let root = tmp("warm-cache");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();

        // First run: the cold scan also fills the cache.
        let mut first = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        first.flush_pending_vault();
        drain_vault_cache_save(&mut first);
        assert!(
            matches!(crate::vault_cache::load(&app_dir, &vault_dir), crate::vault_cache::CacheLoad::Hit(_)),
            "a finished scan persists the snapshot"
        );

        // Between runs b.md disappears and c.md appears.
        fs::remove_file(vault_dir.join("b.md")).unwrap();
        fs::write(vault_dir.join("c.md"), "# C\n").unwrap();

        let mut second = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        let path = second.vault_pending.clone().unwrap();
        second.begin_vault_load(&path).unwrap();
        assert!(second.scan_session.is_none(), "warm start never blocks on a walk");
        assert!(second.vault_rescan.is_some(), "a reconciling rescan runs in the background");
        let rels = |s: &AppState| -> Vec<String> {
            s.vault.as_ref().unwrap().notes.iter().map(|n| n.rel.clone()).collect()
        };
        assert_eq!(rels(&second), vec!["a.md".to_string(), "b.md".to_string()], "stale cache paints first");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while second.vault_rescan.is_some() && std::time::Instant::now() < deadline {
            second.poll_vault_rescan();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(rels(&second), vec!["a.md".to_string(), "c.md".to_string()], "rescan merged the changes");
        // The merged result is persisted for the next start (on a worker).
        while second.vault_cache_save.is_some() {
            second.poll_vault_cache_save();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(matches!(crate::vault_cache::load(&app_dir, &vault_dir), crate::vault_cache::CacheLoad::Hit(_)));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_vault_cache_falls_back_to_the_full_scan() {
        let root = tmp("corrupt-cache");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();

        let mut first = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        first.flush_pending_vault();
        drain_vault_cache_save(&mut first);
        let cache = crate::vault_cache::cache_path(&app_dir, &vault_dir);
        fs::write(&cache, b"{broken").unwrap();

        let mut second = AppState::setup_shell(app_dir, Some(vault_dir));
        let path = second.vault_pending.clone().unwrap();
        second.begin_vault_load(&path).unwrap();
        assert!(second.scan_session.is_some(), "an untrusted cache is ignored");
        assert!(second.vault_rescan.is_none());
        while !second.step_vault_scan(usize::MAX) {}
        assert_eq!(second.vault.as_ref().unwrap().notes.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn vault_switch_discards_the_old_vaults_rescan_and_its_cache() {
        let root = tmp("switch-rescan");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("a.md"), "# A\n").unwrap();
        fs::write(b.join("b.md"), "# B\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();

        // Warm the cache for vault A.
        let mut first = AppState::setup_shell(app_dir.clone(), Some(a.clone()));
        first.flush_pending_vault();
        drain_vault_cache_save(&mut first);
        use crate::vault_cache::CacheLoad;
        assert!(matches!(crate::vault_cache::load(&app_dir, &a), CacheLoad::Hit(_)));
        assert!(matches!(crate::vault_cache::load(&app_dir, &b), CacheLoad::Miss | CacheLoad::Invalid(_)));

        let mut s = AppState::setup_shell(app_dir, Some(a.clone()));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load(&path).unwrap();
        assert!(s.vault_rescan.is_some());
        s.switch_vault(&b).unwrap();
        assert!(s.vault_rescan.is_none(), "the old rescan is dropped on switch");
        assert_eq!(s.vault.as_ref().unwrap().root, b, "the new vault is installed");
        assert_eq!(s.vault.as_ref().unwrap().notes.len(), 1);
        assert_eq!(s.vault.as_ref().unwrap().notes[0].rel, "b.md", "no notes leak from vault A");
        assert!(!s.poll_vault_rescan());
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: the warm cache is read/parsed on a worker; the UI only
    /// polls it in and then starts the reconciling rescan.
    #[test]
    fn deferred_vault_load_reads_the_cache_off_thread_then_installs() {
        use crate::vault_cache::CacheLoad;
        let root = tmp("deferred-load");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..30 {
            fs::write(vault_dir.join(format!("n{i:02}.md")), format!("# n{i}\n")).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        // First run fills the cache (the write lands on a worker).
        warmed_shell(app_dir.clone(), vault_dir.clone());
        assert!(matches!(crate::vault_cache::load(&app_dir, &vault_dir), CacheLoad::Hit(_)));

        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load_deferred(&path).unwrap();
        assert!(s.vault.is_none(), "the cache read is deferred, not done inline");
        assert!(s.vault_cache_load.is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.vault.is_none() && std::time::Instant::now() < deadline {
            // Poll only the cache-load task here: polling the rescan in the same tick can
            // consume its fast result before this assertion, which is a test race, not a
            // product bug.
            s.poll_vault_cache_load();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.vault.as_ref().expect("installed by poll").notes.len(), 30);
        assert!(s.vault_rescan.is_some(), "install starts the reconciling rescan");
        assert!(s.vault_cache_load.is_none());
        // The startup timeline is in the log, not just the total.
        let log = fs::read_to_string(crate::log::log_path(&app_dir)).unwrap_or_default();
        assert!(log.contains("startup: cache load") && log.contains("startup: install"), "{log}");
        let _ = fs::remove_dir_all(&root);
    }

    /// A corrupt cache on the deferred path falls back to the budgeted walk exactly
    /// like the blocking path.
    #[test]
    fn deferred_vault_load_falls_back_on_a_corrupt_cache() {
        let root = tmp("deferred-corrupt");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        warmed_shell(app_dir.clone(), vault_dir.clone());
        fs::write(crate::vault_cache::cache_path(&app_dir, &vault_dir), b"{broken").unwrap();

        let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load_deferred(&path).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.scan_session.is_none() && std::time::Instant::now() < deadline {
            s.poll_startup_work(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(s.scan_session.is_some(), "an untrusted cache starts the walk");
        assert!(s.vault_rescan.is_none());
        while !s.step_vault_scan(usize::MAX) {}
        assert_eq!(s.vault.as_ref().unwrap().notes.len(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: the link-graph preload is warmed on a worker after
    /// install; the graph is still available once polled in.
    #[test]
    fn link_preload_is_deferred_but_installs_when_polled() {
        let root = tmp("deferred-preload");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..80 {
            fs::write(vault_dir.join(format!("n{i:02}.md")), format!("# n{i}\n\nlinks [[n00]]\n")).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        // Fill the link cache synchronously through the headless path.
        let mut first = AppState::setup(app_dir.clone(), Some(vault_dir.clone()));
        assert!(first.ensure_links());
        drop(first);

        let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load(&path).unwrap();
        assert!(s.link_preload.is_some(), "preload is queued, not run inline");
        assert!(s.link_graph.is_none(), "nothing installed on the UI thread");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.link_preload.is_some() && std::time::Instant::now() < deadline {
            s.poll_startup_work(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(s.link_graph.is_some(), "poll installs the preloaded graph");
        assert_eq!(s.link_graph_sig, s.vault_sig);
        assert!(!s.ensure_links(), "the preloaded graph is already fresh");
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: a vault switch drops the old vault's preload instead of
    /// letting its graph land in the new vault.
    #[test]
    fn vault_switch_discards_the_old_vaults_link_preload() {
        let root = tmp("switch-preload");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        for i in 0..40 {
            fs::write(a.join(format!("a{i:02}.md")), "# A\n\n[[a00]]\n").unwrap();
            fs::write(b.join(format!("b{i:02}.md")), "# B\n\n[[b00]]\n").unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut warm = AppState::setup(app_dir.clone(), Some(a.clone()));
        warm.ensure_links();
        drop(warm);
        // Both vaults have a persisted graph, so a preload for either can hit.
        let mut warm_b = AppState::setup(app_dir.clone(), Some(b.clone()));
        warm_b.ensure_links();
        drop(warm_b);

        let mut s = AppState::setup_shell(app_dir, Some(a.clone()));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load(&path).unwrap();
        assert!(s.link_preload.is_some());
        s.switch_vault(&b).unwrap();
        assert_eq!(s.link_preload.as_ref().map(|task| task.root.clone()), Some(b.clone()), "only the new vault's preload remains");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.link_preload.is_some() && std::time::Instant::now() < deadline {
            s.poll_startup_work(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.link_graph_sig, s.vault_sig, "graph belongs to the switched vault");
        let rels: Vec<String> = s.vault.as_ref().unwrap().notes.iter().map(|n| n.rel.clone()).collect();
        assert!(rels.iter().all(|r| r.starts_with("b")), "{rels:?}");
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: an install only arms the config write; `poll` persists it.
    #[test]
    fn install_defers_the_config_write_to_poll() {
        let root = tmp("deferred-config");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        warmed_shell(app_dir.clone(), vault_dir.clone());

        let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
        let path = s.vault_pending.clone().unwrap();
        reset_config_save_count();
        s.begin_vault_load(&path).unwrap();
        assert_eq!(config_save_count(), 0, "install must not write config.json inline");
        assert!(s.config_save_at.is_some(), "write is armed");
        assert!(!s.poll_config_save(10.0), "first poll stamps the debounce");
        assert!(!s.poll_config_save(10.1), "still inside the window");
        assert_eq!(config_save_count(), 0);
        assert!(s.poll_config_save(10.5), "settled: one write");
        assert_eq!(config_save_count(), 1);
        assert!(!s.poll_config_save(20.0));
        let _ = fs::remove_dir_all(&root);
    }

    /// v0.6.1 startup-smooth: a rescan's snapshot is serialized on its worker; the UI
    /// thread only queues the write and polls it.
    #[test]
    fn rescan_snapshot_write_runs_in_the_background() {
        use crate::vault_cache::CacheLoad;
        let root = tmp("rescan-save");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        warmed_shell(app_dir.clone(), vault_dir.clone());
        // Added after the cache was written but before the rescan starts: the walk
        // always sees it, so the merge path is deterministic.
        fs::write(vault_dir.join("new.md"), "# New\n").unwrap();

        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load(&path).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.vault_rescan.is_some() && std::time::Instant::now() < deadline {
            s.poll_vault_rescan();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(s.vault_rescan.is_none(), "rescan finished");
        assert!(s.vault_cache_save.is_some(), "the write was queued, not done inline");
        while s.vault_cache_save.is_some() {
            s.poll_vault_cache_save();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let CacheLoad::Hit(snapshot) = crate::vault_cache::load(&app_dir, &vault_dir) else {
            panic!("merged cache must be valid")
        };
        assert!(snapshot.notes.iter().any(|n| n.rel == "new.md"), "merged result persisted");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn set_toast_writes_redacted_line_to_the_app_log() {
        let (root, mut s) = state_with_vault("toast-log");
        let before = fs::read_to_string(crate::log::log_path(&s.app_dir)).unwrap_or_default();
        s.set_toast("同步失败 token=SUPERSECRET");
        let after = fs::read_to_string(crate::log::log_path(&s.app_dir)).unwrap();
        assert!(after.len() > before.len(), "toast must append to runenote.log");
        assert!(after.contains("toast: 同步失败 token=***"), "{after}");
        assert!(!after.contains("SUPERSECRET"), "secret must be redacted in the log: {after}");
        assert_eq!(s.toast.as_deref(), Some("同步失败 token=***"));
        let _ = fs::remove_dir_all(&root);
    }

    // #61: the log line and the inline label share one summary value.
    #[test]
    fn scan_summary_formats_the_log_line_and_label() {
        let summary = ScanSummary { notes: 12, ms: 34 };
        assert_eq!(summary.log_line(), "scan 12 notes in 34 ms");
        assert_eq!(summary.label(), "扫描 12 条 · 34 ms");
    }

    // #65: the page is a cap, and `truncated` says whether more rows exist.
    #[test]
    fn tree_pages_rows_and_reports_when_more_remain() {
        let root = tmp("tree-page");
        for i in 0..3 {
            fs::write(root.join(format!("n{i}.md")), "x").unwrap();
        }
        let (notes, dirs) = vault::scan(&root);
        let v = Vault { root: root.clone(), notes, dirs, expanded_dirs: BTreeSet::new(), ..Default::default() };

        let (all, truncated) = tree_rows_page(&v, TreeSort::Name, usize::MAX);
        assert_eq!(all.len(), 3);
        assert!(!truncated);

        let (page, truncated) = tree_rows_page(&v, TreeSort::Name, 2);
        assert_eq!(page.len(), 2);
        assert!(truncated, "two of three rows leaves more");
        let titles: Vec<String> = page
            .iter()
            .map(|r| match r {
                TreeRow::Note { title, .. } => title.clone(),
                TreeRow::Dir { rel, .. } => rel.clone(),
            })
            .collect();
        assert_eq!(titles, vec!["n0", "n1"]);

        let (exact, truncated) = tree_rows_page(&v, TreeSort::Name, 3);
        assert_eq!(exact.len(), 3);
        assert!(!truncated, "the limit is a cap, not a trigger");
        let _ = fs::remove_dir_all(&root);
    }

    // #65: the sidebar starts at one page and every 「显示更多」 adds another.
    #[test]
    fn tree_limit_starts_at_one_page_and_grows() {
        let (root, mut s) = state_with_vault("tree-page-state");
        assert_eq!(s.tree_limit, TREE_PAGE_SIZE);
        s.show_more_tree_rows();
        assert_eq!(s.tree_limit, TREE_PAGE_SIZE * 2);
        let _ = fs::remove_dir_all(&root);
    }

    // #46: 折叠全部清空展开集合、回到首页，但根目录/根笔记仍可见，重新展开即可恢复。
    #[test]
    fn collapse_all_tree_keeps_root_rows_and_expanding_restores() {
        let (root, mut s) = state_with_vault("collapse-all");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::create_dir_all(vault_dir.join("文件夹/子")).unwrap();
        fs::write(vault_dir.join("文件夹/子/嵌套.md"), "# 嵌套\n").unwrap();
        fs::write(vault_dir.join("根.md"), "# 根\n").unwrap();
        s.refresh_vault();
        {
            let v = s.vault.as_mut().unwrap();
            v.expanded_dirs.insert("文件夹".into());
            v.expanded_dirs.insert("文件夹/子".into());
        }
        s.tree_limit = TREE_PAGE_SIZE * 3;

        s.collapse_all_tree();
        {
            let v = s.vault.as_ref().unwrap();
            assert!(v.expanded_dirs.is_empty());
            assert_eq!(v.notes.len(), 2, "collapsing never deletes data");
            let rows = tree_rows_page(v, TreeSort::Name, usize::MAX).0;
            assert!(
                rows.iter().any(|r| matches!(r, TreeRow::Dir { rel, .. } if rel == "文件夹")),
                "root folder stays visible"
            );
            assert!(
                rows.iter().any(|r| matches!(r, TreeRow::Note { rel, .. } if rel == "根.md")),
                "root note stays visible"
            );
            assert!(
                !rows.iter().any(|r| matches!(r, TreeRow::Note { rel, .. } if rel == "文件夹/子/嵌套.md")),
                "nested note is folded away"
            );
        }
        assert_eq!(s.tree_limit, TREE_PAGE_SIZE, "back to the first page");

        s.vault.as_mut().unwrap().expanded_dirs.insert("文件夹".into());
        let rows = tree_rows_page(s.vault.as_ref().unwrap(), TreeSort::Name, usize::MAX).0;
        assert!(rows.iter().any(|r| matches!(r, TreeRow::Dir { rel, .. } if rel == "文件夹/子")));
        s.vault.as_mut().unwrap().expanded_dirs.insert("文件夹/子".into());
        let rows = tree_rows_page(s.vault.as_ref().unwrap(), TreeSort::Name, usize::MAX).0;
        assert!(rows.iter().any(|r| matches!(r, TreeRow::Note { rel, .. } if rel == "文件夹/子/嵌套.md")));
        let _ = fs::remove_dir_all(&root);
    }

    // #47: a successful move follows through tabs, last_note, vault and tree expansion.
    #[test]
    fn move_note_updates_tab_last_note_and_vault_state() {
        let (root, mut s) = state_with_vault("move-state");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::create_dir_all(vault_dir.join("项目/子")).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        let tab_id = s.active_tab().unwrap().id;
        s.open_note_menu("a.md");
        s.open_move_note("a.md");
        assert!(s.move_note_open && !s.note_menu_open, "picker replaces the note menu");
        assert_eq!(s.move_note_target.as_deref(), Some("a.md"));

        assert!(s.move_note_to("a.md", "项目/子"));
        assert!(!s.move_note_open, "picker closes after the move");
        assert!(s.toast.as_deref().unwrap_or("").contains("已移动到 项目/子/a.md"));
        let tab = s.tabs.iter().find(|t| t.id == tab_id).unwrap();
        assert_eq!(tab.note_path, "项目/子/a.md");
        assert_eq!(tab.title, "a");
        assert_eq!(s.config.last_note.as_deref(), Some("项目/子/a.md"));
        let v = s.vault.as_ref().unwrap();
        assert!(v.notes.iter().any(|n| n.rel == "项目/子/a.md"));
        assert!(!v.notes.iter().any(|n| n.rel == "a.md"));
        assert!(
            v.expanded_dirs.contains("项目") && v.expanded_dirs.contains("项目/子"),
            "destination folder is revealed"
        );
        assert!(vault_dir.join("项目/子/a.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    // #47: a same-name destination aborts the move and leaves tab + both files untouched.
    #[test]
    fn move_note_conflict_keeps_tab_and_both_files() {
        let (root, mut s) = state_with_vault("move-conflict");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::create_dir_all(vault_dir.join("归档")).unwrap();
        fs::write(vault_dir.join("a.md"), "源内容").unwrap();
        fs::write(vault_dir.join("归档/a.md"), "已有内容").unwrap();
        s.refresh_vault();
        s.open_note("a.md");

        assert!(!s.move_note_to("a.md", "归档"));
        assert!(s.toast.as_deref().unwrap_or("").contains("移动失败"));
        assert_eq!(s.active_tab().unwrap().note_path, "a.md");
        assert_eq!(fs::read_to_string(vault_dir.join("a.md")).unwrap(), "源内容");
        assert_eq!(fs::read_to_string(vault_dir.join("归档/a.md")).unwrap(), "已有内容");
        let _ = fs::remove_dir_all(&root);
    }

    // #47: an illegal or missing target fails without touching the open tab or the file.
    #[test]
    fn move_note_invalid_target_keeps_tab_unchanged() {
        let (root, mut s) = state_with_vault("move-invalid-state");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "x").unwrap();
        s.refresh_vault();
        s.open_note("a.md");

        for target in ["..", "不存在"] {
            assert!(!s.move_note_to("a.md", target));
            assert!(s.toast.as_deref().unwrap_or("").contains("移动失败"), "{target}");
            assert_eq!(s.active_tab().unwrap().note_path, "a.md");
            assert!(vault_dir.join("a.md").exists());
        }
        let _ = fs::remove_dir_all(&root);
    }

    // #47: an unsaved buffer is written to disk before the move, then follows the new path.
    #[test]
    fn move_dirty_note_saves_before_moving() {
        let (root, mut s) = state_with_vault("move-dirty");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::create_dir_all(vault_dir.join("归档")).unwrap();
        fs::write(vault_dir.join("草稿.md"), "# 草稿\n").unwrap();
        s.refresh_vault();
        s.open_note("草稿.md");
        s.set_mode(EditorMode::Edit);
        s.editor.text = "# 草稿\n未保存的内容\n".into();
        s.flush_editor_to_tab();
        assert!(s.active_tab().unwrap().dirty);

        assert!(s.move_note_to("草稿.md", "归档"));
        assert_eq!(s.active_tab().unwrap().note_path, "归档/草稿.md");
        assert!(!s.active_tab().unwrap().dirty, "saved before the move");
        assert_eq!(
            fs::read_to_string(vault_dir.join("归档/草稿.md")).unwrap(),
            "# 草稿\n未保存的内容\n"
        );
        assert!(!vault_dir.join("草稿.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    // #76 an external edit changes the vault signature, and the focus check refreshes.
    #[test]
    fn check_external_changes_refreshes_the_vault() {
        let (root, mut s) = state_with_vault("external");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        assert!(!s.check_external_changes(), "nothing changed yet");

        // Another program creates a note behind our back.
        fs::write(vault_dir.join("外部.md"), "# 外部\n").unwrap();
        s.request_focus_check();
        assert_eq!(s.focus_check_at, Some(f64::NEG_INFINITY));
        assert!(s.check_external_changes(), "new file must trigger a refresh");
        assert!(s.vault.as_ref().unwrap().notes.iter().any(|n| n.rel == "外部.md"));
        assert!(s.toast.as_deref().unwrap_or("").contains("外部修改"));
        assert!(!s.check_external_changes(), "signature is up to date again");

        // A dirty tab blocks the refresh so unsaved edits survive.
        s.open_note("外部.md");
        s.set_mode(EditorMode::Edit);
        s.editor.text = "unsaved".into();
        s.flush_editor_to_tab();
        fs::write(vault_dir.join("外部2.md"), "# 外部2\n").unwrap();
        assert!(!s.check_external_changes(), "dirty tabs must not be refreshed");
        assert!(s.vault.as_ref().unwrap().notes.iter().all(|n| n.rel != "外部2.md"));
        let _ = fs::remove_dir_all(&root);
    }

    // --- search / backlinks / body cache (#62 #64 #67 #70) --------------------

    #[test]
    fn search_config_defaults_and_clamps_max_hits() {
        let cfg = Config::default();
        assert_eq!(cfg.search.max_hits, 100);
        assert_eq!(cfg.search.effective_max_hits(), 100);
        // Configs written before `search` existed keep the default.
        let legacy: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.search, SearchConfig::default());

        let mut c = SearchConfig { max_hits: 0 };
        assert_eq!(c.effective_max_hits(), 1);
        c.max_hits = 250;
        assert_eq!(c.effective_max_hits(), 250);
        c.max_hits = 5000;
        assert_eq!(c.effective_max_hits(), 1000);
    }

    // --- search-smooth (v0.6.1 lane 1) -----------------------------------------

    fn hit(rel: &str) -> SearchHit {
        SearchHit {
            rel: rel.to_string(),
            title: rel.trim_end_matches(".md").to_string(),
            line: 1,
            snippet: rel.to_string(),
        }
    }

    #[test]
    fn stale_async_search_result_is_discarded() {
        let mut st = SearchState::default();
        st.pending_id = Some(9);
        st.searching = true;
        st.body_hits = vec![hit("old.md")];
        // An answer for an older request id must not replace what is on screen.
        assert!(!st.accept_outcome(8, Some(vec![hit("stale.md")])));
        assert_eq!(st.body_hits[0].rel, "old.md");
        assert!(st.searching, "still waiting for the newest answer");
        assert!(st.accept_outcome(9, Some(vec![hit("new.md")])));
        assert_eq!(st.body_hits[0].rel, "new.md");
        assert!(!st.searching);
        assert_eq!(st.pending_id, None);
    }

    #[test]
    fn search_cache_is_lru_and_bounded() {
        let mut st = SearchState::default();
        for i in 0..(SEARCH_CACHE_LEN + 3) {
            st.cache_put(&format!("q{i}"), 100, vec![hit(&format!("{i}.md"))]);
        }
        assert_eq!(st.cache.len(), SEARCH_CACHE_LEN);
        assert!(st.cache_get("q0", 100).is_none(), "oldest entry evicted");
        let newest = format!("q{}", SEARCH_CACHE_LEN + 2);
        assert!(st.cache_get(&newest, 100).is_some());
        // The hit cap is part of the key: a different max_hits is a miss.
        assert!(st.cache_get(&newest, 7).is_none());
        st.cache_clear();
        assert!(st.cache_get(&newest, 100).is_none());
    }

    #[test]
    fn render_cap_shows_one_page_and_grows_on_demand() {
        let mut st = SearchState::default();
        st.body_hits = (0..100).map(|i| hit(&format!("n{i}.md"))).collect();
        assert_eq!(st.visible_hits().len(), SEARCH_PAGE);
        st.show_more();
        assert_eq!(st.visible_hits().len(), SEARCH_PAGE * 2);
        st.show_more();
        assert_eq!(st.visible_hits().len(), SEARCH_PAGE * 3);
        st.show_more();
        assert_eq!(st.visible_hits().len(), 100, "never past the hits");
        st.show_more();
        assert_eq!(st.visible_hits().len(), 100);
        // New results reset the page.
        st.pending_id = Some(1);
        assert!(st.accept_outcome(1, Some(vec![hit("x.md")])));
        assert_eq!(st.visible_hits().len(), 1);
    }

    #[test]
    fn background_search_syncs_once_and_answers_off_the_ui_thread() {
        let (root, mut s) = state_with_vault("search-async");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha needle\n").unwrap();
        fs::write(vault_dir.join("b.md"), "beta needle\n").unwrap();
        s.refresh_vault();
        s.search.mode = SearchMode::Body;
        let ask = |s: &mut AppState, q: &str| -> usize {
            s.search.query = TextEdit::new(q);
            let started = std::time::Instant::now();
            s.submit_search_query();
            assert!(
                started.elapsed() < std::time::Duration::from_millis(500),
                "submitting {q:?} must not run the query on the UI thread"
            );
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while s.search.searching {
                assert!(std::time::Instant::now() < deadline, "worker never answered {q:?}");
                s.poll_search_results();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            s.search.body_hits.len()
        };
        assert_eq!(ask(&mut s, "needle"), 2);
        assert_eq!(ask(&mut s, "alpha"), 1);
        let stats = s.search_worker.as_ref().unwrap().stats();
        assert_eq!(stats.syncs(), 1, "one index sync for the whole generation");
        assert_eq!(stats.queries(), 2);
        // A repeated query comes from the LRU cache: no third worker request.
        s.search.query = TextEdit::new("needle");
        s.submit_search_query();
        assert!(!s.search.searching, "cache hit answers immediately");
        assert_eq!(s.search.body_hits.len(), 2);
        assert_eq!(stats.queries(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn search_warm_runs_before_the_first_query_and_after_a_save() {
        let (root, mut s) = state_with_vault("search-warm");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha needle\n").unwrap();
        fs::write(vault_dir.join("b.md"), "beta needle\n").unwrap();
        s.refresh_vault();
        s.search.mode = SearchMode::Body;
        assert!(s.search.warm_at.is_some(), "install/rescan schedules a warm-up");

        // The poll only queues the warm on the worker: it must not sync on the UI thread.
        let started = std::time::Instant::now();
        assert!(s.poll_search_warm(0.0), "the first poll starts the debounce");
        assert!(s.poll_search_warm(SEARCH_WARM_DEBOUNCE_SECS + 0.01), "the warm is queued");
        assert!(started.elapsed() < std::time::Duration::from_millis(500));
        let stats = s.search_worker.as_ref().unwrap().stats();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while stats.syncs() == 0 {
            assert!(std::time::Instant::now() < deadline, "warm never synced");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(stats.syncs(), 1);

        // The first query reuses the warm sync instead of syncing again.
        s.search.query = TextEdit::new("needle");
        s.submit_search_query();
        while s.search.searching {
            assert!(std::time::Instant::now() < deadline, "query never answered");
            s.poll_search_results();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.search.body_hits.len(), 2);
        assert_eq!(stats.syncs(), 1, "query after the warm does not sync again");

        // A save (same generation, new content) invalidates and re-warms the index.
        s.invalidate_search_sync();
        assert!(s.search.warm_at.is_some(), "save schedules a re-warm");
        assert!(s.poll_search_warm(1.0));
        assert!(s.poll_search_warm(1.0 + SEARCH_WARM_DEBOUNCE_SECS + 0.01));
        while stats.syncs() < 2 {
            assert!(std::time::Instant::now() < deadline, "save never re-warmed");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(stats.syncs(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn backlinks_are_computed_only_while_the_panel_shows_them() {
        let root = tmp("backlinks-lazy");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("目标.md"), "# 目标\n").unwrap();
        fs::write(vault_dir.join("来源.md"), "链接 [[目标]]\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup(app_dir, Some(vault_dir));
        s.right_tab = RightTab::Ai;
        s.open_note("目标.md");
        s.refresh_backlinks();
        assert!(s.backlinks.is_empty(), "hidden panel must not scan the vault");
        assert!(s.backlinks_stale, "the skipped refresh is remembered");

        s.right_tab = RightTab::Backlinks;
        s.recompute_backlinks();
        assert_eq!(
            s.backlinks.iter().map(|n| n.rel.as_str()).collect::<Vec<_>>(),
            vec!["来源.md"]
        );
        assert!(!s.backlinks_stale);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn large_vault_link_build_runs_in_background_and_polls_in() {
        let root = tmp("links-async");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..80 {
            fs::write(
                vault_dir.join(format!("n{i:02}.md")),
                format!("# n{i:02}\n\nlinks [[n00]]\n"),
            )
            .unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup(app_dir, Some(vault_dir));
        s.right_tab = RightTab::Backlinks;
        s.clear_links();
        let started = std::time::Instant::now();
        assert!(s.request_links_build(), "large vault starts a background build");
        assert!(s.link_building, "request must return without building synchronously");
        assert!(started.elapsed() < std::time::Duration::from_millis(200));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.link_building && std::time::Instant::now() < deadline {
            let _ = s.poll_link_build();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!s.link_building, "background build finishes");
        assert!(s.link_graph.is_some(), "poll installs the graph");
        assert_eq!(s.link_graph_sig, s.vault_sig, "graph matches the current vault");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.6 links-cache: a restart reuses the persisted graph (preloaded during the
    // vault scan) and `ensure_links` does not rebuild it.
    #[test]
    fn link_cache_survives_a_restart_and_preloads_at_vault_install() {
        let (root, mut s) = link_vault("links-cache-restart");
        s.clear_links();
        assert!(s.ensure_links());
        let before = s.link_graph.as_ref().unwrap().links_for_current("n05.md");
        drop(s);

        let mut s2 = AppState::setup(root.join("app"), Some(root.join("vault")));
        assert!(s2.link_graph.is_some(), "cache is preloaded by the vault scan");
        assert_eq!(s2.link_graph_sig, s2.vault_sig);
        let after = s2.link_graph.as_ref().unwrap().links_for_current("n05.md");
        assert_eq!(before, after);
        assert!(!s2.ensure_links(), "preloaded graph is already fresh");
        let _ = fs::remove_dir_all(&root);
    }

    fn link_vault(name: &str) -> (PathBuf, AppState) {
        let root = tmp(name);
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..80 {
            fs::write(
                vault_dir.join(format!("n{i:02}.md")),
                format!("# n{i:02}\n\nlinks [[n00]]\n"),
            )
            .unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        (root, AppState::setup(app_dir, Some(vault_dir)))
    }

    fn poll_links_until_done(s: &mut AppState) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.link_building && std::time::Instant::now() < deadline {
            let _ = s.poll_link_build();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!s.link_building, "background build finishes");
    }

    // L2 P1 (B2): invalidating while a build runs keeps the worker (no duplicate
    // build) and its stale result is dropped instead of installed.
    #[test]
    fn invalidate_links_keeps_the_running_build_and_drops_its_stale_result() {
        let (root, mut s) = link_vault("links-invalidate");
        s.right_tab = RightTab::Ai; // no automatic rebuild in this test
        s.clear_links();
        assert!(s.request_links_build());
        let task_before = Arc::as_ptr(s.link_task.as_ref().unwrap());
        s.invalidate_links();
        assert!(s.link_building, "in-flight build is kept");
        assert_eq!(
            Arc::as_ptr(s.link_task.as_ref().unwrap()),
            task_before,
            "same task slot, not a dropped one"
        );
        assert!(!s.request_links_build(), "no second build while one is running");
        poll_links_until_done(&mut s);
        assert!(s.link_graph.is_none(), "stale build must not be installed");
        assert!(s.link_graph_sig.is_none());

        // A fresh request builds again and installs the up-to-date graph.
        assert!(s.request_links_build());
        poll_links_until_done(&mut s);
        assert!(s.link_graph.is_some());
        assert_eq!(s.link_graph_sig, s.vault_sig);
        let _ = fs::remove_dir_all(&root);
    }

    // L2 P1 (B2): with the links panel visible, a stale result is followed by exactly
    // one fresh build instead of leaving the panel on 待更新.
    #[test]
    fn invalidate_links_rebuilds_for_the_visible_links_panel() {
        let (root, mut s) = link_vault("links-rebuild");
        s.right_tab = RightTab::Backlinks;
        s.clear_links();
        assert!(s.request_links_build());
        s.invalidate_links();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.link_graph.is_none() && std::time::Instant::now() < deadline {
            let _ = s.poll_link_build();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(s.link_graph.is_some(), "the panel gets a fresh graph");
        assert_eq!(s.link_graph_sig, s.vault_sig);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_vault_prunes_body_cache_for_deleted_notes() {
        let (root, mut s) = state_with_vault("cache-prune");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha\n").unwrap();
        fs::write(vault_dir.join("b.md"), "beta\n").unwrap();
        s.refresh_vault();

        s.search.mode = SearchMode::Body;
        s.search.query = TextEdit::new("alpha");
        s.refresh_search();
        // Body search now runs on the derived index; warm the linear body cache
        // explicitly to keep testing its pruning rules.
        let _ = s.ensure_body_cache();
        assert!(s.body_cache.contains_key("a.md"));
        assert!(s.body_cache.contains_key("b.md"));

        fs::remove_file(vault_dir.join("a.md")).unwrap();
        s.refresh_vault();
        assert!(!s.body_cache.contains_key("a.md"), "deleted note must leave the cache");
        assert!(s.body_cache.contains_key("b.md"), "existing note stays cached");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.5.1 lane A: `tree_index` is a cache of `notes`/`dirs` holding positions into the
    // note list. Warming it and then rescanning used to keep the stale positions: added
    // notes stayed hidden and deleted ones could index past the end of the new list.
    #[test]
    fn refresh_vault_invalidates_the_tree_index() {
        let (root, mut s) = state_with_vault("tree-index-refresh");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha\n").unwrap();
        fs::write(vault_dir.join("b.md"), "beta\n").unwrap();
        s.refresh_vault();

        // Read the warmed index exactly like the sidebar does, and check every stored
        // position still points at a live note.
        let indexed_rels = |s: &AppState| -> Vec<String> {
            let v = s.vault.as_ref().unwrap();
            let index = v.tree_index();
            let mut rels: Vec<String> = index
                .notes_by_name
                .values()
                .chain(index.notes_by_recent.values())
                .flatten()
                .map(|&i| {
                    assert!(
                        i < v.notes.len(),
                        "tree index position {i} is out of bounds for {} notes",
                        v.notes.len()
                    );
                    v.notes[i].rel.clone()
                })
                .collect();
            rels.sort();
            rels.dedup();
            rels
        };
        assert_eq!(indexed_rels(&s), vec!["a.md", "b.md"]);

        // Add a note: a stale index would still only know a/b.
        fs::write(vault_dir.join("c.md"), "gamma\n").unwrap();
        s.refresh_vault();
        assert_eq!(indexed_rels(&s), vec!["a.md", "b.md", "c.md"], "new note must be indexed");

        // Delete notes: stale positions would now be out of bounds.
        fs::remove_file(vault_dir.join("a.md")).unwrap();
        fs::remove_file(vault_dir.join("b.md")).unwrap();
        s.refresh_vault();
        assert_eq!(indexed_rels(&s), vec!["c.md"], "deleted notes must leave the index");
        let _ = fs::remove_dir_all(&root);
    }

    // L2 P1-1: warm search validates against the scan's NoteMeta.mtime instead of
    // stat-ing every note in the vault on each query.
    #[test]
    fn body_cache_does_not_stat_unchanged_notes_after_the_scan() {
        let (root, mut s) = state_with_vault("cache-no-stat");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha\n").unwrap();
        fs::write(vault_dir.join("b.md"), "beta\n").unwrap();
        s.refresh_vault();
        s.search.mode = SearchMode::Body;
        s.search.query = TextEdit::new("alpha");
        // Give the files an old, stable mtime and rescan: the cached bodies then match
        // the scan snapshot and must be trusted without touching the filesystem.
        for rel in ["a.md", "b.md"] {
            let file = fs::OpenOptions::new().write(true).open(vault_dir.join(rel)).unwrap();
            file.set_modified(std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
                .unwrap();
        }
        s.refresh_vault();
        // The index serves body search; the linear cache is checked directly here.
        let _ = s.ensure_body_cache(); // cold: reads both notes
        assert_eq!(s.body_cache.len(), 2);
        let before = body_cache_stat_count();
        let _ = s.ensure_body_cache();
        let _ = s.ensure_body_cache();
        assert_eq!(body_cache_stat_count() - before, 0, "warm reads must not stat the vault");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1, "body is still searched");
        let _ = fs::remove_dir_all(&root);
    }

    // L2 P1-1: a note whose scan mtime changed is still re-read (the cache is not
    // trusted blindly), so external edits picked up by a rescan are never stale.
    #[test]
    fn body_cache_rereads_a_note_whose_scan_mtime_changed() {
        let (root, mut s) = state_with_vault("cache-mtime");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha\n").unwrap();
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1);
        fs::OpenOptions::new()
            .write(true)
            .open(vault_dir.join("a.md"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        s.refresh_vault();
        s.search.mode = SearchMode::Body;
        s.search.query = TextEdit::new("alpha");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);

        fs::write(vault_dir.join("a.md"), "gamma\n").unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(vault_dir.join("a.md"))
            .unwrap()
            .set_modified(old + std::time::Duration::from_secs(5))
            .unwrap();
        s.refresh_vault();
        s.search.query = TextEdit::new("gamma");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1, "changed note must be re-read");
        s.search.query = TextEdit::new("alpha");
        s.refresh_search();
        assert!(s.search.body_hits.is_empty(), "stale body must not be served");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.3.5 L1: search reuses body_cache in place; results must equal the old
    // clone-everything path for Chinese, multi-word, empty, capped and oversized bodies.
    #[test]
    fn body_search_matches_old_clone_based_helper() {
        let (root, mut s) = state_with_vault("search-parity");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(
            vault_dir.join("中文.md"),
            "---\ntitle: 中文\n---\n第一行 紫水晶\n第二行 紫水晶 项目\n第三行 普通\n",
        )
        .unwrap();
        fs::write(vault_dir.join("mixed.md"), "Alpha beta\nbeta only\nALPHA BETA 一起\n").unwrap();
        fs::write(
            vault_dir.join("big.md"),
            format!("needle\n{}", "x".repeat(crate::search::MAX_BODY_SEARCH_BYTES)),
        )
        .unwrap();
        fs::write(vault_dir.join("empty.md"), "").unwrap();
        s.refresh_vault();

        // Independent copy of the pre-optimization logic: read every note and hand
        // owned (String, String) pairs to search_body.
        let old_logic = |s: &AppState, q: &str, max_hits: usize| {
            let v = s.vault.as_ref().unwrap();
            let mut bodies = Vec::new();
            for n in &v.notes {
                let Ok(c) = vault::read_note(&v.root, &n.rel) else { continue };
                bodies.push((n.rel.clone(), vault::split_frontmatter(&c).1.to_string()));
            }
            crate::search::search_body(&v.notes, &bodies, q, max_hits)
        };

        for (q, max_hits) in
            [("紫水晶", 100), ("紫水晶 项目", 100), ("alpha beta", 1), ("alpha beta", 0), ("", 100), ("nomatch", 100)]
        {
            s.search.mode = SearchMode::Body;
            s.search.query = TextEdit::new(q);
            s.config.search.max_hits = max_hits;
            s.refresh_search();
            assert_eq!(
                s.search.body_hits,
                old_logic(&s, q, s.config.search.effective_max_hits()),
                "query {q:?} max_hits {max_hits}"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn body_search_cache_refreshes_changed_notes_and_keeps_unchanged() {
        let (root, mut s) = state_with_vault("search-cache-refresh");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "alpha old\n").unwrap();
        fs::write(vault_dir.join("b.md"), "beta\n").unwrap();
        s.refresh_vault();
        s.search.mode = SearchMode::Body;
        // Body search is served by the persistent derived index, so it does not fill
        // the linear-scan body cache at all.
        s.search.query = TextEdit::new("alpha");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);
        assert!(s.body_cache.is_empty(), "body search is answered by the index");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);
        s.search.query = TextEdit::new("beta");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);

        // The linear fallback still keeps its mtime/size body-cache semantics.
        let unreadable = s.ensure_body_cache();
        assert_eq!(s.body_cache.len(), 2);
        assert_eq!(s.search_bodies("alpha", 100, &unreadable, None, None).len(), 1);

        // A rewritten note is re-read (index and cache) and the stale body is never
        // served again.
        fs::write(vault_dir.join("a.md"), "gamma new content\n").unwrap();
        s.search.query = TextEdit::new("gamma");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);
        assert_eq!(s.search.body_hits[0].rel, "a.md");
        s.search.query = TextEdit::new("alpha");
        s.refresh_search();
        assert!(s.search.body_hits.is_empty(), "stale body must not be served");
        let unreadable = s.ensure_body_cache();
        assert!(
            s.search_bodies("alpha", 100, &unreadable, None, None).is_empty(),
            "stale body must not be served by the linear path either"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // --- #63 preview render cache --------------------------------------------

    fn preview_key(rel: &str, mtime: u128, width: u32, dark: bool, source: &str) -> PreviewKey {
        PreviewKey {
            rel: rel.to_string(),
            mtime,
            width,
            theme: PreviewTheme::new(dark, 13.0, 17.5),
            expanded: false,
            source_hash: preview_source_hash(source),
        }
    }

    #[test]
    fn preview_cache_hits_identical_key_and_source() {
        let mut cache = PreviewCache::new();
        let key = preview_key("a.md", 1, 800, true, "# A");
        assert!(cache.get(&key, "# A").is_none(), "empty cache misses");
        cache.insert(key.clone(), "# A".into(), rune::el());
        assert!(cache.get(&key, "# A").is_some(), "same key + source hits");
        assert_eq!(cache.hits(), 1);
        assert_eq!(cache.misses(), 1);
        // Same key but a different source (hash collision) must never serve the old render.
        assert!(cache.get(&key, "# B").is_none());
    }

    #[test]
    fn preview_cache_invalidates_when_mtime_changes() {
        let mut cache = PreviewCache::new();
        let before = preview_key("a.md", 1, 800, true, "# A");
        cache.insert(before.clone(), "# A".into(), rune::el());
        assert!(cache.get(&before, "# A").is_some());

        let mut after_save = before.clone();
        after_save.mtime = 2;
        assert!(cache.get(&after_save, "# A").is_none(), "new mtime misses");
        cache.insert(after_save.clone(), "# A".into(), rune::el());
        assert!(cache.get(&after_save, "# A").is_some());
    }

    #[test]
    fn preview_cache_invalidates_on_theme_width_font_and_expand_changes() {
        let mut cache = PreviewCache::new();
        let base = preview_key("a.md", 1, 800, true, "# A");
        cache.insert(base.clone(), "# A".into(), rune::el());
        assert!(cache.get(&base, "# A").is_some());

        let mut light = base.clone();
        light.theme.dark = false;
        assert!(cache.get(&light, "# A").is_none(), "theme change misses");

        let mut wider = base.clone();
        wider.width = 801;
        assert!(cache.get(&wider, "# A").is_none(), "width change misses");

        let mut bigger = base.clone();
        bigger.theme.font_size_bits = 15.0f32.to_bits();
        assert!(cache.get(&bigger, "# A").is_none(), "font size change misses");

        let mut expanded = base.clone();
        expanded.expanded = true;
        assert!(cache.get(&expanded, "# A").is_none(), "查看全文 misses");
    }

    #[test]
    fn preview_cache_drops_deleted_notes_and_clears() {
        let mut cache = PreviewCache::new();
        let a = preview_key("a.md", 1, 800, true, "# A");
        let b = preview_key("b.md", 1, 800, true, "# B");
        cache.insert(a.clone(), "# A".into(), rune::el());
        cache.insert(b.clone(), "# B".into(), rune::el());
        assert_eq!(cache.len(), 2);

        cache.invalidate_rel("a.md");
        assert!(cache.get(&a, "# A").is_none(), "deleted note leaves the cache");
        assert!(cache.get(&b, "# B").is_some(), "other notes stay cached");

        cache.clear();
        assert!(cache.is_empty());
        assert!(cache.get(&b, "# B").is_none(), "clear drops everything");
    }

    #[test]
    fn preview_cache_is_bounded() {
        let mut cache = PreviewCache::with_capacity(2);
        for i in 0..3 {
            let source = format!("# {i}");
            let key = preview_key(&format!("{i}.md"), i, 800, true, &source);
            cache.insert(key, source, rune::el());
        }
        assert_eq!(cache.len(), 2, "old entries are evicted");
    }

    #[test]
    fn preview_cache_is_invalidated_by_save_refresh_and_vault_switch() {
        let (root, mut s) = state_with_vault("preview-inval");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.set_mode(EditorMode::Edit);
        s.editor.text = "# A changed\n".into();
        s.flush_editor_to_tab();

        let key = preview_key("a.md", 1, 800, true, "# A");
        s.preview_cache.borrow_mut().insert(key.clone(), "# A".into(), rune::el());
        assert!(s.save_active(), "save the dirty tab");
        assert!(
            s.preview_cache.borrow_mut().get(&key, "# A").is_none(),
            "saving a note drops its cached preview"
        );

        s.preview_cache.borrow_mut().insert(key.clone(), "# A".into(), rune::el());
        s.refresh_vault();
        assert!(s.preview_cache.borrow().is_empty(), "external refresh clears previews");

        s.preview_cache.borrow_mut().insert(key, "# A".into(), rune::el());
        let other = root.join("vault2");
        fs::create_dir_all(&other).unwrap();
        s.open_vault(&other).unwrap();
        assert!(s.preview_cache.borrow().is_empty(), "vault switch clears previews");
        let _ = fs::remove_dir_all(&root);
    }

    // --- plugins host ---------------------------------------------------------

    #[test]
    fn settings_sections_include_plugins() {
        assert_eq!(SettingsSection::ALL.len(), 7);
        assert!(SettingsSection::ALL.contains(&SettingsSection::Plugins));
        assert_eq!(SettingsSection::Plugins.label(), "插件");
        // Stable ASCII keys are unique and drive the reset/search element keys.
        let keys: Vec<&str> = SettingsSection::ALL.iter().map(|s| s.key()).collect();
        assert_eq!(keys, ["general", "ai", "sync", "notify", "git", "plugins", "about"]);
    }

    #[test]
    fn settings_default_to_general_and_search_starts_empty() {
        let (root, s) = state_with_vault("settings-default");
        assert_eq!(s.settings_section, SettingsSection::General);
        assert!(s.settings_search.text.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn settings_search_maps_keywords_to_sections() {
        assert_eq!(settings_search_matches("模型"), vec![SettingsSection::Ai]);
        assert_eq!(settings_search_matches("主题"), vec![SettingsSection::General]);
        assert_eq!(settings_search_matches("同步"), vec![SettingsSection::Sync]);
        assert_eq!(settings_search_matches("插件"), vec![SettingsSection::Plugins]);
        assert!(settings_search_matches("base url").contains(&SettingsSection::Ai));
        assert!(settings_search_matches("embedding").contains(&SettingsSection::Ai));
        assert!(settings_search_matches("hUb").contains(&SettingsSection::Sync), "case-insensitive");
        assert!(settings_search_matches("telegram").contains(&SettingsSection::Notify));
        assert!(settings_search_matches("配置文件").contains(&SettingsSection::General));
        assert!(settings_search_matches("更新").contains(&SettingsSection::About));
        assert!(settings_search_matches("   ").is_empty());
        assert!(settings_search_matches("不存在的设置词").is_empty());
        // Every section is reachable from its own first keyword.
        for sec in SettingsSection::ALL {
            let first = sec.search_terms().split_whitespace().next().unwrap();
            assert!(settings_search_matches(first).contains(&sec), "{first} should hit {sec:?}");
        }
    }

    #[test]
    fn settings_commands_open_and_target_each_section() {
        let (root, mut s) = state_with_vault("settings-commands");
        let expected = [
            ("settings-general", SettingsSection::General),
            ("settings-ai", SettingsSection::Ai),
            ("settings-sync", SettingsSection::Sync),
            ("settings-notify", SettingsSection::Notify),
            ("settings-git", SettingsSection::Git),
            ("settings-plugins", SettingsSection::Plugins),
            ("settings-about", SettingsSection::About),
        ];
        let ids: Vec<&str> = COMMANDS.iter().map(|(id, _, _)| *id).collect();
        for (id, sec) in expected {
            assert!(ids.contains(&id), "missing command {id}");
            s.settings_open = false;
            // A previous visit must not win over the command's own target.
            s.settings_section = SettingsSection::About;
            s.run_command(id);
            assert!(s.settings_open, "{id} should open settings");
            assert_eq!(s.settings_section, sec, "{id}");
        }
        // The plain command (and ⌘, in app.rs, via the same default) opens General.
        s.settings_section = SettingsSection::Ai;
        s.run_command("open-settings");
        assert_eq!(s.settings_section, SettingsSection::General);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reload_plugins_scans_and_toggle_persists_enabled_state() {
        let (root, mut s) = state_with_vault("plugins-reload");
        assert!(s.plugins.is_empty());

        let dir = crate::plugins::plugins_dir(&s.app_dir).join("demo");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("plugin.json"),
            r#"{"id":"demo","name":"Demo","version":"0.1.0","api":1,"types":["recipe"]}"#,
        )
        .unwrap();
        s.reload_plugins();
        assert_eq!(s.plugins.len(), 1);
        assert_eq!(s.plugins[0].id(), "demo");
        assert!(s.plugins[0].errors.is_empty());

        s.set_plugin_enabled("demo", true);
        assert!(crate::plugins::load_plugins_state(&s.app_dir).unwrap()
            .enabled
            .contains(&"demo".to_string()));
        s.set_plugin_enabled("demo", false);
        assert!(crate::plugins::load_plugins_state(&s.app_dir).unwrap().enabled.is_empty());
        assert!(s.toast.as_deref().unwrap_or("").contains("停用"));

        // A broken manifest still shows up (with its errors) instead of vanishing.
        fs::write(dir.join("plugin.json"), "{ not json").unwrap();
        s.reload_plugins();
        assert_eq!(s.plugins.len(), 1);
        assert!(!s.plugins[0].errors.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    // #32 MCP/Skills files edited outside the app reload on focus, and a vanished selection is cleared.
    #[test]
    fn reload_mcp_skills_detects_external_changes() {
        let (root, mut s) = state_with_vault("mcp-skills-reload");
        assert!(!s.reload_mcp_skills_if_changed(), "nothing changed since startup");

        // A new mcp.json appears behind our back.
        fs::write(
            mcp_path(&s.app_dir),
            r#"{"mcpServers":{"mock":{"command":"python3","args":["mock.py"]}}}"#,
        )
        .unwrap();
        assert!(s.reload_mcp_skills_if_changed());
        assert_eq!(s.mcp.len(), 1);
        assert_eq!(s.mcp[0].name, "mock");
        assert!(s.toast.as_deref().unwrap_or("").contains("重新加载"));
        assert!(!s.reload_mcp_skills_if_changed(), "signature is cached after a reload");

        // Editing mcp.json is picked up as well.
        fs::write(
            mcp_path(&s.app_dir),
            r#"{"mcpServers":{"other":{"command":"node","args":["server.js"]}}}"#,
        )
        .unwrap();
        assert!(s.reload_mcp_skills_if_changed());
        assert_eq!(s.mcp.len(), 1);
        assert_eq!(s.mcp[0].name, "other");

        // New flat and nested skill files show up.
        let dir = skills_dir(&s.app_dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("alpha.md"), "---\nname: Alpha\ndescription: d\n---\n\nA\n").unwrap();
        assert!(s.reload_mcp_skills_if_changed());
        assert!(s.skills.iter().any(|k| k.slug == "alpha"));
        fs::create_dir_all(dir.join("beta")).unwrap();
        fs::write(dir.join("beta/SKILL.md"), "---\nname: Beta\n---\n\nB\n").unwrap();
        assert!(s.reload_mcp_skills_if_changed());
        assert!(s.skills.iter().any(|k| k.slug == "beta"));

        // Deleting the selected skill clears the selection and its editor state.
        s.select_skill("beta");
        assert_eq!(s.skills_selected.as_deref(), Some("beta"));
        assert!(!s.skill_slug.text.is_empty());
        fs::remove_file(dir.join("beta/SKILL.md")).unwrap();
        assert!(s.reload_mcp_skills_if_changed());
        assert!(s.skills_selected.is_none());
        assert!(s.skill_slug.text.is_empty());
        assert!(s.skill_body.text.is_empty());
        assert!(!s.skill_enabled);
        assert!(!s.reload_mcp_skills_if_changed());
        let _ = fs::remove_dir_all(&root);
    }

    // #31 cached MCP test results are restored on startup without touching the config.
    #[test]
    fn mcp_test_cache_restores_status_on_setup() {
        let root = tmp("mcp-cache-restore");
        let app_dir = root.join("app");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(
            mcp_path(&app_dir),
            r#"{"mcpServers":{"cached":{"command":"python3","args":["cached.py"],"env":{"TOKEN":"hidden"}},"fresh":{"command":"node"}}}"#,
        )
        .unwrap();
        let summaries = BTreeMap::from([(
            "cached".to_string(),
            mcp::McpTestSummary { ok: true, tools: vec!["read_file".into()], elapsed_ms: 42, tested_at: 99 },
        )]);
        mcp::save_mcp_state(&mcp_state_path(&app_dir), &summaries).unwrap();

        let s = AppState::setup(app_dir, Some(vault_dir));
        let cached = s.mcp.iter().find(|x| x.name == "cached").unwrap();
        assert_eq!(cached.command, "python3");
        assert_eq!(cached.args, vec!["cached.py"]);
        assert_eq!(cached.env.get("TOKEN").map(String::as_str), Some("hidden"));
        assert_eq!(cached.status, McpStatus::Connected(vec!["read_file".into()]));
        assert_eq!(cached.last_ms, Some(42));
        let fresh = s.mcp.iter().find(|x| x.name == "fresh").unwrap();
        assert_eq!(fresh.status, McpStatus::Untested);
        assert_eq!(fresh.last_ms, None);
        let _ = fs::remove_dir_all(&root);
    }
    // --- #49 新建笔记自动命名 -------------------------------------------------

    #[test]
    fn auto_title_slug_turns_heading_into_safe_name() {
        assert_eq!(auto_title_slug("会议纪要"), "会议纪要");
        assert_eq!(auto_title_slug("My Note 1.0"), "My-Note-1-0");
        assert_eq!(auto_title_slug("  A/B:C  "), "A-B-C");
        assert_eq!(auto_title_slug("   "), "未命名");
        assert_eq!(auto_title_slug(".."), "未命名");
        assert_eq!(auto_title_slug("a  b"), "a-b");
    }

    #[test]
    fn first_hash_heading_extracts_only_first_line() {
        assert_eq!(first_hash_heading("# 标题\n\n正文"), Some("标题".to_string()));
        assert_eq!(first_hash_heading("# 标题 尾  \n第二行"), Some("标题 尾".to_string()));
        assert_eq!(first_hash_heading("### 不一级\n# 对的"), Some("对的".to_string()));
        assert_eq!(first_hash_heading("纯正文\n# 不算"), None);
        assert_eq!(first_hash_heading("#   "), None);
    }

    #[test]
    fn auto_rename_untitled_tab_renames_on_first_save_heading() {
        let root = std::env::temp_dir().join(format!("runenote-rename-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let app = root.join("app");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        let mut s = AppState::setup(app, Some(vault));
        s.config.auto_rename_untitled_notes = true;
        let rel = s.new_note().expect("note created");
        assert_eq!(rel, "未命名.md");
        let idx = s.active_tab.expect("new note is active");
        // 编辑首行并保存（同步编辑器文本，保存前会 flush）：应重命名为 会议纪要.md。
        s.tabs[idx].draft = "# 会议纪要\n\n内容\n".into();
        s.editor.text = s.tabs[idx].draft.clone();
        s.tabs[idx].dirty = true;
        s.save_tab_if_dirty(idx);
        assert!(
            s.tabs[idx].note_path == "会议纪要.md" || s.tabs[idx].note_path == "会议纪要-2.md",
            "note_path={:?}",
            s.tabs[idx].note_path
        );
        assert_eq!(
            s.tabs[idx].title,
            Path::new(&s.tabs[idx].note_path).file_stem().unwrap().to_str().unwrap()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_rename_untitled_tab_keeps_original_when_disabled() {
        let root = std::env::temp_dir().join(format!("runenote-rename2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let app = root.join("app");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        let mut s = AppState::setup(app, Some(vault));
        // 默认关：保存后仍叫 未命名.md
        let rel = s.new_note().expect("note created");
        let idx = s.active_tab.expect("new note is active");
        s.tabs[idx].draft = "# 标题\n\n内容\n".into();
        s.editor.text = s.tabs[idx].draft.clone();
        s.tabs[idx].dirty = true;
        s.save_tab_if_dirty(idx);
        assert_eq!(s.tabs[idx].note_path, rel);
        assert_eq!(s.tabs[idx].title, "未命名");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn auto_rename_untitled_tab_does_not_overwrite_existing() {
        let root = std::env::temp_dir().join(format!("runenote-rename3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let vault = root.join("vault");
        let app = root.join("app");
        std::fs::create_dir_all(&vault).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        // 预先建一个 会议纪要.md，自动命名应失败保持原名并 toast。
        std::fs::write(vault.join("会议纪要.md"), "# 既有\n").unwrap();
        let mut s = AppState::setup(app, Some(vault));
        s.config.auto_rename_untitled_notes = true;
        let rel = s.new_note().expect("note created");
        let idx = s.active_tab.expect("new note is active");
        s.tabs[idx].draft = "# 会议纪要\n\n内容\n".into();
        s.editor.text = s.tabs[idx].draft.clone();
        s.tabs[idx].dirty = true;
        s.save_tab_if_dirty(idx);
        assert_eq!(s.tabs[idx].note_path, rel, "冲突时保持原名");
        assert!(
            s.toast.as_deref().unwrap_or_default().contains("自动命名失败"),
            "应 toast 失败原因：{:?}",
            s.toast
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // #31 a finished test is written back; a corrupt cache is ignored and later rebuilt; deleted
    // servers are pruned on the next save.
    #[test]
    fn mcp_test_cache_persists_and_is_pruned() {
        let root = tmp("mcp-cache-persist");
        let app_dir = root.join("app");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(mcp_state_path(&app_dir), "{broken").unwrap();

        let mut s = AppState::setup(app_dir, Some(vault_dir));
        assert!(s.mcp.is_empty(), "corrupt cache must not affect startup");

        s.mcp.push(McpServer::new("mock", "python3", vec!["mock.py".into()], Default::default()));
        s.mcp_tasks.push(Arc::new(Mutex::new(Some(mcp::McpTestOutcome {
            name: "mock".into(),
            result: Ok(vec!["read_file".into()]),
            elapsed_ms: 9,
        }))));
        assert!(s.drain_mcp_tasks());
        let saved = mcp::load_mcp_state(&mcp_state_path(&s.app_dir));
        assert!(saved["mock"].ok);
        assert_eq!(saved["mock"].tools, vec!["read_file"]);
        assert_eq!(saved["mock"].elapsed_ms, 9);
        // The corrupt file was rebuilt as valid JSON.
        let text = fs::read_to_string(mcp_state_path(&s.app_dir)).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&text).is_ok());

        // Deleting the server prunes its cached entry on the next save.
        s.mcp.clear();
        s.persist_mcp();
        assert!(mcp::load_mcp_state(&mcp_state_path(&s.app_dir)).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    // #31 the cache stores summaries only: no env values, tokens, commands or error text.
    #[test]
    fn mcp_test_cache_never_stores_secrets() {
        let (root, mut s) = state_with_vault("mcp-cache-secret");
        let mut server = McpServer::new("mock", "python3", vec!["mock.py".into()], Default::default());
        server.env.insert("TOKEN".into(), "super-secret-token".into());
        s.mcp = vec![server];
        s.mcp_tasks.push(Arc::new(Mutex::new(Some(mcp::McpTestOutcome {
            name: "mock".into(),
            result: Err("Authorization: Bearer super-secret-token\nstderr: boom".into()),
            elapsed_ms: 3,
        }))));
        assert!(s.drain_mcp_tasks());
        let text = fs::read_to_string(mcp_state_path(&s.app_dir)).unwrap();
        for needle in ["super-secret-token", "Authorization", "stderr", "mock.py", "python3"] {
            assert!(!text.contains(needle), "cache leaked {needle:?}: {text}");
        }
        let saved = mcp::load_mcp_state(&mcp_state_path(&s.app_dir));
        assert!(!saved["mock"].ok);
        assert!(saved["mock"].tools.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_signature_tracks_file_contents() {
        let root = tmp("sig");
        assert_eq!(scan_signature(&root), scan_signature(&root.clone()));
        fs::write(root.join("a.md"), "one").unwrap();
        let first = scan_signature(&root);
        fs::write(root.join("a.md"), "one two three").unwrap();
        let second = scan_signature(&root);
        assert_ne!(first, second, "size/mtime change must alter the signature");
        fs::write(root.join(".hidden.md"), "ignored").unwrap();
        assert_eq!(scan_signature(&root), second, "hidden entries are ignored");
        let _ = fs::remove_dir_all(&root);
    }

    // #78 a brand new note leaves the caret in the editor.
    #[test]
    fn new_note_focuses_the_editor() {
        let (root, mut s) = state_with_vault("new-note-focus");
        s.editor.focused = false;
        let rel = s.new_note().expect("note created");
        assert!(s.editor.focused, "editor must take focus");
        assert_eq!(s.editor.focus, s.editor.text.len());
        assert_eq!(s.active_tab().unwrap().note_path, rel);
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit);
        let _ = fs::remove_dir_all(&root);
    }

    // #79 the note menu can copy a wikilink and the absolute path.
    #[test]
    fn copy_wikilink_and_path_text() {
        let (root, s) = state_with_vault("copy");
        assert_eq!(s.copy_wikilink_for("欢迎.md"), "[[欢迎]]");
        assert_eq!(s.copy_wikilink_for("文件夹/嵌套.md"), "[[嵌套]]");
        assert!(s.copy_path_for("欢迎.md").ends_with("欢迎.md"));
        assert!(s.copy_path_for("欢迎.md").starts_with(&root.to_string_lossy().to_string()));
        let _ = fs::remove_dir_all(&root);
    }

    // #80 "close others" / "close right" on the tab menu.
    #[test]
    fn close_other_tabs_and_close_right_keep_the_expected_tabs() {
        let (root, mut s) = state_with_vault("tabs");
        for name in ["a.md", "b.md", "c.md", "d.md"] {
            fs::write(s.vault.as_ref().unwrap().root.join(name), "# x\n").unwrap();
        }
        s.refresh_vault();
        for name in ["a.md", "b.md", "c.md", "d.md"] {
            s.open_note(name);
        }
        let ids: Vec<u64> = s.tabs.iter().map(|t| t.id).collect();
        assert_eq!(s.tabs.len(), 4);

        // Close everything to the right of "b".
        s.open_tab_menu(ids[1]);
        assert!(s.tab_menu_open);
        s.close_tabs_right(ids[1]);
        assert_eq!(s.tabs.iter().map(|t| t.note_path.clone()).collect::<Vec<_>>(), vec!["a.md", "b.md"]);
        assert!(!s.tab_menu_open, "menu closes after the action");

        // Then close the others, keeping only "b".
        s.open_tab_menu(ids[1]);
        s.close_other_tabs(ids[1]);
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.tabs[0].note_path, "b.md");
        assert_eq!(s.active_tab().unwrap().note_path, "b.md");
        let _ = fs::remove_dir_all(&root);
    }

    // #81 clearing the search resets the box and its hits.
    #[test]
    fn clear_search_resets_query_and_hits() {
        let (root, mut s) = state_with_vault("clear-search");
        fs::write(s.vault.as_ref().unwrap().root.join("n.md"), "紫水晶 body").unwrap();
        s.refresh_vault();
        s.search.mode = SearchMode::Body;
        s.search.query = TextEdit::new("紫水晶");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);

        s.search.query = TextEdit::new("找不到的词");
        s.refresh_search();
        assert!(s.search.body_hits.is_empty());

        s.clear_search();
        assert!(s.search.query.text.is_empty());
        assert!(s.search.body_hits.is_empty());
        assert!(s.search.pending_at.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // #82 / #83 focus mode and the shortcut cheat sheet.
    #[test]
    fn focus_mode_and_keys_help_toggle_from_state() {
        let (root, mut s) = state_with_vault("focus");
        assert!(!s.focus_mode);
        s.toggle_focus_mode();
        assert!(s.focus_mode);
        s.run_command("focus-mode");
        assert!(!s.focus_mode, "palette command toggles it back");
        s.run_command("focus-mode");
        assert!(s.focus_mode);

        assert!(!s.keys_help_open);
        s.run_command("keys-help");
        assert!(s.keys_help_open);
        s.close_keys_help();
        assert!(!s.keys_help_open);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_help_table_lists_the_main_shortcuts() {
        assert!(KEYS_HELP.len() >= 8);
        for expected in ["⌘K / ⌘P", "⌘O", "⌘S", "⌘E", "⌘\\", "⌘/", "Esc"] {
            assert!(
                KEYS_HELP.iter().any(|(k, _)| *k == expected),
                "missing shortcut {expected}"
            );
        }
        for (keys, what) in KEYS_HELP {
            assert!(!keys.is_empty() && !what.is_empty());
        }
        // Both new commands are reachable from the palette.
        let ids: Vec<&str> = COMMANDS.iter().map(|(id, _, _)| *id).collect();
        assert!(ids.contains(&"focus-mode"));
        assert!(ids.contains(&"keys-help"));
        assert!(ids.contains(&"tree-sort"));
    }

    // #84 the status bar reports the last save time.
    #[test]
    fn last_saved_time_is_recorded_after_save() {
        let (root, mut s) = state_with_vault("saved-at");
        assert_eq!(s.last_saved_label(), "尚未保存");
        let rel = s.new_note().unwrap();
        s.editor.text.push_str("正文\n");
        s.flush_editor_to_tab();
        assert!(s.save_active(), "dirty note saves ({rel})");
        let stamp = s.last_saved_at.clone().expect("save time recorded");
        assert_eq!(stamp.len(), 8, "HH:MM:SS, got {stamp}");
        assert!(stamp.chars().nth(2) == Some(':'));
        assert!(s.last_saved_label().starts_with("上次保存 "));
        let _ = fs::remove_dir_all(&root);
    }

    // #86 toasts are redacted before they reach the screen.
    #[test]
    fn toast_redacts_credentials() {
        let (root, mut s) = state_with_vault("toast-redact");
        s.set_toast("请求失败: api_key=sk-live-abcdef1234567890");
        let toast = s.toast.clone().unwrap();
        assert!(!toast.contains("abcdef1234567890"), "{toast}");
        assert!(toast.contains("api_key=***"), "{toast}");
        s.set_toast("同步完成");
        assert_eq!(s.toast.as_deref(), Some("同步完成"));
        let _ = fs::remove_dir_all(&root);
    }

    // #68 normal reloads/refreshes are toast-only; only startup, errors and updates log.
    #[test]
    fn normal_reload_and_refresh_do_not_write_log_noise() {
        let (root, mut s) = state_with_vault("log-noise");
        let app_dir = s.app_dir.clone();

        // A real MCP/Skills reload: the signature changes when a skill file appears.
        fs::create_dir_all(skills_dir(&app_dir)).unwrap();
        fs::write(skills_dir(&app_dir).join("demo.md"), "---\nname: Demo\n---\nbody\n").unwrap();
        assert!(s.reload_mcp_skills_if_changed(), "changed skills should reload");

        // A real external vault change.
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("new.md"), "# new\n").unwrap();
        assert!(s.check_external_changes(), "changed vault should refresh");

        let log = fs::read_to_string(crate::log::log_path(&app_dir)).unwrap_or_default();
        // #61 scan timing is an intended diagnostic line; no other normal reload/refresh noise.
        let noise: Vec<&str> = log
            .lines()
            .filter(|line| !line.contains(" scan ") || !line.contains(" notes in "))
            .collect();
        assert!(noise.is_empty(), "normal reload/refresh must not log: {noise:?}");
        let _ = fs::remove_dir_all(&root);
    }

    // #88 the crash notice names the log path and the app dir is one command away.
    #[test]
    fn app_dir_is_reachable_from_the_command_palette() {
        let ids: Vec<&str> = COMMANDS.iter().map(|(id, _, _)| *id).collect();
        assert!(ids.contains(&"open-app-dir"));
        assert!(
            filtered_commands("应用数据目录").iter().any(|c| c.0 == "open-app-dir"),
            "palette search should find the app-dir command"
        );
    }

    // --- P3: 剪贴板新建 / 复制当前笔记 ---------------------------------------

    #[test]
    fn commands_include_copy_note_and_new_from_clipboard() {
        let by_id: std::collections::BTreeMap<&str, (&str, &str)> =
            COMMANDS.iter().copied().map(|(id, label, shortcut)| (id, (label, shortcut))).collect();
        assert_eq!(by_id.get("copy-note"), Some(&("复制当前笔记 Markdown", "")));
        assert_eq!(
            by_id.get("new-from-clipboard"),
            Some(&("从剪贴板新建笔记", "⌘⇧V"))
        );
        let ids: Vec<&str> = COMMANDS.iter().map(|(id, _, _)| *id).collect();
        assert!(ids.contains(&"copy-note"));
        assert!(ids.contains(&"new-from-clipboard"));
    }

    #[test]
    fn keys_help_lists_clipboard_new_shortcut() {
        assert!(KEYS_HELP.iter().any(|(k, w)| *k == "⌘⇧V" && *w == "从剪贴板新建"));
    }

    #[test]
    fn run_command_copy_note_without_open_tab_toasts_and_queues_nothing() {
        let (root, mut s) = state_with_vault("copy-none");
        s.run_command("copy-note");
        assert_eq!(s.toast.as_deref(), Some("没有打开的笔记"));
        assert!(s.clipboard_copy.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_active_note_queues_editor_buffer_when_unsaved() {
        let (root, mut s) = state_with_vault("copy-buffer");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\nold\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        // 模拟未保存的编辑器缓冲。
        s.editor.text = "# A\n未保存的改动\n".into();
        let id = s.active_tab().unwrap().id;
        s.editor_tab = Some(id);
        s.tabs.iter_mut().find(|t| t.id == id).unwrap().mode = EditorMode::Edit;

        s.copy_active_note();
        assert_eq!(s.clipboard_copy.as_deref(), Some("# A\n未保存的改动\n"));
        assert!(s.toast.as_deref().unwrap_or("").contains("已复制当前笔记"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn copy_active_note_reads_disk_when_buffer_is_clean() {
        let (root, mut s) = state_with_vault("copy-disk");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n磁盘内容\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        // 编辑器缓冲与草稿同步，没有未保存改动：应读磁盘。
        assert_eq!(s.editor.text, "# A\n磁盘内容\n");

        s.copy_active_note();
        assert_eq!(s.clipboard_copy.as_deref(), Some("# A\n磁盘内容\n"));
        let _ = fs::remove_dir_all(&root);
    }

    // #24 reasoning blocks start collapsed, toggle independently and reset with the chat.
    #[test]
    fn reasoning_blocks_default_to_collapsed_and_toggle() {
        let mut ai = AiState::default();
        assert!(!ai.reasoning_expanded(0));
        ai.toggle_reasoning(0);
        assert!(ai.reasoning_expanded(0));
        assert!(!ai.reasoning_expanded(1), "blocks toggle independently");
        ai.toggle_reasoning(0);
        assert!(!ai.reasoning_expanded(0));

        let (root, mut s) = state_with_vault("reasoning-reset");
        s.ai.messages = vec![AiMessage::assistant("a").with_reasoning("r")];
        s.ai.toggle_reasoning(0);
        assert!(s.ai.reasoning_expanded(0));
        s.clear_ai();
        assert!(!s.ai.reasoning_expanded(0), "clear_ai drops the expansion state");
        let _ = fs::remove_dir_all(&root);
    }

    // AI 对话持久化：JSON roundtrip 保留 role/content/reasoning/error；error=false 时省略字段。
    #[test]
    fn ai_chats_file_roundtrip_keeps_messages() {
        let dir = tmp("ai-chat-roundtrip");
        let mut chats = BTreeMap::new();
        chats.insert(
            "文件夹/笔记.md".to_string(),
            vec![
                AiMessage::user("问题"),
                AiMessage::assistant("回答").with_reasoning("推理原文"),
                AiMessage::error("请求失败"),
            ],
        );
        save_ai_chats(&dir, &chats).unwrap();
        assert_eq!(load_ai_chats(&dir), chats);
        let text = fs::read_to_string(ai_chats_path(&dir)).unwrap();
        assert!(text.contains("\"role\": \"user\""), "{text}");
        assert!(text.contains("\"reasoning\": \"推理原文\""), "{text}");
        assert!(text.contains("\"error\": true"), "{text}");
        let user_json = serde_json::to_string(&AiMessage::user("x")).unwrap();
        assert!(!user_json.contains("error"), "error? is omitted when false: {user_json}");
        let _ = fs::remove_dir_all(&dir);
    }

    // 重启后 last_note 的对话从 ai-chats.json 恢复。
    #[test]
    fn ai_chat_is_restored_after_restart() {
        let root = tmp("ai-chat-restart");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        {
            let mut s = AppState::setup(app_dir.clone(), Some(vault_dir.clone()));
            s.open_note("a.md");
            s.ai.messages = vec![AiMessage::user("问"), AiMessage::assistant("答").with_reasoning("想")];
            s.flush_ai_chat();
        }
        let mut s = AppState::setup(app_dir, Some(vault_dir));
        s.open_note("a.md");
        assert_eq!(
            s.ai.messages,
            vec![AiMessage::user("问"), AiMessage::assistant("答").with_reasoning("想")]
        );
        let _ = fs::remove_dir_all(&root);
    }

    // 切到别的笔记再切回来，各自的对话都还在。
    #[test]
    fn ai_chat_follows_each_note_across_switches() {
        let (root, mut s) = state_with_vault("ai-chat-switch");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("a 的问题")];
        s.open_note("b.md");
        assert!(s.ai.messages.is_empty(), "b starts with a fresh chat");
        s.ai.messages = vec![AiMessage::assistant("b 的回答")];
        s.open_note("a.md");
        assert_eq!(s.ai.messages, vec![AiMessage::user("a 的问题")]);
        s.open_note("b.md");
        assert_eq!(s.ai.messages, vec![AiMessage::assistant("b 的回答")]);
        assert_eq!(load_ai_chats(&vault_dir).len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    // 笔记改名后对话跟着新 rel 走，不留在旧路径下。
    #[test]
    fn renaming_a_note_moves_its_chat() {
        let (root, mut s) = state_with_vault("ai-chat-rename");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("跟着改名走")];
        s.flush_ai_chat();
        assert_eq!(s.rename_note("a.md", "b"), Some("b.md".to_string()));
        let saved = load_ai_chats(&vault_dir);
        assert!(!saved.contains_key("a.md"), "{saved:?}");
        assert_eq!(saved.get("b.md"), Some(&vec![AiMessage::user("跟着改名走")]));
        assert_eq!(s.ai.messages, vec![AiMessage::user("跟着改名走")]);
        s.ai.messages.push(AiMessage::assistant("继续"));
        s.flush_ai_chat();
        assert_eq!(load_ai_chats(&vault_dir)["b.md"].len(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    // 清空只删当前笔记，其他笔记的对话不受影响。
    #[test]
    fn clear_ai_deletes_only_the_current_note_chat() {
        let (root, mut s) = state_with_vault("ai-chat-clear");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("a")];
        s.open_note("b.md");
        s.ai.messages = vec![AiMessage::user("b")];
        s.open_note("a.md");
        s.clear_ai();
        assert!(s.ai.messages.is_empty());
        let saved = load_ai_chats(&vault_dir);
        assert!(!saved.contains_key("a.md"), "{saved:?}");
        assert_eq!(saved.get("b.md"), Some(&vec![AiMessage::user("b")]));
        s.open_note("b.md");
        assert_eq!(s.ai.messages, vec![AiMessage::user("b")]);
        let _ = fs::remove_dir_all(&root);
    }

    // 损坏的 JSON（或单个坏条目）被安全忽略，不影响继续聊天。
    #[test]
    fn corrupt_ai_chats_file_is_ignored() {
        let (root, mut s) = state_with_vault("ai-chat-corrupt");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        fs::create_dir_all(ai_chats_path(&vault_dir).parent().unwrap()).unwrap();
        fs::write(ai_chats_path(&vault_dir), "{ not json").unwrap();
        assert!(load_ai_chats(&vault_dir).is_empty());
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("还能聊")];
        s.flush_ai_chat();
        assert_eq!(load_ai_chats(&vault_dir).get("a.md"), Some(&vec![AiMessage::user("还能聊")]));
        fs::write(
            ai_chats_path(&vault_dir),
            r#"{"a.md":[{"role":"user","content":"ok"}],"b.md":"broken"}"#,
        )
        .unwrap();
        let saved = load_ai_chats(&vault_dir);
        assert_eq!(saved.len(), 1, "one broken entry must not drop the rest: {saved:?}");
        assert_eq!(saved["a.md"][0].content, "ok");
        let _ = fs::remove_dir_all(&root);
    }

    // 文件 0600、原子写无 tmp 残留、每篇笔记最多 AI_CHAT_MAX_MESSAGES 条。
    #[cfg(unix)]
    #[test]
    fn ai_chats_file_is_private_and_capped_per_note() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp("ai-chat-private");
        let messages: Vec<AiMessage> = (0..AI_CHAT_MAX_MESSAGES + 5)
            .map(|i| AiMessage::user(format!("m{i:03}")))
            .collect();
        let mut chats = BTreeMap::new();
        chats.insert("a.md".to_string(), messages);
        save_ai_chats(&dir, &chats).unwrap();
        let store = ai_chats_path(&dir);
        assert_eq!(store, dir.join(".runenote").join("ai-chats.json"));
        let mode = fs::metadata(&store).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let saved = load_ai_chats(&dir);
        let got = &saved["a.md"];
        assert_eq!(got.len(), AI_CHAT_MAX_MESSAGES);
        assert_eq!(got.first().unwrap().content, "m005", "oldest are dropped");
        assert_eq!(got.last().unwrap().content, format!("m{:03}", AI_CHAT_MAX_MESSAGES + 4));
        let leftovers: Vec<String> = fs::read_dir(store.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "atomic write left temp files: {leftovers:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    // 正在进行的对话 flush 时同样执行上限，只保留最新的消息。
    #[test]
    fn flushing_a_long_chat_keeps_the_newest_messages() {
        let (root, mut s) = state_with_vault("ai-chat-cap");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages =
            (0..AI_CHAT_MAX_MESSAGES + 3).map(|i| AiMessage::user(format!("m{i:03}"))).collect();
        s.flush_ai_chat();
        let saved = load_ai_chats(&vault_dir);
        let got = &saved["a.md"];
        assert_eq!(got.len(), AI_CHAT_MAX_MESSAGES);
        assert_eq!(got.last().unwrap().content, format!("m{:03}", AI_CHAT_MAX_MESSAGES + 2));
        let _ = fs::remove_dir_all(&root);
    }

    // 没有活跃笔记时对话存到安全的空 key，重启后（仍无笔记）也能恢复。
    #[test]
    fn ai_chat_without_a_note_uses_the_unbound_key() {
        let (root, mut s) = state_with_vault("ai-chat-unbound");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        s.sync_ai_chat_to_active();
        s.ai.messages = vec![AiMessage::user("没有笔记也不丢")];
        s.flush_ai_chat();
        assert_eq!(
            load_ai_chats(&vault_dir).get(AI_CHAT_UNBOUND_KEY),
            Some(&vec![AiMessage::user("没有笔记也不丢")])
        );
        let app_dir = s.app_dir.clone();
        drop(s);
        let mut s = AppState::setup(app_dir, Some(vault_dir));
        s.sync_ai_chat_to_active();
        assert_eq!(s.ai.messages, vec![AiMessage::user("没有笔记也不丢")]);
        let _ = fs::remove_dir_all(&root);
    }

    // 对话文件在 vault 的隐藏目录里，且不会被当成笔记扫描。
    #[test]
    fn ai_chats_store_is_vault_scoped_and_ignored_by_the_scan() {
        let dir = tmp("ai-chat-vault-store");
        let mut chats = BTreeMap::new();
        chats.insert("a.md".to_string(), vec![AiMessage::user("共享对话")]);
        save_ai_chats(&dir, &chats).unwrap();
        assert_eq!(ai_chats_path(&dir), dir.join(".runenote").join("ai-chats.json"));
        assert!(dir.join(".runenote/ai-chats.json").is_file());
        assert_eq!(load_ai_chats(&dir), chats);
        // Even a .md dropped into the hidden store is not a vault note.
        fs::write(dir.join(".runenote/not-a-note.md"), "# hidden\n").unwrap();
        let (notes, dirs) = vault::scan(&dir);
        assert!(notes.iter().all(|n| !n.rel.starts_with(".runenote")), "{notes:?}");
        assert!(!dirs.iter().any(|d| d == ".runenote"), "{dirs:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    // 旧 app_dir/ai-chats.json 只迁进空 vault；已有新文件不覆盖，别的 vault 不继承。
    #[test]
    fn legacy_app_dir_chats_migrate_into_an_empty_vault_once() {
        let root = tmp("ai-chat-migrate");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let legacy: BTreeMap<String, Vec<AiMessage>> =
            BTreeMap::from([("a.md".to_string(), vec![AiMessage::user("旧对话")])]);
        fs::write(
            legacy_ai_chats_path(&app_dir),
            serde_json::to_string(&legacy).unwrap(),
        )
        .unwrap();

        let s = AppState::setup(app_dir.clone(), Some(vault_dir.clone()));
        assert_eq!(s.ai_chats, legacy);
        assert_eq!(load_ai_chats(&vault_dir), legacy);
        assert!(legacy_ai_chats_path(&app_dir).exists(), "旧文件迁走不删");

        // 新文件已存在：即使旧文件还有别的对话也不再覆盖。
        let newer: BTreeMap<String, Vec<AiMessage>> =
            BTreeMap::from([("b.md".to_string(), vec![AiMessage::user("新对话")])]);
        save_ai_chats(&vault_dir, &newer).unwrap();
        fs::write(
            legacy_ai_chats_path(&app_dir),
            serde_json::to_string(&legacy).unwrap(),
        )
        .unwrap();
        let s = AppState::setup(app_dir.clone(), Some(vault_dir.clone()));
        assert_eq!(s.ai_chats, newer);
        assert_eq!(load_ai_chats(&vault_dir), newer, "existing store wins");

        // 切到另一个空 vault 不继承 app_dir 的旧对话。
        let other = root.join("vault2");
        fs::create_dir_all(&other).unwrap();
        let mut s = AppState::setup(app_dir.clone(), Some(vault_dir.clone()));
        s.switch_vault(&other).unwrap();
        assert!(s.ai_chats.is_empty(), "{:?}", s.ai_chats);
        assert!(!ai_chats_path(&other).exists(), "no chats written into the other vault");
        let _ = fs::remove_dir_all(&root);
    }

    // 两个 vault 各存各的对话；切走再切回，原来的对话还在。
    #[test]
    fn switching_vaults_isolates_ai_chats_and_switching_back_restores() {
        let (root, mut s) = state_with_vault("ai-chat-vault-isolation");
        let v1 = s.vault.as_ref().unwrap().root.clone();
        fs::write(v1.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("vault1 问")];
        s.flush_ai_chat();

        let v2 = root.join("vault2");
        fs::create_dir_all(&v2).unwrap();
        fs::write(v2.join("a.md"), "# A2\n").unwrap();
        s.switch_vault(&v2).unwrap();
        assert!(s.ai.messages.is_empty(), "new vault starts empty: {:?}", s.ai.messages);
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::assistant("vault2 答")];
        s.flush_ai_chat();

        assert_eq!(load_ai_chats(&v1)["a.md"], vec![AiMessage::user("vault1 问")]);
        assert_eq!(load_ai_chats(&v2)["a.md"], vec![AiMessage::assistant("vault2 答")]);

        s.switch_vault(&v1).unwrap();
        assert_eq!(s.ai.messages, vec![AiMessage::user("vault1 问")]);
        assert_eq!(
            load_ai_chats(&v2)["a.md"],
            vec![AiMessage::assistant("vault2 答")],
            "switching back does not touch the other vault"
        );
        let _ = fs::remove_dir_all(&root);
    }

    // 延迟扫描的启动路径也在扫描前就从待打开 vault 读对话（v0.6.1：后台读，poll 安装）。
    #[test]
    fn deferred_setup_loads_chats_from_the_pending_vault() {
        let root = tmp("ai-chat-deferred");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let chats: BTreeMap<String, Vec<AiMessage>> =
            BTreeMap::from([("a.md".to_string(), vec![AiMessage::user("先读再扫")])]);
        save_ai_chats(&vault_dir, &chats).unwrap();
        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        assert!(s.vault.is_none(), "the scan is deferred");
        assert_eq!(s.ai_chats_root.as_deref(), Some(vault_dir.as_path()));
        assert!(s.ai_chats_load.is_some(), "the chat read is deferred, not inline");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.ai_chats_load.is_some() && std::time::Instant::now() < deadline {
            s.poll_startup_work(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.ai_chats, chats);
        assert!(s.flush_pending_vault());
        assert!(s.vault.is_some());
        let log = fs::read_to_string(crate::log::log_path(&app_dir)).unwrap_or_default();
        assert!(log.contains("startup: ai chats load"), "{log}");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.6.1 startup-io：后台读回来的旧对话只补空位，不覆盖读盘期间新产生的会话，
    // 也不会在读盘期间把不完整的 map 写回 vault。
    #[test]
    fn ai_chats_load_merges_under_a_conversation_created_meanwhile() {
        let root = tmp("ai-chat-load-race");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let chats: BTreeMap<String, Vec<AiMessage>> =
            BTreeMap::from([("a.md".to_string(), vec![AiMessage::user("磁盘上的旧对话")])]);
        save_ai_chats(&vault_dir, &chats).unwrap();

        let mut s = AppState::setup_shell(app_dir, Some(vault_dir.clone()));
        assert!(s.ai_chats_load.is_some());
        // User starts a conversation before the read lands.
        s.ai_chat_key = Some("b.md".to_string());
        s.ai.messages = vec![AiMessage::user("刚发的新消息")];
        s.flush_ai_chat();
        assert!(
            !load_ai_chats(&vault_dir).contains_key("b.md"),
            "a partial map must not be written while the read is in flight"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.ai_chats_load.is_some() && std::time::Instant::now() < deadline {
            s.poll_startup_work(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.ai_chats["a.md"], vec![AiMessage::user("磁盘上的旧对话")]);
        assert_eq!(s.ai_chats["b.md"], vec![AiMessage::user("刚发的新消息")]);
        assert_eq!(s.ai.messages, vec![AiMessage::user("刚发的新消息")], "the new chat is not clobbered");
        let on_disk = load_ai_chats(&vault_dir);
        assert!(on_disk.contains_key("a.md") && on_disk.contains_key("b.md"), "{on_disk:?}");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.6.1 startup-io：切换 vault 丢弃旧 vault 的后台对话读，新 vault 的对话为准。
    #[test]
    fn vault_switch_discards_the_old_vaults_ai_chats_load() {
        let root = tmp("switch-ai-chats-load");
        let a = root.join("a");
        let b = root.join("b");
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        let chats_a: BTreeMap<String, Vec<AiMessage>> =
            BTreeMap::from([("a.md".to_string(), vec![AiMessage::user("A 的对话")])]);
        let chats_b: BTreeMap<String, Vec<AiMessage>> =
            BTreeMap::from([("b.md".to_string(), vec![AiMessage::user("B 的对话")])]);
        save_ai_chats(&a, &chats_a).unwrap();
        save_ai_chats(&b, &chats_b).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();

        let mut s = AppState::setup_shell(app_dir, Some(a.clone()));
        assert!(s.ai_chats_load.is_some());
        s.switch_vault(&b).unwrap();
        assert!(s.ai_chats_load.is_none(), "the old read is dropped on switch");
        assert_eq!(s.ai_chats, chats_b);
        assert_eq!(s.ai_chats_root.as_deref(), Some(b.as_path()));
        s.poll_startup_work(0.0);
        s.poll_startup_work(0.1);
        assert_eq!(s.ai_chats, chats_b, "no stale result from the old vault lands");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.6.1 startup-io：views.json 在安装后由后台读，poll 安装；headless setup 仍是同步的。
    #[test]
    fn deferred_shell_loads_views_off_thread_then_installs() {
        let root = tmp("deferred-views");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut store = crate::views::ViewsStore::new(&vault_dir);
        store
            .add(crate::views::View {
                id: String::new(),
                name: "热点".to_string(),
                query: "rust".to_string(),
                folder: None,
                tags: None,
            })
            .unwrap();
        store.save().unwrap();

        // The synchronous setup reads views inline.
        let sync = AppState::setup(app_dir.clone(), Some(vault_dir.clone()));
        assert_eq!(sync.saved_views().len(), 1);
        drop(sync);

        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        assert!(s.flush_pending_vault());
        assert!(s.views_load.is_some(), "views read is deferred after install");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.views_load.is_some() && std::time::Instant::now() < deadline {
            s.poll_startup_work(0.0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(s.saved_views().len(), 1);
        assert_eq!(s.saved_views()[0].name, "热点");
        let log = fs::read_to_string(crate::log::log_path(&app_dir)).unwrap_or_default();
        assert!(log.contains("startup: views load"), "{log}");
        let _ = fs::remove_dir_all(&root);
    }

    // v0.6.1 startup-io：冷扫完成后快照写盘走后台队列，不再在 UI 线程 encode。
    #[test]
    fn cold_scan_queues_the_snapshot_write() {
        use crate::vault_cache::CacheLoad;
        let root = tmp("cold-scan-save");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..20 {
            fs::write(vault_dir.join(format!("n{i:02}.md")), format!("# n{i}\n")).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        assert!(matches!(crate::vault_cache::load(&app_dir, &vault_dir), CacheLoad::Miss));

        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir.clone()));
        let path = s.vault_pending.clone().unwrap();
        s.begin_vault_load(&path).unwrap();
        while !s.step_vault_scan(usize::MAX) {}
        assert!(s.vault.as_ref().unwrap().notes.len() == 20);
        assert!(s.vault_cache_save.is_some(), "the cold scan queues the write");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while s.vault_cache_save.is_some() && std::time::Instant::now() < deadline {
            s.poll_vault_cache_save();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(matches!(crate::vault_cache::load(&app_dir, &vault_dir), CacheLoad::Hit(_)));
        let _ = fs::remove_dir_all(&root);
    }

    // 没有任何 vault 时退回 app_dir，不 panic、不丢内存里的对话。
    #[test]
    fn ai_chat_without_a_vault_falls_back_to_the_app_dir() {
        let (root, mut s) = state_with_vault("ai-chat-no-vault");
        s.vault = None;
        s.vault_pending = None;
        s.config.vault_path = None;
        s.ai_chats_root = None;
        s.ai_chat_key = Some("a.md".to_string());
        s.ai.messages = vec![AiMessage::user("没有 vault")];
        s.flush_ai_chat();
        assert_eq!(load_ai_chats(&s.app_dir)["a.md"], vec![AiMessage::user("没有 vault")]);
        let _ = fs::remove_dir_all(&root);
    }

    // #24 the copy button copies the reasoning trace alone, never the answer text.
    #[test]
    fn copy_ai_reasoning_copies_only_the_trace() {
        let (root, mut s) = state_with_vault("copy-reasoning");
        s.ai.messages = vec![AiMessage::assistant("正文").with_reasoning("推理原文")];
        s.copy_ai_reasoning(0);
        assert_eq!(s.clipboard_copy.as_deref(), Some("推理原文"));
        assert!(s.toast.as_deref().unwrap_or("").contains("推理过程"));
        // Empty reasoning hides the control; calling the helper anyway is a no-op.
        s.clipboard_copy = None;
        s.ai.messages[0].reasoning.clear();
        s.copy_ai_reasoning(0);
        assert!(s.clipboard_copy.is_none());
        s.copy_ai_reasoning(9);
        assert!(s.clipboard_copy.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // #29 an empty conversation toasts and never writes the clipboard, even via the command.
    #[test]
    fn copy_ai_conversation_empty_toasts_and_skips_clipboard() {
        let (root, mut s) = state_with_vault("copy-chat-empty");
        s.copy_ai_conversation();
        assert_eq!(s.toast.as_deref(), Some("当前对话为空"));
        assert!(s.clipboard_copy.is_none());
        s.run_command("copy-ai-chat");
        assert!(s.clipboard_copy.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // #29 the command copies the role-headed Markdown (without reasoning) to the clipboard.
    #[test]
    fn copy_ai_conversation_queues_markdown() {
        let (root, mut s) = state_with_vault("copy-chat");
        s.ai.messages = vec![
            AiMessage::user("问题"),
            AiMessage::assistant("回答").with_reasoning("推理"),
        ];
        s.run_command("copy-ai-chat");
        let md = s.clipboard_copy.clone().expect("non-empty chat is queued");
        assert_eq!(md, "## User\n\n问题\n\n## Assistant\n\n回答");
        assert!(!md.contains("推理"));
        assert_eq!(s.toast.as_deref(), Some("已复制当前对话 Markdown"));
        let _ = fs::remove_dir_all(&root);
    }

    // L1 写回：回答以 Markdown 小节追加到当前草稿，标 dirty 后立即保存，原内容不丢。
    #[test]
    fn append_ai_message_to_note_writes_markdown_and_saves() {
        let (root, mut s) = state_with_vault("ai-append");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n原文\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("问"), AiMessage::assistant("## 回答\n\n- 一")];
        // v0.4.0: 「追加到笔记」 only builds a diff preview — the file stays byte-identical
        // until 「应用并保存」.
        assert!(s.append_ai_message_to_note(1));
        assert_eq!(
            fs::read_to_string(vault_dir.join("a.md")).unwrap(),
            "# A\n\n原文\n",
            "the preview must not touch the note"
        );
        assert_eq!(s.tabs[0].draft, "# A\n\n原文\n");
        let preview = s.pending_apply().expect("diff preview is staged").preview.clone();
        assert!(preview.summary_line().contains("追加到末尾"), "{}", preview.summary_line());
        assert_eq!(preview.removed_lines, 0, "nothing is removed: {}", preview.diff_text());
        assert!(preview.added_lines >= 3, "diff shows the added block: {}", preview.diff_text());
        assert!(preview.diff_text().contains("+## AI 回答"));

        // 「应用并保存」 writes through the normal save path.
        assert!(s.confirm_apply_preview());
        assert!(s.apply_preview.is_none(), "the preview is consumed");
        assert_eq!(s.tabs[0].draft, preview.proposed());
        assert!(s.tabs[0].draft.starts_with("# A\n\n原文\n\n## AI 回答\n\n"), "{}", s.tabs[0].draft);
        assert!(s.tabs[0].draft.ends_with("- 一\n"));
        assert!(!s.tabs[0].dirty, "apply goes through the normal save path");
        assert!(s.toast.as_deref().unwrap_or("").contains("已应用到"));
        assert_eq!(fs::read_to_string(vault_dir.join("a.md")).unwrap(), s.tabs[0].draft);

        // A second append keeps the original text and the first answer.
        s.ai.messages.push(AiMessage::assistant("第二条"));
        assert!(s.append_ai_message_to_note(2));
        assert!(s.confirm_apply_preview());
        let draft = &s.tabs[0].draft;
        assert!(draft.contains("原文"));
        assert!(draft.contains("- 一"));
        assert!(draft.contains("第二条"));
        let _ = fs::remove_dir_all(&root);
    }

    // L1 写回边界：空回答、错误消息、越界索引、没有打开笔记都安全提示，不改草稿。
    #[test]
    fn append_ai_message_handles_empty_error_and_no_note() {
        let (root, mut s) = state_with_vault("ai-append-edge");
        s.ai.messages = vec![AiMessage::assistant("答")];
        assert!(!s.append_ai_message_to_note(0));
        assert_eq!(s.toast.as_deref(), Some("没有打开的笔记，无法追加"));

        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::assistant("   "), AiMessage::error("boom")];
        assert!(!s.append_ai_message_to_note(0));
        assert!(s.toast.as_deref().unwrap_or("").contains("空"));
        assert!(!s.append_ai_message_to_note(1));
        assert!(s.toast.as_deref().unwrap_or("").contains("只能追加"));
        assert!(!s.append_ai_message_to_note(99));
        assert_eq!(s.tabs[0].draft, "# A\n");
        let _ = fs::remove_dir_all(&root);
    }

    // L2 kind：当前笔记的 frontmatter kind 进入 AI system prompt，普通笔记不追加。
    #[test]
    fn ai_system_prompt_follows_active_note_kind() {
        let (root, mut s) = state_with_vault("ai-kind");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("r.md"), "---\nkind: report\n---\n# R\n").unwrap();
        fs::write(vault_dir.join("p.md"), "# P\n").unwrap();
        s.refresh_vault();
        s.open_note("r.md");
        assert_eq!(s.active_kind(), "report");
        let report = s.ai_system_prompt_with_related(Some("# R"), None);
        assert!(report.contains("# Note Kind: report"), "{report}");
        assert!(report.contains("证据"), "{report}");

        s.open_note("p.md");
        assert_eq!(s.active_kind(), "note");
        let plain = s.ai_system_prompt_with_related(Some("# P"), None);
        assert!(!plain.contains("# Note Kind"), "{plain}");
        let _ = fs::remove_dir_all(&root);
    }

    // L2 检查：无笔记只 toast；有笔记时把 check-note 的 kind + hints 发成 AI 请求
    // （无 API Key 时走现有错误气泡，不触网）。
    #[test]
    fn send_ai_check_note_uses_kind_and_hints() {
        let (root, mut s) = state_with_vault("ai-check");
        s.send_ai_check_note();
        assert_eq!(s.toast.as_deref(), Some("没有打开的笔记"));
        assert!(s.ai.messages.is_empty());

        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("r.md"), "---\nkind: report\n---\n# R\n").unwrap();
        s.refresh_vault();
        s.open_note("r.md");
        // v0.4.0: with 发送前确认 on (the default) the action is only staged: no message,
        // no request.
        s.send_ai_check_note();
        assert!(s.ai.messages.is_empty(), "confirm before send: nothing may be sent yet");
        let pending = s.pending_ai().expect("check-note is staged").action.clone();
        assert_eq!(pending.kind, crate::ai_confirm::PendingKind::CheckNote);
        assert!(pending.include_note, "检查笔记 always attaches the note");
        assert!(pending.prompt.contains("kind: report"), "{}", pending.prompt);
        assert!(pending.prompt.contains("一句话结论"), "{}", pending.prompt);
        assert!(pending.prompt.contains("report.evidence"), "{}", pending.prompt);
        assert!(pending.summary_text().contains("检查笔记"), "{}", pending.summary_text());

        // 「发送」 really sends; a missing AI config keeps the existing error path.
        s.confirm_pending_ai();
        assert!(s.ai_pending.is_none());
        let sent = &s.ai.messages[0];
        assert_eq!(sent.role, "user");
        assert!(sent.content.contains("kind: report"), "{}", sent.content);
        assert!(
            s.ai.messages.iter().any(|m| m.error && m.content.contains("API Key")),
            "empty AI config keeps the existing error path: {:?}",
            s.ai.messages
        );
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：本地检索 top-k（6 篇）、同一 rel 去重、默认排除当前笔记、片段与总字符预算。
    #[test]
    fn search_notes_retrieves_top_k_dedupes_and_excludes_the_active_note() {
        let (root, mut s) = state_with_vault("ai-search-notes");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        for i in 0..8 {
            fs::write(vault_dir.join(format!("n{i}.md")), format!("# N{i}\n\n紫水晶 项目 {i}\n")).unwrap();
        }
        // The active note repeats the keyword twice: it must still appear at most once —
        // and by default not at all.
        fs::write(vault_dir.join("a.md"), "# A\n\n紫水晶 项目 当前\n紫水晶 项目 再次\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        let before = fs::read_to_string(vault_dir.join("a.md")).unwrap();
        s.ai.input = TextEdit::new(" 紫水晶 项目 ");
        s.send_ai_search_notes();

        assert_eq!(s.ai.sources.len(), crate::ai::RELATED_TOP_K, "{:?}", s.ai.sources);
        let rels: Vec<&str> = s.ai.sources.iter().map(|n| n.rel.as_str()).collect();
        assert!(!rels.contains(&"a.md"), "active note is excluded by default: {rels:?}");
        let unique: std::collections::HashSet<&str> = rels.iter().copied().collect();
        assert_eq!(unique.len(), rels.len(), "duplicate rels in {rels:?}");
        assert_eq!(rels, vec!["n0.md", "n1.md", "n2.md", "n3.md", "n4.md", "n5.md"]);
        assert_eq!(s.ai.sources_query.as_deref(), Some("紫水晶 项目"));
        assert!(!s.ai.sources_truncated);
        for n in &s.ai.sources {
            assert!(n.snippet.contains("紫水晶 项目"), "{}: {}", n.rel, n.snippet);
            assert!(n.snippet.chars().count() <= crate::ai::RELATED_SNIPPET_CHARS);
            assert!(n.line >= 1);
            assert_eq!(n.title, n.rel.trim_end_matches(".md"));
        }
        let total: usize = s.ai.sources.iter().map(|n| n.snippet.chars().count()).sum();
        assert!(total <= crate::ai::RELATED_TOTAL_CHARS, "{total}");

        // The question itself went out through the normal AI path (no key -> error bubble),
        // and the keyword box was cleared.
        assert_eq!(s.ai.messages[0].role, "user");
        assert!(s.ai.messages[0].content.contains("紫水晶 项目"));
        assert!(s.ai.messages.iter().any(|m| m.error && m.content.contains("API Key")));
        assert_eq!(s.ai.input.text, "");
        // Read-only: the vault is byte-identical afterwards.
        assert_eq!(fs::read_to_string(vault_dir.join("a.md")).unwrap(), before);

        // With the switch on, the active note joins the candidates again.
        s.ai.search_include_current = true;
        s.ai.input = TextEdit::new("紫水晶 项目");
        s.send_ai_search_notes();
        let rels: Vec<&str> = s.ai.sources.iter().map(|n| n.rel.as_str()).collect();
        assert_eq!(rels.first().copied(), Some("a.md"), "{rels:?}");
        assert_eq!(rels.len(), crate::ai::RELATED_TOP_K);
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：命中 0 篇不调用 AI，只 toast 提示换关键词（关键词留在输入框里可改）。
    #[test]
    fn search_notes_zero_hits_toasts_and_never_calls_the_ai() {
        let (root, mut s) = state_with_vault("ai-search-none");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n普通内容\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.input = TextEdit::new("没有的词");
        s.send_ai_search_notes();
        assert_eq!(s.toast.as_deref(), Some("库里没找到相关笔记，试试换关键词"));
        assert!(s.ai.messages.is_empty(), "zero hits must not reach the AI: {:?}", s.ai.messages);
        assert!(s.ai.task.is_none());
        assert!(!s.ai.streaming);
        assert!(s.ai.sources.is_empty());
        assert!(s.ai.last_related.is_none());
        assert_eq!(s.ai.input.text, "没有的词", "the keyword stays so it can be edited");
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：空输入只 toast，不发检索也不发请求。
    #[test]
    fn search_notes_empty_input_only_toasts() {
        let (root, mut s) = state_with_vault("ai-search-empty");
        s.ai.input = TextEdit::new("   ");
        s.send_ai_search_notes();
        assert_eq!(s.toast.as_deref(), Some("请输入关键词"));
        assert!(s.ai.messages.is_empty());
        assert!(s.ai.sources.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：来源不跨对话串——新提问、切换笔记都会清掉上一轮的来源。
    #[test]
    fn search_notes_sources_do_not_leak_across_questions_or_notes() {
        let (root, mut s) = state_with_vault("ai-search-scope");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n紫水晶\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n\n紫水晶 也在\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert_eq!(s.ai.sources.len(), 1);
        assert_eq!(s.ai.sources[0].rel, "b.md");

        // A plain follow-up question replaces the 来源 list (it is a different request).
        s.send_ai("再问一个".into());
        assert!(s.ai.sources.is_empty(), "a new question must drop the old sources");
        assert!(s.ai.last_related.is_none(), "and the replay payload with them");

        // Retrieving again, then switching notes: the other note's conversation has its own.
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert_eq!(s.ai.sources.len(), 1);
        s.open_note("b.md");
        assert!(s.ai.sources.is_empty(), "sources belong to the previous note's chat");
        assert!(s.ai.last_related.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：失败后重试复用同一批相关笔记（不会退化成没有片段的提问）。
    #[test]
    fn search_notes_retry_replays_the_same_related_notes() {
        let (root, mut s) = state_with_vault("ai-search-retry");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n\n紫水晶\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert_eq!(s.ai.messages.len(), 2, "user + immediate API Key error: {:?}", s.ai.messages);
        assert!(s.ai.messages.last().unwrap().error);
        let related = s.ai.last_related.clone().expect("payload kept for retry");
        assert_eq!(related.query, "紫水晶");
        assert_eq!(related.notes.len(), 1);
        assert_eq!(related.notes[0].rel, "b.md");

        s.retry_ai();
        assert_eq!(s.ai.messages.len(), 2, "retry replaces the failed attempt");
        assert_eq!(s.ai.sources, related.notes, "the retry carries the same sources");
        assert_eq!(s.ai.last_related.as_ref(), Some(&related));
        let sys = s.ai_system_prompt_with_related(None, s.ai.last_related.as_ref());
        assert!(sys.contains("# Related Notes"), "{sys}");
        assert!(sys.contains("[[b.md]]"), "{sys}");
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：检索复用 body_cache（mtime+size 校验），不重复读盘。
    #[test]
    fn search_notes_reuses_the_body_cache_instead_of_rereading_disk() {
        let (root, mut s) = state_with_vault("ai-search-cache");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("c.md"), "# C\n\n紫水晶\n").unwrap();
        s.refresh_vault();
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert_eq!(s.ai.sources.len(), 1);
        assert!(s.body_cache.contains_key("c.md"), "the search filled the cache");

        // Change only the cached body: the file's mtime/size stay identical, so a second
        // query must answer from the cache instead of re-reading the note.
        s.body_cache.get_mut("c.md").unwrap().body = "只有缓存里才有的词\n".into();
        s.ai.input = TextEdit::new("缓存里才有");
        s.send_ai_search_notes();
        assert_eq!(s.ai.sources.len(), 1, "{:?}", s.ai.sources);
        assert_eq!(s.ai.sources[0].rel, "c.md");
        assert!(s.ai.sources[0].snippet.contains("只有缓存里才有的词"));
        let _ = fs::remove_dir_all(&root);
    }

    // v23 open-fast：body_cache 命中时 open_note 只 stat 不重读整篇。
    #[test]
    fn open_note_serves_a_validated_cached_body_without_rereading_disk() {
        let (root, mut s) = state_with_vault("open-fast-body-cache");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("c.md"), "# C\n\n磁盘上的正文\n").unwrap();
        s.refresh_vault();
        // Fill the cache from disk (search path), then pretend the cached copy differs.
        s.cached_bodies();
        assert!(s.body_cache.contains_key("c.md"));
        s.body_cache.get_mut("c.md").unwrap().body = "只有缓存里才有的正文\n".into();
        s.open_note("c.md");
        assert_eq!(s.active_tab().unwrap().draft, "只有缓存里才有的正文\n", "served from cache");

        // A stale mtime no longer validates: the file is read again.
        fs::write(vault_dir.join("d.md"), "# D\n\n磁盘上的正文 D\n").unwrap();
        s.refresh_vault();
        s.cached_bodies();
        assert!(s.body_cache.contains_key("d.md"));
        s.body_cache.get_mut("d.md").unwrap().mtime_ns =
            s.body_cache["d.md"].mtime_ns.wrapping_add(1);
        s.open_note("d.md");
        assert!(s.active_tab().unwrap().draft.contains("磁盘上的正文 D"), "stale cache falls back to disk");
        let _ = fs::remove_dir_all(&root);
    }

    // v23 open-fast：打开后首帧先出骨架，大笔记保持加载态直到用户显式要求渲染。
    #[test]
    fn preview_paint_defers_the_first_frame_and_keeps_large_notes_loading() {
        let (root, mut s) = state_with_vault("open-fast-paint");
        // A repaint waker is what makes the one-frame defer worthwhile (headless has none).
        s.repaint_waker = Some(Arc::new(|| {}));
        s.open_note("a.md");
        let tab = s.active_tab().unwrap().clone();
        // Below the defer threshold: nothing to wait for.
        assert_eq!(s.preview_paint(&tab, 1024), PreviewPaint::Render);
        // A big source defers exactly one frame, then renders.
        *s.preview_first_paint.borrow_mut() = Some(tab.id);
        assert_eq!(s.preview_paint(&tab, 64 * 1024), PreviewPaint::Skeleton);
        assert_eq!(s.preview_paint(&tab, 64 * 1024), PreviewPaint::Render);

        // ≥ 256KB: the skeleton stays until 「渲染预览」 (or 查看全文).
        let mut big = tab.clone();
        big.draft = "x".repeat(PREVIEW_LARGE_BYTES);
        *s.preview_first_paint.borrow_mut() = Some(big.id);
        assert_eq!(s.preview_paint(&big, PREVIEW_LARGE_BYTES), PreviewPaint::SkeletonLarge);
        assert_eq!(s.preview_paint(&big, PREVIEW_LARGE_BYTES), PreviewPaint::SkeletonLarge);
        s.request_large_preview(&big.note_path);
        assert_eq!(s.preview_paint(&big, PREVIEW_LARGE_BYTES), PreviewPaint::Render);
        let _ = fs::remove_dir_all(&root);
    }

    // v23 open-fast：后台预取把最近笔记读进 body_cache，并发不超过上限。
    #[test]
    fn prefetch_reads_recent_notes_into_the_body_cache_with_bounded_concurrency() {
        let (root, mut s) = state_with_vault("open-fast-prefetch");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        for i in 0..6 {
            fs::write(vault_dir.join(format!("p{i}.md")), format!("# P{i}\n\nprefetch body {i}\n")).unwrap();
        }
        s.refresh_vault();
        s.body_cache.clear();
        s.prefetch_enabled = true;
        s.open_note("p0.md");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let idle = s.body_prefetch.active.load(Ordering::SeqCst) == 0
                && s.body_prefetch.queue.lock().unwrap().is_empty();
            if idle {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "prefetch did not finish");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let landed = s.drain_body_prefetch();
        assert!(landed >= 2, "prefetched {landed} notes");
        assert!(s.body_cache.contains_key("p0.md"));
        assert!(
            s.body_prefetch.peak.load(Ordering::SeqCst) <= PREFETCH_MAX_THREADS,
            "peak {} exceeds the cap",
            s.body_prefetch.peak.load(Ordering::SeqCst)
        );
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：总字符超预算时截断，并在 system prompt 与来源列表上都标注。
    #[test]
    fn search_notes_budget_truncation_is_flagged_in_prompt_and_state() {
        let (root, mut s) = state_with_vault("ai-search-budget");
        let many: Vec<crate::ai::RelatedNote> = (0..8)
            .map(|i| crate::ai::RelatedNote {
                rel: format!("n{i}.md"),
                title: format!("n{i}"),
                line: 1,
                snippet: "字".repeat(crate::ai::RELATED_SNIPPET_CHARS),
            })
            .collect();
        let (kept, truncated) = crate::ai::fit_related_budget(&many, crate::ai::RELATED_TOTAL_CHARS);
        let total: usize = kept.iter().map(|n| n.snippet.chars().count()).sum();
        assert!(truncated, "8 x 600 chars cannot fit the budget");
        assert!(total <= crate::ai::RELATED_TOTAL_CHARS, "{total}");
        assert!(kept.len() < many.len());

        let bundle = crate::ai::RelatedNotes { query: "紫水晶".into(), notes: kept, truncated: true };
        s.send_ai_inner(crate::ai::search_notes_prompt("紫水晶"), false, Some(bundle.clone()));
        assert!(s.ai.sources_truncated, "the 来源 list is told the section was cut");
        assert_eq!(s.ai.sources, bundle.notes);
        let sys = s.ai_system_prompt_with_related(None, s.ai.last_related.as_ref());
        assert!(sys.contains("# Related Notes"), "{sys}");
        assert!(sys.contains("已截断"), "{sys}");
        assert!(sys.contains("[[n0.md]]"), "{sys}");
        // A bundle within budget is not flagged.
        let ok = crate::ai::RelatedNotes { query: "q".into(), notes: many[..2].to_vec(), truncated: false };
        s.send_ai_inner(crate::ai::search_notes_prompt("q"), false, Some(ok));
        assert!(!s.ai.sources_truncated);
        let sys = s.ai_system_prompt_with_related(None, s.ai.last_related.as_ref());
        assert!(!sys.contains("已截断"), "{sys}");
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：日志只记关键词/命中数/片段字符数/是否截断/耗时，绝不写笔记正文。
    #[test]
    fn search_notes_logs_metadata_without_the_note_body() {
        let (root, mut s) = state_with_vault("ai-search-log");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n紫水晶 正文里的秘密内容 SECRETBODY\n").unwrap();
        s.refresh_vault();
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        let log = fs::read_to_string(crate::log::log_path(&s.app_dir)).unwrap();
        let line = log.lines().find(|l| l.contains("查笔记")).expect("a 查笔记 log line");
        assert!(line.contains("query=\"紫水晶\""), "{line}");
        assert!(line.contains("hits=1"), "{line}");
        assert!(line.contains("notes=1"), "{line}");
        assert!(line.contains("snippet_chars="), "{line}");
        assert!(line.contains("truncated=false"), "{line}");
        assert!(line.contains("search_ms="), "{line}");
        assert!(!line.contains("SECRETBODY"), "note bodies never reach the log: {line}");
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：几百篇的库上仍只附 top-k，片段守预算，缓存复用后不重复读盘。
    #[test]
    fn search_notes_handles_a_larger_vault_within_budget() {
        let (root, mut s) = state_with_vault("ai-search-scale");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        for i in 0..200 {
            fs::write(vault_dir.join(format!("n{i:03}.md")), format!("# N{i}\n\n紫水晶 第 {i} 篇\n"))
                .unwrap();
        }
        s.refresh_vault();
        let started = std::time::Instant::now();
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        let first = started.elapsed();
        assert_eq!(s.ai.sources.len(), crate::ai::RELATED_TOP_K);
        assert_eq!(s.body_cache.len(), 200, "every body is cached once");
        let total: usize = s.ai.sources.iter().map(|n| n.snippet.chars().count()).sum();
        assert!(total <= crate::ai::RELATED_TOTAL_CHARS, "{total}");
        assert!(first.as_secs() < 10, "a 200-note search should be instant, took {first:?}");

        // A second query reuses the cache and still returns the same top-k.
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert_eq!(s.ai.sources.len(), crate::ai::RELATED_TOP_K);
        assert_eq!(s.body_cache.len(), 200);
        let _ = fs::remove_dir_all(&root);
    }

    // P0 查笔记：AI 回答里的 [[rel]] 可点击打开笔记；不存在的引用只 toast，绝不新建笔记。
    #[test]
    fn ai_answer_wikilinks_open_existing_notes_and_never_create_one() {
        let (root, mut s) = state_with_vault("ai-link");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("目标.md"), "# 目标\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        let md = vault::wikilinks_to_markdown("见 [[目标.md]] 与 [[并不存在.md]]");
        assert!(md.contains("runenote://wikilink/目标.md"), "{md}");
        s.handle_ai_link("runenote://wikilink/目标.md");
        assert_eq!(s.active_tab().unwrap().note_path, "目标.md");

        s.handle_ai_link("runenote://wikilink/并不存在.md");
        assert!(s.toast.as_deref().unwrap_or("").contains("笔记不存在"), "{:?}", s.toast);
        assert!(!vault_dir.join("并不存在.md").exists(), "an AI citation never writes a note");
        assert_eq!(s.vault.as_ref().unwrap().notes.len(), 2);
        // External links keep the existing preview behaviour (copied, never opened).
        s.handle_ai_link("https://example.com/x");
        assert_eq!(s.clipboard_copy.as_deref(), Some("https://example.com/x"));
        let _ = fs::remove_dir_all(&root);
    }

    // L2 导出：对话写成普通 Markdown 笔记；同名文件绝不覆盖（加时间后缀）。
    #[test]
    fn export_ai_conversation_writes_markdown_without_overwriting() {
        let (root, mut s) = state_with_vault("ai-export");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("周报.md"), "---\nkind: report\n---\n# 周报\n").unwrap();
        s.refresh_vault();
        s.open_note("周报.md");
        s.ai.messages = vec![
            AiMessage::user("问题"),
            AiMessage::assistant("回答").with_reasoning("推理原文"),
        ];
        let rel = s.export_ai_conversation_to_note().unwrap();
        assert_eq!(rel, "AI对话/周报.md");
        let content = fs::read_to_string(vault_dir.join(&rel)).unwrap();
        assert!(content.starts_with("# AI 对话 · 周报\n\n"), "{content}");
        assert!(content.contains("## User\n\n问题"), "{content}");
        assert!(content.contains("## Assistant\n\n回答"), "{content}");
        assert!(!content.contains("推理原文"), "{content}");
        assert!(s.toast.as_deref().unwrap_or("").contains("已导出"));

        // Second export gets a fresh timestamped name; the first file is untouched.
        let rel2 = s.export_ai_conversation_to_note().unwrap();
        assert_ne!(rel, rel2);
        assert!(rel2.starts_with("AI对话/周报-"), "{rel2}");
        assert_eq!(fs::read_to_string(vault_dir.join(&rel)).unwrap(), content);
        let _ = fs::remove_dir_all(&root);
    }

    // L2 导出边界：没有笔记或对话为空只 toast，不写文件、不崩溃。
    #[test]
    fn export_ai_conversation_without_note_or_chat_is_safe() {
        let (root, mut s) = state_with_vault("ai-export-edge");
        s.ai.messages = vec![AiMessage::user("没有笔记")];
        assert_eq!(s.export_ai_conversation_to_note(), None);
        assert_eq!(s.toast.as_deref(), Some("没有打开的笔记，无法导出对话"));

        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages.clear();
        assert_eq!(s.export_ai_conversation_to_note(), None);
        assert_eq!(s.toast.as_deref(), Some("当前对话为空，无法导出"));
        assert!(!vault_dir.join(AI_CHAT_EXPORT_DIR).exists(), "nothing was written");
        let _ = fs::remove_dir_all(&root);
    }

    // L1 选区：问 AI 把选区作为上下文放进输入框（保留已输入的问题），空选区只提示。
    #[test]
    fn ask_ai_about_selection_prefills_prompt_and_focuses_input() {
        let (root, mut s) = state_with_vault("ask-selection");
        s.ask_ai_about_selection("  选中文本 ");
        assert_eq!(s.right_tab, RightTab::Ai);
        assert_eq!(s.ai.input.text, "关于以下内容：\n\n选中文本");
        assert!(s.ai.input.focused);
        let end = s.ai.input.text.len();
        assert_eq!((s.ai.input.anchor, s.ai.input.focus), (end, end));

        s.ai.input = TextEdit::new("我的问题");
        s.ask_ai_about_selection("第二段");
        assert!(s.ai.input.text.starts_with("我的问题\n\n关于以下内容："), "{}", s.ai.input.text);
        assert!(s.ai.input.text.contains("第二段"));

        let before = s.ai.input.text.clone();
        s.ask_ai_about_selection("   ");
        assert_eq!(s.ai.input.text, before);
        assert_eq!(s.toast.as_deref(), Some("请先选中文本"));
        let _ = fs::remove_dir_all(&root);
    }

    // L1 旁注：选区换成普通引用块 + 空「旁注：」行，前后文不丢。
    #[test]
    fn marginalia_block_quotes_and_keeps_original_lines() {
        assert_eq!(marginalia_block("原文").unwrap(), "> 原文\n\n旁注：");
        assert_eq!(marginalia_block("a\n\nb\n").unwrap(), "> a\n>\n> b\n\n旁注：");
        assert_eq!(marginalia_block("  "), None);
        assert_eq!(marginalia_block(""), None);
    }

    #[test]
    fn insert_marginalia_replaces_selection_without_losing_surrounding_text() {
        let (root, mut s) = state_with_vault("marginalia-insert");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.editor = TextEdit::new("前言\n原文一\n原文二\n后记");
        let start = s.editor.text.find("原文一").unwrap();
        let end = start + "原文一\n原文二".len();
        assert!(s.insert_marginalia_for_selection(start, end));
        assert!(s.editor.text.starts_with("前言\n"), "{}", s.editor.text);
        assert!(s.editor.text.ends_with("\n后记"), "{}", s.editor.text);
        assert!(s.editor.text.contains("> 原文一\n> 原文二\n\n旁注："));
        assert!(s.tabs[0].dirty);
        let caret = s.editor.text.find("旁注：").unwrap() + "旁注：".len();
        assert_eq!(s.editor.range(), (caret, caret));

        // A selection that includes its trailing newline keeps the next line separate,
        // with the caret left right after `旁注：`.
        s.editor = TextEdit::new("甲\n乙\n丙");
        let start = s.editor.text.find("乙\n").unwrap();
        assert!(s.insert_marginalia_for_selection(start, start + "乙\n".len()));
        assert!(s.editor.text.contains("> 乙\n\n旁注：\n丙"), "{}", s.editor.text);
        let caret = s.editor.text.find("旁注：").unwrap() + "旁注：".len();
        assert_eq!(s.editor.range(), (caret, caret));

        // A reversed range is normalized; a caret-only / invalid range is a safe no-op.
        let before = s.editor.text.clone();
        assert!(!s.insert_marginalia_for_selection(3, 3));
        assert_eq!(s.editor.text, before);
        assert!(!s.insert_marginalia_for_selection(usize::MAX, usize::MAX));
        assert_eq!(s.editor.text, before);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_command_new_from_clipboard_sets_pending() {
        let (root, mut s) = state_with_vault("clip-cmd");
        s.run_command("new-from-clipboard");
        assert!(s.clipboard_new_pending);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_from_clipboard_derives_title_from_hash_heading() {
        let (root, mut s) = state_with_vault("clip-hash");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        let rel = s
            .create_note_from_clipboard_text("# 会议纪要\n\n内容行\n")
            .expect("note created");
        assert_eq!(rel, "会议纪要.md");
        assert_eq!(
            fs::read_to_string(vault_dir.join("会议纪要.md")).unwrap(),
            "# 会议纪要\n\n内容行"
        );
        assert!(s.toast.as_deref().unwrap_or("").contains("已从剪贴板新建"));
        assert_eq!(s.active_tab().unwrap().note_path, rel);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_from_clipboard_uses_first_line_as_title() {
        let (root, mut s) = state_with_vault("clip-first");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        let rel = s
            .create_note_from_clipboard_text("早晨的想法\n\n正文内容\n")
            .expect("note created");
        assert_eq!(rel, "早晨的想法.md");
        assert_eq!(
            fs::read_to_string(vault_dir.join("早晨的想法.md")).unwrap(),
            "# 早晨的想法\n\n早晨的想法\n\n正文内容\n"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_from_clipboard_falls_back_to_daily_when_blank() {
        let (root, mut s) = state_with_vault("clip-fallback");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        // 非空但没有可派生标题的文本（只有 Markdown 分隔符）走日期回退。
        let rel = s
            .create_note_from_clipboard_text("---")
            .expect("note created");
        assert!(rel.starts_with("剪贴板-"), "{rel}");
        assert!(rel.ends_with(".md"), "{rel}");
        assert!(vault_dir.join(&rel).exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_from_clipboard_empty_text_errors() {
        let (root, mut s) = state_with_vault("clip-empty");
        let err = s.create_note_from_clipboard_text("   ").unwrap_err();
        assert_eq!(err, "剪贴板为空");
        // 失败本身不弹 toast（toast 在 poll 的回调里设置），且不新建笔记。
        assert!(s.toast.is_none());
        assert!(s.tabs.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_from_clipboard_duplicate_gets_suffix_without_overwrite() {
        let (root, mut s) = state_with_vault("clip-dup");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("笔记.md"), "# old\n").unwrap();
        s.refresh_vault();

        let rel1 = s.create_note_from_clipboard_text("# 笔记\n\none\n").unwrap();
        assert_eq!(rel1, "笔记-2.md");
        let rel2 = s.create_note_from_clipboard_text("# 笔记\n\ntwo\n").unwrap();
        assert_eq!(rel2, "笔记-3.md");
        assert_eq!(fs::read_to_string(vault_dir.join("笔记.md")).unwrap(), "# old\n");
        assert_eq!(fs::read_to_string(vault_dir.join("笔记-2.md")).unwrap(), "# 笔记\n\none");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn create_note_from_clipboard_requires_vault() {
        let (root, mut s) = state_with_vault("clip-novault");
        s.vault = None;
        let err = s.create_note_from_clipboard_text("# x\n").unwrap_err();
        assert_eq!(err, "没有打开的 vault");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn keys_help_table_lists_new_commands() {
        let ids: Vec<&str> = COMMANDS.iter().map(|(id, _, _)| *id).collect();
        assert!(ids.contains(&"copy-note"));
        assert!(ids.contains(&"new-from-clipboard"));
    }

    // --- plugin config edits ------------------------------------------------------

    fn plugin_manifest_with_config() -> crate::plugins::PluginManifest {
        crate::plugins::PluginManifest {
            id: "cfg-demo".into(),
            name: "Config Demo".into(),
            version: "0.1.0".into(),
            api: 1,
            types: vec!["recipe".into()],
            config: vec![
                crate::plugins::ConfigField {
                    key: "notebook".into(),
                    kind: "string".into(),
                    label: "目标笔记本".into(),
                    default: Some(serde_json::json!("03")),
                },
                crate::plugins::ConfigField {
                    key: "retries".into(),
                    kind: "integer".into(),
                    label: "重试次数".into(),
                    default: Some(serde_json::json!(3)),
                },
            ],
            ..Default::default()
        }
    }

    fn write_plugin_manifest(app: &Path, id: &str, manifest: &crate::plugins::PluginManifest) {
        let dir = crate::plugins::plugins_dir(app).join(id);
        fs::create_dir_all(&dir).unwrap();
        let text = serde_json::to_string(manifest).unwrap();
        fs::write(dir.join("plugin.json"), &text).unwrap();
    }

    #[test]
    fn ensure_plugin_config_edits_seeds_from_effective_config() {
        let (_root, mut s) = state_with_vault("plugin-edits-seed");
        let app = s.app_dir.clone();
        write_plugin_manifest(&app, "cfg-demo", &plugin_manifest_with_config());
        // Pre-seed a config file overriding the default.
        let data_dir = crate::plugins::plugin_data_dir(&app, "cfg-demo");
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(data_dir.join("config.json"), r#"{"notebook":"99"}"#).unwrap();

        s.reload_plugins();
        let key = "cfg-demo:notebook";
        assert!(s.plugin_config_edits.contains_key(key));
        assert_eq!(s.plugin_config_edits[key].text, "99");
        // Default for a field not in the file.
        let key = "cfg-demo:retries";
        assert_eq!(s.plugin_config_edits[key].text, "3");
    }

    #[test]
    fn ensure_plugin_config_edits_does_not_overwrite_existing() {
        let (_root, mut s) = state_with_vault("plugin-edits-keep");
        let app = s.app_dir.clone();
        write_plugin_manifest(&app, "cfg-demo", &plugin_manifest_with_config());
        s.reload_plugins();
        // User has typed something; reload must not clobber it.
        s.plugin_config_edits
            .get_mut("cfg-demo:notebook")
            .unwrap()
            .text = "user-typed".into();
        s.reload_plugins();
        assert_eq!(s.plugin_config_edits["cfg-demo:notebook"].text, "user-typed");
    }

    #[test]
    fn save_plugin_config_for_writes_file_and_syncs_edits() {
        let (_root, mut s) = state_with_vault("plugin-edits-save");
        let app = s.app_dir.clone();
        write_plugin_manifest(&app, "cfg-demo", &plugin_manifest_with_config());
        s.reload_plugins();

        s.plugin_config_edits
            .get_mut("cfg-demo:notebook")
            .unwrap()
            .text = "07".into();
        s.plugin_config_edits
            .get_mut("cfg-demo:retries")
            .unwrap()
            .text = "5".into();
        s.save_plugin_config_for("cfg-demo");

        let saved: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(crate::plugins::plugin_config_path(&app, "cfg-demo")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved["notebook"], "07");
        assert_eq!(saved["retries"], 5);
        // Toast + edits re-synced from disk.
        assert!(s.toast.as_deref().unwrap_or("").contains("已保存插件配置: cfg-demo"));
        assert_eq!(s.plugin_config_edits["cfg-demo:notebook"].text, "07");
        assert_eq!(s.plugin_config_edits["cfg-demo:retries"].text, "5");
    }

    #[test]
    fn save_plugin_config_for_parse_failure_leaves_file_untouched() {
        let (_root, mut s) = state_with_vault("plugin-edits-fail");
        let app = s.app_dir.clone();
        write_plugin_manifest(&app, "cfg-demo", &plugin_manifest_with_config());
        s.reload_plugins();

        s.plugin_config_edits
            .get_mut("cfg-demo:retries")
            .unwrap()
            .text = "not-a-number".into();
        s.save_plugin_config_for("cfg-demo");

        assert!(!crate::plugins::plugin_config_path(&app, "cfg-demo").is_file());
        assert!(s
            .toast
            .as_deref()
            .unwrap_or("")
            .contains("保存插件配置失败"));
    }

    fn plugin_manifest_with_permissions(
        id: &str,
        permissions: &[&str],
    ) -> crate::plugins::PluginManifest {
        crate::plugins::PluginManifest {
            id: id.into(),
            name: id.into(),
            version: "0.1.0".into(),
            api: 1,
            types: vec!["recipe".into()],
            permissions: permissions.iter().map(|p| p.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn enabling_sensitive_plugin_waits_for_confirmation() {
        let (_root, mut s) = state_with_vault("plugin-perm-confirm");
        let app = s.app_dir.clone();
        write_plugin_manifest(
            &app,
            "net-demo",
            &plugin_manifest_with_permissions("net-demo", &["vault.read", "net"]),
        );
        s.reload_plugins();

        s.request_plugin_toggle("net-demo", true);
        assert_eq!(s.plugin_enable_confirm.as_deref(), Some("net-demo"));
        assert!(
            !crate::plugins::plugin_enabled(
                &crate::plugins::load_plugins_state(&app).unwrap(),
                "net-demo"
            ),
            "must not enable before the user confirms"
        );

        s.confirm_plugin_enable();
        assert!(s.plugin_enable_confirm.is_none());
        assert!(crate::plugins::plugin_enabled(
            &crate::plugins::load_plugins_state(&app).unwrap(),
            "net-demo"
        ));
    }

    #[test]
    fn cancelling_permission_confirmation_keeps_plugin_disabled() {
        let (_root, mut s) = state_with_vault("plugin-perm-cancel");
        let app = s.app_dir.clone();
        write_plugin_manifest(
            &app,
            "proc-demo",
            &plugin_manifest_with_permissions("proc-demo", &["process"]),
        );
        s.reload_plugins();

        s.request_plugin_toggle("proc-demo", true);
        assert!(s.plugin_enable_confirm.is_some());
        s.cancel_plugin_enable();
        assert!(s.plugin_enable_confirm.is_none());
        assert!(!crate::plugins::plugin_enabled(
            &crate::plugins::load_plugins_state(&app).unwrap(),
            "proc-demo"
        ));
    }

    #[test]
    fn safe_plugin_enables_without_confirmation() {
        let (_root, mut s) = state_with_vault("plugin-perm-safe");
        let app = s.app_dir.clone();
        write_plugin_manifest(
            &app,
            "read-demo",
            &plugin_manifest_with_permissions("read-demo", &["vault.read"]),
        );
        s.reload_plugins();

        s.request_plugin_toggle("read-demo", true);
        assert!(s.plugin_enable_confirm.is_none());
        assert!(crate::plugins::plugin_enabled(
            &crate::plugins::load_plugins_state(&app).unwrap(),
            "read-demo"
        ));
    }

    // --- #44 快速切换：最近打开笔记 ---------------------------------------------

    // #44: 打开笔记更新最近列表：去重、最新在前、上限 5，旧条目被挤出。
    #[test]
    fn open_note_updates_recent_notes_deduped_newest_first_capped() {
        let (root, mut s) = state_with_vault("recent-notes");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        for name in ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md"] {
            fs::write(vault_dir.join(name), format!("# {name}\n")).unwrap();
        }
        s.refresh_vault();
        for rel in ["a.md", "b.md", "c.md", "d.md", "e.md", "f.md", "c.md"] {
            s.open_note(rel);
        }
        assert_eq!(
            s.recent_notes,
            vec!["c.md", "f.md", "e.md", "d.md", "b.md"],
            "重复打开的 c.md 移至最前，a.md 超出上限被挤出"
        );
        assert_eq!(s.recent_notes.len(), QUICK_OPEN_RECENT_LEN);
        let _ = fs::remove_dir_all(&root);
    }

    // #44: 最近列表只保留 vault 中仍存在的笔记。
    #[test]
    fn recent_notes_prune_missing_rel() {
        let (root, mut s) = state_with_vault("recent-prune");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.recent_notes.push("ghost.md".to_string());
        s.register_recent_note("a.md");
        assert_eq!(s.recent_notes, vec!["a.md"], "已删除的 ghost.md 应被剔除");
        let _ = fs::remove_dir_all(&root);
    }

    // L2 P1-5: 注册最近笔记时保持原有顺序、剔除已不存在的 rel，quick open 直接按序返回。
    #[test]
    fn register_recent_note_prunes_missing_and_keeps_order() {
        let (root, mut s) = state_with_vault("recent-order");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        for name in ["a.md", "b.md", "c.md"] {
            fs::write(vault_dir.join(name), "# x\n").unwrap();
        }
        s.refresh_vault();
        s.recent_notes = vec!["b.md".into(), "ghost.md".into(), "a.md".into()];
        s.register_recent_note("c.md");
        assert_eq!(s.recent_notes, vec!["c.md", "b.md", "a.md"]);
        let rels: Vec<String> = s.quick_open_matches().iter().map(|n| n.rel.clone()).collect();
        assert_eq!(rels, vec!["c.md", "b.md", "a.md"], "quick open follows the recent order");
        let _ = fs::remove_dir_all(&root);
    }

    // #44: quick_open_matches 空查询优先返回最近笔记；非空查询走全库模糊搜索；
    // 无最近笔记时回退全部笔记的前 20 条。
    #[test]
    fn quick_open_matches_empty_query_lists_recents_first() {
        let (root, mut s) = state_with_vault("quick-matches");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n").unwrap();
        fs::write(vault_dir.join("c.md"), "# C\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.open_note("b.md");

        let rels: Vec<String> = s
            .quick_open_matches()
            .iter()
            .map(|n| n.rel.clone())
            .collect();
        assert_eq!(rels, vec!["b.md", "a.md"], "空查询按最近顺序列出");

        // 非空查询：全库模糊搜索，最近顺序不干扰匹配结果。
        s.quick_query = rune::TextEdit::new("c");
        let rels: Vec<String> = s
            .quick_open_matches()
            .iter()
            .map(|n| n.rel.clone())
            .collect();
        assert_eq!(rels, vec!["c.md"]);

        // 无最近笔记时回退现有行为（全部笔记的前 20 条）。
        s.recent_notes.clear();
        s.quick_query = rune::TextEdit::new("");
        let mut rels: Vec<String> = s
            .quick_open_matches()
            .iter()
            .map(|n| n.rel.clone())
            .collect();
        rels.sort();
        assert_eq!(rels, vec!["a.md", "b.md", "c.md"]);
        let _ = fs::remove_dir_all(&root);
    }

    // --- #45 搜索历史 ----------------------------------------------------------

    // #45: record_recent_search trim 去重、最新在前、空串忽略、上限 5。
    #[test]
    fn search_recent_searches_deduped_newest_first_capped() {
        let mut st = SearchState::default();
        st.record_recent_search("  紫水晶  ");
        st.record_recent_search("石英");
        st.record_recent_search("紫水晶");
        st.record_recent_search("");
        st.record_recent_search("   ");
        for i in 0..7 {
            st.record_recent_search(&format!("q{i}"));
        }
        assert_eq!(
            st.recent_searches,
            vec!["q6", "q5", "q4", "q3", "q2"],
            "最多保留 5 条，最新在前，空串与重复查询不新增条目"
        );
        assert_eq!(st.recent_searches.len(), SEARCH_RECENT_LEN);
    }

    // --- L1 ⌘F 笔记内查找 ------------------------------------------------------

    #[test]
    fn find_matches_is_case_insensitive() {
        let text = "Hello hello HELLO";
        let m = find_matches(text, "hello");
        assert_eq!(m.len(), 3);
        assert_eq!(&text[m[1].0..m[1].1], "hello");
        // Unicode one-to-one folds work too (Ä/ä), still on byte boundaries.
        let text = "Ärger ärger";
        let m = find_matches(text, "ärger");
        assert_eq!(m.len(), 2);
        assert_eq!(&text[m[0].0..m[0].1], "Ärger");
    }

    #[test]
    fn find_matches_empty_query_matches_nothing() {
        assert!(find_matches("abc", "").is_empty());
        assert!(find_matches("", "a").is_empty());
        assert!(find_matches("", "").is_empty());
    }

    #[test]
    fn find_matches_none_when_absent() {
        assert!(find_matches("你好世界", "不存在").is_empty());
        assert!(find_matches("short", "longer than the haystack").is_empty());
    }

    /// The ASCII Boyer–Moore–Horspool path must agree with the straightforward
    /// per-character scan on every input (mixed case, overlaps, empty haystack).
    #[test]
    fn find_matches_ascii_fast_path_matches_the_naive_scan() {
        fn naive(haystack: &str, needle: &str) -> Vec<(usize, usize)> {
            if needle.is_empty() {
                return Vec::new();
            }
            let mut out = Vec::new();
            let mut start = 0;
            while start < haystack.len() {
                match find_at(haystack, start, needle) {
                    Some(end) => {
                        out.push((start, end));
                        start = end;
                    }
                    None => {
                        let Some(ch) = haystack[start..].chars().next() else { break };
                        start += ch.len_utf8();
                    }
                }
            }
            out
        }
        let cases = [
            ("Hello hello HELLO", "hello"),
            ("aaa", "aa"),
            ("abcabc", "abc"),
            ("a-b_c", "-"),
            ("ABC", "abcD"),
            ("", "a"),
            ("short", "longer than the haystack"),
            ("xXxXx", "xX"),
        ];
        for (h, n) in cases {
            assert_eq!(find_matches(h, n), naive(h, n), "haystack {h:?} needle {n:?}");
        }
    }

    /// P1-10: a 1MiB no-hit search must not compare the needle at every byte.
    #[test]
    fn find_matches_one_megabyte_no_hit_is_fast() {
        let haystack = "a".repeat(1024 * 1024);
        // Best of 3: a single scheduling hiccup on a loaded machine must not fail the
        // budget, and the fastest run is the least noisy estimate of the real cost.
        let mut best = std::time::Duration::MAX;
        for _ in 0..3 {
            let started = std::time::Instant::now();
            let matches = find_matches(&haystack, "zzzz");
            best = best.min(started.elapsed());
            assert!(matches.is_empty());
        }
        // Release keeps the tight 5ms target. Debug builds are much slower and the full
        // suite runs many tests in parallel, so debug gets 500ms of headroom while still
        // catching an accidental per-byte comparison (which takes seconds).
        let budget = if cfg!(debug_assertions) { 500 } else { 5 };
        assert!(
            best < std::time::Duration::from_millis(budget),
            "best of 3 {best:?} over {budget}ms"
        );
    }

    #[test]
    fn find_step_index_wraps_both_directions() {
        assert_eq!(find_step_index(0, 3, true), 1);
        assert_eq!(find_step_index(2, 3, true), 0, "最后一个的下一个回到第一个");
        assert_eq!(find_step_index(0, 3, false), 2, "第一个的上一个绕到最后一个");
        assert_eq!(find_step_index(1, 3, false), 0);
        // Nothing to step: always 0, no division by zero.
        assert_eq!(find_step_index(0, 0, true), 0);
        assert_eq!(find_step_index(5, 0, false), 0);
    }

    #[test]
    fn find_matches_non_ascii_offsets_are_char_boundaries() {
        let text = "笔记：中文，中文。";
        let m = find_matches(text, "中文");
        assert_eq!(m.len(), 2);
        for (a, b) in m {
            assert!(text.is_char_boundary(a) && text.is_char_boundary(b));
            assert_eq!(&text[a..b], "中文");
        }
    }

    #[test]
    fn find_matches_are_non_overlapping_and_counted() {
        assert_eq!(find_matches("aaa", "aa"), vec![(0, 2)]);
        let mut st = FindState::default();
        assert_eq!(st.counter_label(), "0/0");
        assert_eq!(st.current(), None);
        st.matches = find_matches("甲甲甲", "甲");
        assert_eq!(st.counter_label(), "1/3");
        st.index = 2;
        assert_eq!(st.counter_label(), "3/3");
        assert_eq!(st.current(), Some((6, 9)));
    }

    #[test]
    fn find_replace_one_replaces_current_and_selects_next() {
        let text = "foo bar foo baz foo";
        let matches = find_matches(text, "foo");
        assert_eq!(matches.len(), 3);
        let (out, new_matches, index) = find_replace_one(text, "foo", matches[1], "FOO").unwrap();
        assert_eq!(out, "foo bar FOO baz foo");
        assert_eq!(new_matches, find_matches(&out, "foo"));
        assert_eq!(index, 2, "index moves to the match after the replacement");
        assert_eq!(new_matches[index], (16, 19));
        // Replacing the last match wraps the selection back to the first.
        let (out, new_matches, index) = find_replace_one(&out, "foo", new_matches[2], "FOO").unwrap();
        assert_eq!(out, "foo bar FOO baz FOO");
        assert_eq!(index, 0);
        assert_eq!(new_matches[index], (0, 3));
    }

    #[test]
    fn find_replace_one_empty_replacement_deletes_the_match() {
        let text = "甲中文乙";
        let m = find_matches(text, "中文");
        assert_eq!(m.len(), 1);
        let (out, new_matches, index) = find_replace_one(text, "中文", m[0], "").unwrap();
        assert_eq!(out, "甲乙");
        assert!(new_matches.is_empty());
        assert_eq!(index, 0);
        assert!(out.is_char_boundary(index));
    }

    #[test]
    fn find_replace_one_rejects_stale_or_partial_ranges() {
        assert!(find_replace_one("abc", "b", (1, 9), "x").is_none());
        assert!(find_replace_one("abc", "b", (2, 1), "x").is_none());
        assert!(find_replace_one("abc", "", (0, 0), "x").is_none(), "empty query");
        // Inside a multi-byte character: never splice invalid UTF-8.
        assert!(find_replace_one("中", "中", (1, 2), "x").is_none());
    }

    #[test]
    fn find_replace_all_replaces_every_non_overlapping_match() {
        let (out, count) = find_replace_all("a a a", "a", "b");
        assert_eq!((out.as_str(), count), ("b b b", 3));
        // Same non-overlapping rule as find_matches.
        let (out, count) = find_replace_all("aaa", "aa", "x");
        assert_eq!((out.as_str(), count), ("xa", 1));
        // Replacement may contain the query; it is not re-scanned.
        let (out, count) = find_replace_all("a.a", "a", "aa");
        assert_eq!((out.as_str(), count), ("aa.aa", 2));
    }

    #[test]
    fn find_replace_all_without_match_is_a_noop() {
        assert_eq!(find_replace_all("你好", "zzz", "x"), ("你好".to_string(), 0));
        assert_eq!(find_replace_all("abc", "", "x"), ("abc".to_string(), 0));
    }

    #[test]
    fn find_replace_unicode_offsets_stay_on_char_boundaries() {
        let text = "前🙂后🙂尾";
        let m = find_matches(text, "🙂");
        assert_eq!(m.len(), 2);
        let (out, matches, index) = find_replace_one(text, "🙂", m[0], "★").unwrap();
        assert_eq!(out, "前★后🙂尾");
        assert!(out.is_char_boundary(index));
        assert_eq!(matches.len(), 1);
        assert_eq!(&out[matches[0].0..matches[0].1], "🙂");
        // Deleting an emoji leaves the seam valid UTF-8.
        let (out, _, _) = find_replace_one(text, "🙂", m[0], "").unwrap();
        assert_eq!(out, "前后🙂尾");
        let (out, count) = find_replace_all("中🙂中", "中", "文");
        assert_eq!((out.as_str(), count), ("文🙂文", 2));
    }

    #[test]
    fn find_state_reset_clears_query_replacement_and_matches() {
        let mut st = FindState::default();
        st.open = true;
        st.query.text = "a".into();
        st.replace.text = "b".into();
        st.matches = find_matches("aa", "a");
        st.index = 1;
        st.reset();
        assert!(!st.open);
        assert!(st.query.text.is_empty() && st.replace.text.is_empty());
        assert!(st.matches.is_empty() && st.index == 0);
    }

    // #78: 标签标题省略，hover 显示完整名（纯函数：truncate_title）。
    #[test]
    fn truncate_title_keeps_short_titles_whole() {
        assert_eq!(crate::state::truncate_title("笔记", 26), "笔记");
        assert_eq!(crate::state::truncate_title("短标题.md", 26), "短标题.md");
    }

    #[test]
    fn truncate_title_cuts_long_titles_at_char_boundary() {
        let long = "这是一个非常非常长的笔记标题，肯定超过二十六个字符.md";
        assert!(long.chars().count() > 26);
        let out = crate::state::truncate_title(&long, 26);
        assert!(out.chars().count() == 26, "truncated to max_chars incl. ellipsis: {out}");
        assert!(out.ends_with('…'), "ends with ellipsis: {out}");
        assert!(long.starts_with(&out.strip_suffix('…').unwrap()), "keeps the prefix intact");
    }

    #[test]
    fn truncate_title_exact_fit_is_not_cut() {
        let s = "a".repeat(26);
        assert_eq!(crate::state::truncate_title(&s, 26), s);
    }

    // #73: 状态栏云 chip hover 显示完整状态。
    #[test]
    fn sync_status_full_reports_configured_and_idle() {
        let mut s = default_setup_empty();
        s.sync.status_short = "云: ↑2 ↓1".into();
        s.sync.last_sync_display = "2026-12-19 10:00:00".into();
        let full = s.sync_status_full();
        assert!(full.contains("云: ↑2 ↓1"), "{full}");
        assert!(full.contains("2026-12-19 10:00:00"), "{full}");
    }

    #[test]
    fn sync_status_full_reports_running() {
        let mut s = default_setup_empty();
        s.sync.running = true;
        s.sync.status_short = "云: ↑2 ↓1".into();
        assert_eq!(s.sync_status_full(), "同步中…");
    }

    #[test]
    fn sync_status_full_reports_never_synced() {
        let s = default_setup_empty();
        assert_eq!(s.sync_status_full(), "云: 未同步");
    }

    // v22 sync-status: consecutive failures are counted, the error is kept and a clean run
    // clears both (so the next failure alerts again).
    #[test]
    fn sync_failure_state_counts_records_and_clears() {
        let mut st = SyncState::default();
        assert!(!st.failing());
        assert!(!st.alert_failure());
        assert_eq!(st.failure_chip(), None);

        st.record_failure(100, "Hub 连接超时");
        assert!(st.failing());
        assert!(st.alert_failure(), "first failure of a streak alerts");
        assert_eq!(st.consecutive_failures, 1);
        assert_eq!(st.last_error(), Some("Hub 连接超时"));
        assert_eq!(st.last_failure_at, Some(100));
        assert_eq!(st.failure_chip().as_deref(), Some("云: 失败"));

        st.record_failure(200, "Hub 连接超时");
        assert_eq!(st.consecutive_failures, 2);
        assert!(!st.alert_failure(), "repeat failures stay quiet");
        assert_eq!(st.failure_chip().as_deref(), Some("云: 失败 ×2"));
        assert_eq!(st.last_failure_at, Some(200));

        st.record_success(300);
        assert!(!st.failing());
        assert_eq!(st.consecutive_failures, 0);
        assert_eq!(st.last_error(), None);
        assert_eq!(st.last_success_at, Some(300));
        assert_eq!(st.last_failure_at, None);
        assert_eq!(st.failure_chip(), None);
    }

    // v22 sync-status: the cloud chip tooltip names the streak, the error and the last good run.
    #[test]
    fn sync_status_full_reports_failure_details() {
        let mut s = default_setup_empty();
        s.sync.record_failure(1_700_000_000, "Hub 连接超时");
        s.sync.record_failure(1_700_000_100, "Hub 连接超时");
        s.sync.last_success_at = Some(1_699_999_000);
        let full = s.sync_status_full();
        assert!(full.contains("连续 2 次失败"), "{full}");
        assert!(full.contains("Hub 连接超时"), "{full}");
        assert!(full.contains("上次成功"), "{full}");
    }

    #[test]
    fn sync_status_full_clears_error_after_success() {
        let mut s = default_setup_empty();
        s.sync.record_failure(100, "boom");
        s.sync.record_success(200);
        s.sync.status_short = "云: ↑1 ↓0".into();
        s.sync.last_sync_display = "2026-12-22 01:00:00".into();
        let full = s.sync_status_full();
        assert!(!full.contains("boom"), "{full}");
        assert!(!full.contains("失败"), "{full}");
    }

    // v22 sync-status: a report with per-file errors feeds the same failure fields as a hard
    // error, and the next clean report resets them.
    #[test]
    fn finish_sync_ui_tracks_failures_then_success() {
        let mut s = default_setup_empty();
        let mut report = SyncReport { errors: vec!["GET 失败: 403".into()], ..Default::default() };
        s.finish_sync_ui(&report);
        assert_eq!(s.sync.consecutive_failures, 1);
        assert!(s.sync.status_short.contains("失败"), "{}", s.sync.status_short);
        assert_eq!(s.sync.last_error(), Some("GET 失败: 403"));

        report.errors.clear();
        s.finish_sync_ui(&report);
        assert_eq!(s.sync.consecutive_failures, 0);
        assert!(s.sync.last_success_at.is_some());
        assert_eq!(s.sync.last_error(), None);
        assert!(s.sync.status_short.starts_with("云: ↑"), "{}", s.sync.status_short);
    }

    // v22 sync-status: a hard error lands in the same fields as a report failure.
    #[test]
    fn finish_sync_error_ui_lands_failure_state() {
        let mut s = default_setup_empty();
        s.sync.running = true;
        s.finish_sync_error_ui("Hub 连接被拒绝");
        assert!(!s.sync.running);
        assert_eq!(s.sync.consecutive_failures, 1);
        assert_eq!(s.sync.last_error(), Some("Hub 连接被拒绝"));
        assert!(s.sync.last_summary.contains("Hub 连接被拒绝"));
        assert!(s.sync.status_short.contains("失败"));
        assert!(!s.sync.log.is_empty());
    }

    // #73: Git chip hover 显示完整状态。
    #[test]
    fn git_status_full_reports_non_repo() {
        let s = default_setup_empty();
        assert_eq!(s.git_status_full(), "当前 vault 不是 Git 仓库");
    }

    #[test]
    fn git_status_full_reports_head_and_auto_commit() {
        let mut s = default_setup_empty();
        s.git.is_repo = true;
        s.git.last_commit = Some("a1b2c3d".into());
        s.git.auto_commit = true;
        let full = s.git_status_full();
        assert!(full.contains("a1b2c3d"), "{full}");
        assert!(full.contains("自动提交已开启"), "{full}");
    }

    #[test]
    fn git_status_full_reports_missing_identity() {
        let mut s = default_setup_empty();
        s.git.is_repo = true;
        s.git.last_commit = Some("a1b2c3d".into());
        s.git.missing_identity = true;
        let full = s.git_status_full();
        assert!(full.contains("未配置 git user.name / user.email"), "{full}");
    }
}

/// v0.5 Lane D: open-path performance, debounced config writes and the 8k note_mtime lookup.
#[cfg(test)]
mod open_perf_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-open-perf-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn opening_notes_defers_config_writes_until_the_debounced_flush() {
        let root = tmp("last-note-debounce");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        for i in 0..6 {
            fs::write(vault_dir.join(format!("n{i}.md")), format!("# n{i}\n")).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault_dir));
        s.flush_pending_vault();
        // The startup open already ran; count only what the user's opens cause.
        reset_config_save_count();
        for i in 0..5 {
            s.open_note(&format!("n{i}.md"));
        }
        assert_eq!(config_save_count(), 0, "opening notes must not rewrite config.json");
        assert_eq!(s.config.last_note.as_deref(), Some("n4.md"), "memory tracks the last open");
        assert!(load_config(&app_dir).last_note.is_none(), "nothing written before the flush");
        assert!(!s.poll_last_note_save(10.0), "first poll arms the debounce");
        assert!(!s.poll_last_note_save(10.5), "still inside the debounce window");
        assert_eq!(config_save_count(), 0);
        assert!(s.poll_last_note_save(11.5), "settled: write once");
        assert_eq!(config_save_count(), 1, "one write for five opens");
        assert_eq!(load_config(&app_dir).last_note.as_deref(), Some("n4.md"));
        assert!(!s.poll_last_note_save(20.0), "nothing left to flush");
        assert_eq!(config_save_count(), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn synchronous_setup_paths_still_persist_last_note_immediately() {
        // Headless renders and tests have no event loop to flush a debounce.
        let root = tmp("last-note-sync");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# a\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# b\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup(app_dir.clone(), Some(vault_dir));
        assert!(!s.defer_config_saves);
        s.open_note("b.md");
        assert_eq!(load_config(&app_dir).last_note.as_deref(), Some("b.md"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn note_mtime_binary_searches_an_8k_sorted_vault() {
        let root = tmp("mtime-8k");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let mut s = AppState::setup(root.join("app"), Some(vault_dir));
        let notes: Vec<NoteMeta> = (0..8126)
            .map(|i| NoteMeta::from_rel_mtime(&format!("dir/{i:05}.md"), i as u128 + 1))
            .collect();
        s.vault = Some(Vault { notes, ..Default::default() });
        assert_eq!(s.note_mtime("dir/00000.md"), 1, "first note");
        assert_eq!(s.note_mtime("dir/04000.md"), 4001, "middle note");
        assert_eq!(s.note_mtime("dir/08125.md"), 8126, "last note");
        assert_eq!(s.note_mtime("missing.md"), 0, "unknown rel");
        // Same answer as the old linear scan on a few samples, then time the binary search
        // alone (the linear closure would dominate the measurement).
        let linear = |rel: &str| {
            s.vault.as_ref().unwrap().notes.iter().find(|n| n.rel == rel).map(|n| n.mtime).unwrap_or(0)
        };
        for i in [0, 1, 4000, 8125] {
            let rel = format!("dir/{i:05}.md");
            assert_eq!(s.note_mtime(&rel), linear(&rel), "{rel}");
        }
        let started = std::time::Instant::now();
        let mut acc = 0u128;
        for i in 0..1000 {
            acc += s.note_mtime(&format!("dir/{:05}.md", i * 8 % 8126));
        }
        let us = started.elapsed().as_micros();
        assert!(acc > 0);
        assert!(us < 50_000, "1000 lookups over 8126 notes took {us}µs");
        eprintln!("note_mtime: 1000 lookups over 8126 notes = {us}µs (binary search)");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn opening_20_notes_in_a_2k_vault_is_fast_and_writes_no_config() {
        let root = tmp("open-bench");
        let vault_dir = root.join("vault");
        let bench = vault_dir.join("bench");
        fs::create_dir_all(&bench).unwrap();
        for i in 0..2000 {
            fs::write(bench.join(format!("{i:04}.md")), format!("# Note {i}\n\nbody {i}\n")).unwrap();
        }
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
        s.flush_pending_vault();
        reset_config_save_count();
        let mut times = Vec::new();
        for i in 0..20 {
            let rel = format!("bench/{:04}.md", i * 97);
            let at = std::time::Instant::now();
            s.open_note(&rel);
            times.push(at.elapsed().as_micros());
        }
        times.sort();
        let total: u128 = times.iter().sum();
        let p50 = times[10];
        assert_eq!(config_save_count(), 0, "20 opens must not write config.json");
        assert!(total < 1_000_000, "20 opens took {total}µs (p50 {p50}µs, max {}µs)", times[19]);
        eprintln!("open 20 notes in a 2k vault: total={total}µs p50={p50}µs max={}µs", times[19]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn slow_open_logs_one_structured_line_without_note_content() {
        let root = tmp("open-log");
        let s = AppState::setup(root.join("app"), None);
        s.log_open_timing("open_note", "秘密笔记.md", 3, 4, 5, 6, 42);
        let log = fs::read_to_string(s.app_dir.join("runenote.log")).unwrap();
        assert!(log.contains("open_note: rel_len="), "{log}");
        assert!(log.contains("read_ms=3 tab_ms=4 editor_ms=5 config_ms=6 total_ms=42"), "{log}");
        assert!(!log.contains("秘密"), "note path/text must never be logged: {log}");
        // At or under the threshold nothing is written.
        s.log_open_timing("open_note", "a.md", 0, 0, 0, 0, OPEN_SLOW_MS);
        assert_eq!(fs::read_to_string(s.app_dir.join("runenote.log")).unwrap(), log);
        let _ = fs::remove_dir_all(&root);
    }
}

/// Minimal `AppState` for pure-function tests: empty vault dir, no real files needed.
#[cfg(test)]
fn default_setup_empty() -> AppState {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("runenote-empty-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    crate::state::save_config(&dir, &Config::default()).unwrap();
    let root = dir.join("vault");
    fs::create_dir_all(&root).unwrap();
    let s = AppState::setup(dir, Some(root));
    // `setup` opens the vault; the empty vault still yields a valid state.
    s
}

/// L2 image paste: the handler takes injected PNG bytes, so no real clipboard is needed.
#[cfg(test)]
mod image_paste_tests {
    use super::*;

    fn png_bytes() -> Vec<u8> {
        rune::ClipboardImage::from_rgba(2, 1, &[255, 0, 0, 255, 0, 255, 0, 255])
            .unwrap()
            .png()
            .to_vec()
    }

    fn with_note(rel: &str, body: &str) -> AppState {
        let mut s = default_setup_empty();
        let root = s.vault.as_ref().unwrap().root.clone();
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&path, body).unwrap();
        s.refresh_vault();
        s.open_note(rel);
        // v0.4.0: an existing note opens in preview; these tests drive the editor buffer.
        s.set_mode(EditorMode::Edit);
        s
    }

    fn root(s: &AppState) -> PathBuf {
        s.vault.as_ref().unwrap().root.clone()
    }

    #[test]
    fn paste_inserts_at_the_selection_saves_and_toasts() {
        let mut s = with_note("sub/note.md", "abc\n");
        s.editor.set_selection(1, 2); // replace "b"
        s.editor.focused = true;
        assert!(s.paste_image_bytes(&png_bytes()));

        let tab = s.active_tab().unwrap();
        assert!(tab.draft.starts_with("a![pasted image](../assets/pasted-"), "{}", tab.draft);
        assert!(tab.draft.ends_with("c\n"), "{}", tab.draft);
        assert!(!tab.dirty, "a successful paste saves immediately");
        assert_eq!(
            fs::read_to_string(root(&s).join("sub/note.md")).unwrap(),
            tab.full_text(),
            "the saved note matches the draft"
        );
        // editor 缓冲区与草稿/磁盘一致，光标（折叠选区）落在插入的链接之后，焦点在编辑器。
        assert_eq!(s.editor.text, tab.draft);
        let text = &s.editor.text;
        let start = text.find("![pasted image]").expect("link inserted");
        let end = start + text[start..].find(')').expect("link closed") + 1;
        assert_eq!(s.editor.range(), (end, end), "caret right after the link: {}", text);
        assert!(s.editor.focused, "editor regains focus after paste");
        let files: Vec<_> = fs::read_dir(root(&s).join("assets")).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        assert!(files[0].file_name().to_string_lossy().ends_with(".png"));
        let msg = s.toast.as_deref().unwrap();
        assert!(msg.contains("已粘贴图片 assets/pasted-"), "{msg}");
        assert!(msg.contains("切换预览 ⌘E 可看图"), "{msg}");
    }

    #[test]
    fn paste_appends_to_the_draft_when_the_editor_is_not_editing() {
        let mut s = with_note("note.md", "body");
        let idx = s.active_tab.unwrap();
        s.tabs[idx].mode = EditorMode::Preview;
        assert!(s.paste_image_bytes(&png_bytes()));
        let tab = s.active_tab().unwrap();
        assert!(tab.draft.starts_with("body\n![pasted image](assets/pasted-"), "{}", tab.draft);
        // 预览模式下不切回编辑，不抢焦点；编辑器缓冲区仍与草稿/磁盘一致。
        assert_eq!(tab.mode, EditorMode::Preview);
        assert_eq!(s.editor.text, tab.draft);
        assert_eq!(
            fs::read_to_string(root(&s).join("note.md")).unwrap(),
            tab.full_text()
        );
        let msg = s.toast.as_deref().unwrap();
        assert!(msg.contains("已粘贴图片 assets/pasted-"), "{msg}");
        assert!(msg.contains("切换预览 ⌘E 可看图"), "{msg}");
    }

    #[test]
    fn paste_into_unfocused_edit_tab_syncs_text_and_regains_focus() {
        let mut s = with_note("note.md", "body\n");
        s.editor.focused = false;
        s.editor.set_caret(0);
        assert!(s.paste_image_bytes(&png_bytes()));
        let tab = s.active_tab().unwrap();
        assert!(tab.draft.starts_with("![pasted image](assets/pasted-"), "{}", tab.draft);
        assert_eq!(s.editor.text, tab.draft, "editor text must match the draft");
        assert_eq!(
            fs::read_to_string(root(&s).join("note.md")).unwrap(),
            tab.full_text(),
            "the saved note matches the draft"
        );
        assert!(s.editor.focused, "paste should give the editor focus back");
        let caret = s.editor.range();
        assert_eq!(caret.0, caret.1, "selection collapsed after the link: {caret:?}");
        assert_eq!(&s.editor.text[caret.0..], "body\n", "caret right after the link");
        let msg = s.toast.as_deref().unwrap();
        assert!(msg.contains("已粘贴图片 assets/pasted-"), "{msg}");
    }

    #[test]
    fn paste_without_an_active_note_only_toasts() {
        let mut s = default_setup_empty();
        let vault_root = root(&s);
        assert!(!s.paste_image_bytes(&png_bytes()));
        assert!(s.toast.as_deref().unwrap().contains("没有打开的笔记"));
        assert!(!vault_root.join("assets").exists(), "nothing is written without a note");
    }

    #[test]
    fn paste_rejects_an_oversized_image() {
        let mut s = with_note("note.md", "body");
        let mut big = vec![0u8; assets::MAX_PASTED_IMAGE_BYTES + 1];
        big[..8].copy_from_slice(assets::PNG_SIGNATURE);
        assert!(!s.paste_image_bytes(&big));
        assert!(s.toast.as_deref().unwrap().contains("8 MiB"));
        assert!(!root(&s).join("assets").exists());
        assert_eq!(fs::read_to_string(root(&s).join("note.md")).unwrap(), "body");
    }

    #[test]
    fn paste_rejects_non_png_bytes() {
        let mut s = with_note("note.md", "body");
        assert!(!s.paste_image_bytes(b"GIF89a not a png"));
        assert!(s.toast.as_deref().unwrap().contains("PNG"));
        assert!(!root(&s).join("assets").exists());
    }

    #[test]
    fn paste_write_failure_toasts_instead_of_panicking() {
        let mut s = with_note("note.md", "body");
        fs::write(root(&s).join("assets"), b"a file blocks the directory").unwrap();
        assert!(!s.paste_image_bytes(&png_bytes()));
        assert!(s.toast.as_deref().unwrap().contains("粘贴图片失败"), "{:?}", s.toast);
        assert_eq!(fs::read_to_string(root(&s).join("note.md")).unwrap(), "body");
    }

    #[test]
    fn duplicate_image_paste_is_deduped_within_window() {
        let mut s = with_note("note.md", "body");
        assert!(s.paste_image_bytes(&png_bytes()));
        assert!(s.paste_image_bytes(&png_bytes()), "duplicate is consumed quietly");
        let tab = s.active_tab().unwrap();
        assert_eq!(tab.draft.matches("![pasted image]").count(), 1, "{}", tab.draft);
        let files: Vec<_> = fs::read_dir(root(&s).join("assets")).unwrap().flatten().collect();
        assert_eq!(files.len(), 1, "one asset for one paste");
    }
}

/// v0.3.8 multi-vault switcher (L1): recent list bookkeeping, switching and failure containment.
#[cfg(test)]
mod vault_switcher_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-vaults-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_with_vault(name: &str) -> (PathBuf, AppState) {
        let root = tmp(name);
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let s = AppState::setup(app_dir, Some(vault_dir));
        (root, s)
    }

    fn preview_key(rel: &str, mtime: u128, width: u32, dark: bool, source: &str) -> PreviewKey {
        PreviewKey {
            rel: rel.to_string(),
            mtime,
            width,
            theme: PreviewTheme::new(dark, 13.0, 17.5),
            expanded: false,
            source_hash: preview_source_hash(source),
        }
    }

    #[test]
    fn recent_vaults_are_deduped_newest_first_capped_and_persisted() {
        let (root, mut s) = state_with_vault("recent-vaults");
        let current = s.vault.as_ref().unwrap().root.clone();
        let current_key = vault_path_key(&current);
        assert_eq!(
            s.config.recent_vaults.first().cloned(),
            Some(current_key.clone()),
            "the vault opened at setup is remembered"
        );

        // 新记的 vault 最新在前，并写进 config.json。
        let b = root.join("b");
        fs::create_dir_all(&b).unwrap();
        s.remember_vault(&b);
        let b_key = vault_path_key(&b);
        assert_eq!(s.config.recent_vaults.first(), Some(&b_key));
        assert_eq!(load_config(&s.app_dir).recent_vaults, s.config.recent_vaults);

        // 再记一次旧 vault：去重并回到最前（不是新增一条）。
        s.remember_vault(&current);
        assert_eq!(s.config.recent_vaults.len(), 2, "{:?}", s.config.recent_vaults);
        assert_eq!(s.config.recent_vaults[0], current_key);
        assert_eq!(s.config.recent_vaults[1], b_key);

        // 同一条路径的不同写法（尾随 `.`）去重到同一条。
        s.remember_vault(&current.join("."));
        assert_eq!(s.config.recent_vaults.len(), 2);
        assert_eq!(s.config.recent_vaults[0], current_key);

        // 上限 RECENT_VAULTS_LEN，最新在前、最旧的被挤掉。
        for i in 0..RECENT_VAULTS_LEN + 5 {
            let d = root.join(format!("v{i}"));
            fs::create_dir_all(&d).unwrap();
            s.remember_vault(&d);
        }
        assert_eq!(s.config.recent_vaults.len(), RECENT_VAULTS_LEN);
        assert_eq!(
            s.config.recent_vaults[0],
            vault_path_key(&root.join(format!("v{}", RECENT_VAULTS_LEN + 4)))
        );
        assert!(!s.config.recent_vaults.contains(&current_key), "oldest entries fall off");
        // round-trip through config.json.
        assert_eq!(load_config(&s.app_dir).recent_vaults, s.config.recent_vaults);
        let _ = fs::remove_dir_all(&root);
    }

    // An old config.json without `recent_vaults` keeps loading (serde default).
    #[test]
    fn old_config_without_recent_vaults_loads_with_an_empty_list() {
        let dir = tmp("old-config");
        fs::write(config_path(&dir), r#"{"vault_path":"/tmp/some-vault"}"#).unwrap();
        let cfg = load_config(&dir);
        assert!(cfg.recent_vaults.is_empty());
        assert_eq!(cfg.vault_path.as_deref(), Some("/tmp/some-vault"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn switch_vault_saves_dirty_tabs_clears_old_state_and_opens_the_new_vault() {
        let (root, mut s) = state_with_vault("switch-vault");
        let old_root = s.vault.as_ref().unwrap().root.clone();
        fs::write(old_root.join("a.md"), "# A\n\n紫水晶\n").unwrap();
        fs::write(old_root.join("b.md"), "# B\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.open_note("b.md");
        assert_eq!(s.tabs.len(), 2);

        // 旧 vault 上的搜索/缓存/菜单状态先存在，切换后应被清掉。
        s.search.mode = SearchMode::Body;
        s.search.query = TextEdit::new("紫水晶");
        s.refresh_search();
        assert_eq!(s.search.body_hits.len(), 1);
        let _ = s.ensure_body_cache();
        assert!(!s.body_cache.is_empty());
        let stale_preview = preview_key("a.md", 1, 800, true, "# A");
        s.preview_cache.borrow_mut().insert(stale_preview.clone(), "# A".into(), rune::el());
        // 一份未保存的改动 + 一个还开着的笔记菜单。
        s.open_note("a.md");
        s.set_mode(EditorMode::Edit);
        s.editor.text = "# A changed\n".into();
        s.flush_editor_to_tab();
        assert!(s.tabs.iter().any(|t| t.dirty));
        s.open_note_menu("a.md");
        s.remember_last_note();

        let other = root.join("vault2");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("欢迎.md"), "# 欢迎\n").unwrap();
        s.switch_vault(&other).expect("an existing vault switches");

        // 旧 vault 的 dirty 笔记已经落盘。
        assert_eq!(fs::read_to_string(old_root.join("a.md")).unwrap(), "# A changed\n");
        // 旧 vault 绑定的状态都清掉了，只剩新 vault 的欢迎笔记。
        assert_eq!(s.vault.as_ref().unwrap().root, other);
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.active_tab().unwrap().note_path, "欢迎.md");
        assert_eq!(s.editor.text, "# 欢迎\n");
        assert_eq!(s.recent_notes, vec!["欢迎.md".to_string()]);
        assert!(s.preview_cache.borrow_mut().get(&stale_preview, "# A").is_none());
        assert!(s.preview_cache.borrow().is_empty());
        assert!(s.body_cache.is_empty(), "{:?}", s.body_cache.keys().collect::<Vec<_>>());
        assert!(s.search.body_hits.is_empty());
        assert!(s.search.query.text.is_empty(), "old vault search query is cleared");
        assert!(!s.note_menu_open && s.note_menu_target.is_none());
        assert!(!s.move_note_open && !s.quick_open && !s.vault_switcher_open);
        // 配置跟着新 vault 走：两个 vault 都在最近列表里，新 vault 最新在前。
        let other_key = vault_path_key(&other);
        assert_eq!(s.config.vault_path.as_deref(), Some(other.to_string_lossy().as_ref()));
        assert_eq!(s.config.recent_vaults.first(), Some(&other_key));
        assert!(s.config.recent_vaults.contains(&vault_path_key(&old_root)));
        assert_eq!(s.config.last_note.as_deref(), Some("欢迎.md"));
        let disk = load_config(&s.app_dir);
        assert_eq!(disk.vault_path.as_deref(), Some(other.to_string_lossy().as_ref()));
        assert_eq!(disk.recent_vaults, s.config.recent_vaults);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switch_vault_to_a_missing_folder_keeps_the_old_vault_intact() {
        let (root, mut s) = state_with_vault("switch-missing");
        let old_root = s.vault.as_ref().unwrap().root.clone();
        fs::write(old_root.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.set_mode(EditorMode::Edit);
        s.editor.text = "# A dirty\n".into();
        s.flush_editor_to_tab();
        assert!(s.tabs[0].dirty);
        let config_before = s.config.clone();
        let missing = root.join("no-such-vault");

        let err = s.switch_vault(&missing).unwrap_err();
        assert!(err.contains("vault 不存在"), "{err}");

        // 旧 vault、tabs、编辑器草稿与配置完全没动。
        assert_eq!(s.vault.as_ref().unwrap().root, old_root);
        assert_eq!(s.tabs.len(), 1);
        assert_eq!(s.active_tab().unwrap().note_path, "a.md");
        assert_eq!(s.editor.text, "# A dirty\n");
        assert!(s.tabs[0].dirty);
        assert_eq!(s.config.vault_path, config_before.vault_path);
        assert_eq!(s.config.recent_vaults, config_before.recent_vaults);
        assert_eq!(s.config.last_note, config_before.last_note);
        // 磁盘上的旧笔记也没被改写，config.json 也没变。
        assert_eq!(fs::read_to_string(old_root.join("a.md")).unwrap(), "# A\n");
        assert_eq!(load_config(&s.app_dir).vault_path, config_before.vault_path);
        assert_eq!(load_config(&s.app_dir).recent_vaults, config_before.recent_vaults);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn switch_vault_command_opens_the_vault_switcher() {
        let (root, mut s) = state_with_vault("switch-cmd");
        assert_eq!(
            COMMANDS.iter().find(|(id, _, _)| *id == "switch-vault"),
            Some(&("switch-vault", "切换 Vault…", "⌘⇧O"))
        );
        assert!(
            filtered_commands("切换 Vault").iter().any(|c| c.0 == "switch-vault"),
            "the palette can find switch-vault"
        );
        assert!(!s.vault_switcher_open);
        s.run_command("switch-vault");
        assert!(s.vault_switcher_open);
        // 打开弹窗时当前 vault 一定在最近列表里。
        let current = vault_path_key(&s.vault.as_ref().unwrap().root);
        assert_eq!(s.config.recent_vaults.first(), Some(&current));
        s.close_vault_switcher();
        assert!(!s.vault_switcher_open);
        let _ = fs::remove_dir_all(&root);
    }
}

/// v0.4.0 state-layer tests: three AI slots, double confirmation, links, the embedding
/// index, virtual views and layouts. HTTP-level proofs live in `acceptance_tests`.
#[cfg(test)]
mod v040_state_tests {
    use super::*;
    use crate::ai_config::{AiRole, DEFAULT_BASE_URL, DEFAULT_MAX_TOKENS, DEFAULT_TEMPERATURE};

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-v040-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_with_vault(name: &str) -> (PathBuf, AppState) {
        let root = tmp(name);
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let s = AppState::setup(app_dir, Some(vault_dir));
        (root, s)
    }

    // --- 1. AI 三槽位配置 ----------------------------------------------------

    #[test]
    fn legacy_ai_config_without_new_fields_keeps_old_behaviour() {
        let dir = tmp("legacy-ai");
        fs::write(
            config_path(&dir),
            r#"{"ai":{"base_url":"http://127.0.0.1:3435/v1","api_key":"local","model":"gemini-2.5-flash-lite","max_tokens":2048,"temperature":0.2}}"#,
        )
        .unwrap();
        let cfg = load_config(&dir);
        assert_eq!(cfg.ai.base_url, "http://127.0.0.1:3435/v1");
        assert_eq!(cfg.ai.api_key, "local");
        assert_eq!(cfg.ai.model, "gemini-2.5-flash-lite");
        assert_eq!(cfg.ai.max_tokens, 2048);
        assert!((cfg.ai.temperature - 0.2).abs() < 1e-6, "{}", cfg.ai.temperature);
        // v0.4.0 defaults: 发送前确认默认开启，embedding / vision 空对象（禁用）。
        assert!(cfg.ai.confirm_before_send, "旧配置缺 confirm_before_send → 默认 true");
        assert!(cfg.ai.embedding.model.is_empty() && cfg.ai.embedding.base_url.is_empty());
        assert!(cfg.ai.vision.model.is_empty() && cfg.ai.vision.api_key.is_empty());

        let chat = cfg.ai.role(AiRole::Chat);
        assert!(chat.is_enabled());
        assert_eq!(chat.model(), "gemini-2.5-flash-lite");
        assert_eq!(chat.base_url(), "http://127.0.0.1:3435/v1");
        let embedding = cfg.ai.role(AiRole::Embedding);
        assert!(!embedding.is_enabled(), "空 model → 角色禁用");
        assert_eq!(embedding.model(), "");
        assert_eq!(embedding.base_url(), "http://127.0.0.1:3435/v1", "空 base_url 继承顶层");
        assert_eq!(embedding.api_key(), "local", "空 api_key 继承顶层");
        // Old configs still write the new fields back without breaking.
        save_config(&dir, &cfg).unwrap();
        assert_eq!(load_config(&dir), cfg);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_ai_field_types_fall_back_per_field() {
        let dir = tmp("bad-ai");
        fs::write(
            config_path(&dir),
            r#"{
              "theme": "dark",
              "ai": {
                "base_url": 123,
                "api_key": ["nope"],
                "model": "chat-x",
                "max_tokens": "lots",
                "temperature": "warm",
                "confirm_before_send": "yes",
                "embedding": "nope",
                "vision": { "base_url": 5, "api_key": false, "model": "vision-x" }
              }
            }"#,
        )
        .unwrap();
        let cfg = load_config(&dir);
        assert_eq!(cfg.theme, ThemePref::Dark, "other sections still load");
        assert_eq!(cfg.ai.base_url, DEFAULT_BASE_URL, "坏地址回退默认");
        assert!(cfg.ai.api_key.is_empty());
        assert_eq!(cfg.ai.model, "chat-x", "好字段保留");
        assert_eq!(cfg.ai.max_tokens, DEFAULT_MAX_TOKENS);
        assert!((cfg.ai.temperature - DEFAULT_TEMPERATURE).abs() < 1e-6);
        assert!(cfg.ai.confirm_before_send, "坏布尔回退到安全默认（开启）");
        assert!(cfg.ai.embedding.model.is_empty(), "非对象的角色对象 → 未配置");
        assert_eq!(cfg.ai.vision.model, "vision-x");
        assert!(cfg.ai.vision.base_url.is_empty() && cfg.ai.vision.api_key.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ai_roles_resolve_one_address_three_addresses_and_mixed() {
        let parse = |text: &str| -> AiConfig {
            AiConfig::from_value(&serde_json::from_str(text).unwrap())
        };

        // 1. One address + one key: roles only set a model and inherit address/key.
        let cfg = parse(crate::ai_config::ONE_ADDRESS_EXAMPLE);
        let emb = cfg.role(AiRole::Embedding);
        assert!(emb.is_enabled());
        assert_eq!(emb.base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(emb.api_key(), "local");
        assert_eq!(emb.model(), "qwen3-embedding-8b");
        assert_eq!(cfg.role(AiRole::Vision).model(), "gemini-2.5-flash-lite");
        assert!(cfg.validate().is_ok());

        // 2. Three addresses + three keys: every role uses its own.
        let cfg = parse(crate::ai_config::THREE_ADDRESSES_EXAMPLE);
        assert_eq!(cfg.role(AiRole::Chat).base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(cfg.role(AiRole::Chat).api_key(), "local-chat");
        assert_eq!(cfg.role(AiRole::Embedding).base_url(), "http://127.0.0.1:3436/v1");
        assert_eq!(cfg.role(AiRole::Embedding).api_key(), "local-embedding");
        assert_eq!(cfg.role(AiRole::Vision).base_url(), "http://127.0.0.1:3437/v1");
        assert_eq!(cfg.role(AiRole::Vision).api_key(), "local-vision");
        // Redacted summaries never carry a key.
        let json = serde_json::to_string(&cfg.redacted_roles()).unwrap();
        for secret in ["local-chat", "local-embedding", "local-vision"] {
            assert!(!json.contains(secret), "{secret} leaked into {json}");
            assert!(!format!("{}", cfg.role(AiRole::Embedding)).contains(secret));
        }

        // 3. Mixed: shared address with its own embedding key, vision its own address.
        let cfg = parse(crate::ai_config::MIXED_EXAMPLE);
        let emb = cfg.role(AiRole::Embedding);
        assert_eq!(emb.base_url(), "https://gateway.example.com/v1");
        assert_eq!(emb.api_key(), "YOUR_EMBEDDING_KEY");
        let vis = cfg.role(AiRole::Vision);
        assert_eq!(vis.base_url(), "https://vision.example.com/v1");
        assert_eq!(vis.api_key(), "YOUR_GATEWAY_KEY", "空 api_key 继承顶层");
        assert!(!format!("{}", cfg.validate()).contains("YOUR_GATEWAY_KEY"));
    }

    #[test]
    fn ai_settings_edits_round_trip_roles_and_confirm_switch() {
        let (root, mut s) = state_with_vault("ai-edits");
        s.edits.ai_base_url = TextEdit::new("http://127.0.0.1:3435/v1");
        s.edits.ai_api_key = TextEdit::new("chat-key");
        s.edits.ai_model = TextEdit::new("chat-model");
        s.edits.ai_max_tokens = TextEdit::new("2048");
        s.edits.ai_temperature = TextEdit::new("0.25");
        s.edits.ai_confirm_before_send = false;
        s.edits.ai_embedding_model = TextEdit::new("embed-model");
        s.edits.ai_embedding_api_key = TextEdit::new("embed-key");
        s.edits.ai_vision_base_url = TextEdit::new("http://127.0.0.1:3437/v1");
        s.edits.ai_vision_model = TextEdit::new("vision-model");
        s.apply_ai_settings_from_edits();

        let disk = load_config(&s.app_dir);
        assert_eq!(disk.ai.model, "chat-model");
        assert_eq!(disk.ai.api_key, "chat-key");
        assert_eq!(disk.ai.max_tokens, 2048);
        assert!(!disk.ai.confirm_before_send);
        assert_eq!(disk.ai.embedding.model, "embed-model");
        assert_eq!(disk.ai.embedding.api_key, "embed-key");
        assert!(disk.ai.embedding.base_url.is_empty(), "空 → 继承");
        assert_eq!(disk.ai.role(AiRole::Embedding).base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(disk.ai.role(AiRole::Embedding).api_key(), "embed-key");
        assert_eq!(disk.ai.vision.base_url, "http://127.0.0.1:3437/v1");
        assert_eq!(disk.ai.role(AiRole::Vision).api_key(), "chat-key", "vision key 继承顶层");

        // The edits round-trip back from config (no key is dropped on reload).
        let edits = SettingsEdits::from_config(&disk);
        assert_eq!(edits.ai_embedding_api_key.text, "embed-key");
        assert_eq!(edits.ai_vision_model.text, "vision-model");
        assert!(!edits.ai_confirm_before_send);
        // Resetting the AI section restores every new field.
        s.reset_settings_section(SettingsSection::Ai);
        assert_eq!(s.edits.ai_embedding_model.text, "");
        assert!(s.edits.ai_confirm_before_send, "重置后回到默认开启");
        let _ = fs::remove_dir_all(&root);
    }

    // --- 2. 发送前确认（无网络部分） ------------------------------------------

    #[test]
    fn staged_ai_actions_wait_for_confirmation_and_cancel_is_side_effect_free() {
        let (root, mut s) = state_with_vault("stage-ai");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n原文\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.set_mode(EditorMode::Edit);
        assert!(s.ai_confirm_before_send(), "默认开启发送前确认");

        // 改写: only a draft is produced.
        assert!(s.stage_ai_rewrite());
        let pending = s.pending_ai().expect("改写已暂存").action.clone();
        assert_eq!(pending.kind, crate::ai_confirm::PendingKind::Rewrite);
        assert_eq!(pending.role, "chat");
        assert_eq!(pending.model, s.config.ai.model);
        assert_eq!(pending.target_rel, "a.md");
        assert!(pending.prompt.contains("原文"), "{}", pending.prompt);
        assert!(pending.summary_text().contains("改写"), "{}", pending.summary_text());
        assert!(s.ai.messages.is_empty(), "确认前不得改消息");
        assert!(!s.ai.streaming);

        // 取消: nothing was sent, nothing changed.
        s.cancel_pending_ai();
        assert!(s.ai_pending.is_none());
        assert!(s.ai.messages.is_empty());
        assert!(!s.ai.streaming);

        // A selection is what gets summarized, with its byte range and char count.
        s.editor.set_selection(5, 11); // "原文" = 6 bytes, 2 chars
        assert!(s.stage_ai_summarize());
        let pending = s.pending_ai().unwrap().action.clone();
        assert_eq!(pending.kind, crate::ai_confirm::PendingKind::Summarize);
        assert_eq!(pending.scope, crate::ai_confirm::PendingScope::Selection { start: 5, end: 11 });
        assert_eq!(pending.selection_len, Some(2));
        assert_eq!(pending.char_count, 2);
        s.cancel_pending_ai();

        // With 发送前确认 off the action goes straight to the request path.
        s.config.ai.confirm_before_send = false;
        s.stage_ai_translate();
        assert!(s.ai_pending.is_none(), "关闭确认后不产生草稿");
        assert_eq!(s.ai.messages[0].role, "user");
        assert!(s.ai.messages[0].content.contains("翻译"), "{}", s.ai.messages[0].content);
        // The default config has no chat key: the existing local error path stays.
        assert!(
            s.ai.messages.iter().any(|m| m.error && m.content.contains("API Key")),
            "{:?}",
            s.ai.messages
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn disabled_roles_never_send_and_explain_in_chinese() {
        let (root, mut s) = state_with_vault("disabled-roles");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        // Vision slot unset: 「让 AI 看这张图」 refuses with a Chinese hint.
        assert!(!s.ask_ai_view_image("assets/x.png"));
        let msg = s.toast.clone().unwrap_or_default();
        assert!(msg.contains("vision"), "{msg}");
        assert!(msg.contains("禁用"), "{msg}");
        assert!(s.ai_pending.is_none());
        assert!(s.ai.messages.is_empty(), "no request, no message");

        // Embedding slot unset: the index build refuses and sends nothing.
        s.embed_index.error = None;
        assert!(!s.start_embedding_index_build());
        let err = s.embed_index.error.clone().unwrap_or_default();
        assert!(err.contains("embedding"), "{err}");
        assert!(err.contains("不会发送请求"), "{err}");
        assert!(!s.embed_index.building);
        assert_eq!(s.embedding_status_label(), "未启用：embedding model 未配置：该能力禁用，不会发送请求");

        // A chat model cleared to "" disables chat instead of sending a blank model.
        s.config.ai.model = String::new();
        s.config.ai.confirm_before_send = false;
        s.send_ai("hi".into());
        assert!(s.ai.messages.iter().any(|m| m.error && m.content.contains("未配置")), "{:?}", s.ai.messages);
        assert!(!s.ai.streaming);
        let _ = fs::remove_dir_all(&root);
    }

    // --- 3. 应用前 diff 确认 --------------------------------------------------

    #[test]
    fn apply_preview_cancel_keeps_the_file_byte_identical_and_confirm_matches_the_diff() {
        let (root, mut s) = state_with_vault("apply-preview");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        let original = "# A\n\n原文一行\n";
        fs::write(vault_dir.join("a.md"), original).unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::user("问"), AiMessage::assistant("## 回答\n\n- 一")];

        // Cancel: the preview is dropped and the file bytes never change.
        assert!(s.append_ai_message_to_note(1));
        assert!(s.pending_apply().is_some(), "diff 预览已生成");
        assert_eq!(s.tabs[0].draft, original, "预览阶段草稿不变");
        s.cancel_apply_preview();
        assert!(s.apply_preview.is_none());
        assert_eq!(fs::read(vault_dir.join("a.md")).unwrap(), original.as_bytes());
        assert!(!s.tabs[0].dirty);

        // Confirm: the file becomes exactly the text the preview proposed.
        assert!(s.append_ai_message_to_note(1));
        let proposed = s.pending_apply().unwrap().preview.proposed().to_string();
        let diff = s.pending_apply().unwrap().preview.diff_text();
        assert!(diff.contains("+## AI 回答"), "{diff}");
        assert!(s.confirm_apply_preview());
        assert_eq!(fs::read_to_string(vault_dir.join("a.md")).unwrap(), proposed);
        assert_eq!(s.tabs[0].draft, proposed);
        assert!(!s.tabs[0].dirty, "应用后已保存");

        // Replace a selection through the same layer, and refuse a stale preview.
        fs::write(vault_dir.join("b.md"), "第一行\n第二行\n").unwrap();
        s.refresh_vault();
        s.open_note("b.md");
        s.set_mode(EditorMode::Edit);
        s.ai.messages.push(AiMessage::assistant("替换后"));
        let idx = s.ai.messages.len() - 1;
        let start = s.editor.text.find("第二行").unwrap();
        let end = s.editor.text.len();
        assert!(s.preview_replace_ai_message(idx, start, end));
        s.editor.text.push_str("外部改动\n");
        assert!(!s.confirm_apply_preview(), "笔记在预览后变了 → 拒绝应用");
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), "第一行\n第二行\n");
        assert!(s.apply_preview.is_none(), "过期预览已被丢弃");

        // Re-preview against the current text using the editor selection helper, then confirm.
        let start = s.editor.text.find("第二行").unwrap();
        let end = s.editor.text.len();
        s.editor.set_selection(end, end);
        assert!(!s.preview_replace_selection_ai_message(idx), "没有选区时只 toast");
        s.editor.set_selection(start, end);
        assert!(s.preview_replace_selection_ai_message(idx));
        assert!(s.confirm_apply_preview());
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), "第一行\n替换后");
        // A staged pre-send draft does not survive a note switch.
        s.config.ai.confirm_before_send = true;
        assert!(s.stage_ai_summarize());
        assert!(s.ai_pending.is_some());
        s.open_note("a.md");
        assert!(s.ai_pending.is_none(), "换笔记后草稿作废");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn apply_preview_refuses_error_empty_and_missing_target() {
        let (root, mut s) = state_with_vault("apply-reject");
        s.ai.messages = vec![AiMessage::assistant("答")];
        assert!(!s.append_ai_message_to_note(0), "没有打开的笔记");
        assert!(s.apply_preview.is_none());

        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.ai.messages = vec![AiMessage::error("boom"), AiMessage::assistant("   ")];
        assert!(!s.append_ai_message_to_note(0), "错误气泡不能应用");
        assert!(s.apply_preview.is_none());
        assert!(!s.append_ai_message_to_note(1), "空回答不能应用");
        assert!(s.apply_preview.is_none());
        assert!(!s.append_ai_message_to_note(99), "越界索引");
        assert!(s.apply_preview.is_none());
        s.ai.messages = vec![AiMessage::assistant("答")];
        assert!(!s.preview_replace_ai_message(0, 0, 9999), "越界选区");
        assert!(s.apply_preview.is_none());
        assert!(
            s.preview_replace_ai_message(0, 4, 1),
            "反向选区按大小归一化后仍可预览: {}",
            s.toast.clone().unwrap_or_default()
        );
        s.apply_preview = None;
        assert!(!s.confirm_apply_preview(), "没有预览时 confirm 无副作用");
        let _ = fs::remove_dir_all(&root);
    }

    // --- 4. 默认预览 / 新建编辑 ------------------------------------------------

    #[test]
    fn existing_notes_open_in_preview_and_new_notes_in_edit() {
        let (root, mut s) = state_with_vault("default-preview");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("已有.md"), "# 已有\n\n正文\n").unwrap();
        fs::write(vault_dir.join("空.md"), "").unwrap();
        fs::write(vault_dir.join("另外.md"), "# 另外\n\n内容\n").unwrap();
        s.refresh_vault();

        s.open_note("已有.md");
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Preview, "已有笔记默认预览");
        s.open_note("空.md");
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit, "空笔记进编辑模式");

        let rel = s.new_note().expect("new note");
        assert_eq!(s.active_tab().unwrap().note_path, rel);
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit, "新建笔记进编辑模式");

        s.open_daily();
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit, "每日笔记进编辑模式");

        // ⌘E still toggles both ways.
        s.toggle_mode();
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Preview);
        s.toggle_mode();
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit);

        // The setting turns the default back into edit for existing notes.
        s.config.open_existing_in_preview = false;
        s.open_note("另外.md");
        assert_eq!(s.active_tab().unwrap().mode, EditorMode::Edit);
        let _ = fs::remove_dir_all(&root);
    }

    // --- 5. 自动链接 / 6. embedding 状态 / 7. 视图 / 8. 布局 -------------------

    #[test]
    fn links_graph_is_cached_and_exposes_outgoing_backlinks_mentions_and_related() {
        let (root, mut s) = state_with_vault("links");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("甲笔记.md"), "# 甲笔记\n\n见 [[乙笔记]]。\n").unwrap();
        fs::write(vault_dir.join("乙笔记.md"), "# 乙笔记\n\n提到甲笔记但没有链接。\n").unwrap();
        fs::write(vault_dir.join("丙笔记.md"), "# 丙笔记\n\n见 [[甲笔记]] 和 [[不是笔记]]。\n").unwrap();
        s.refresh_vault();
        assert!(s.links_stale(), "新建后需要重建链接图");
        s.open_note("甲笔记.md");
        let links = s.current_links();
        assert_eq!(links.rel, "甲笔记.md");
        assert_eq!(links.outgoing.len(), 1);
        assert_eq!(links.outgoing[0].target, "乙笔记");
        assert_eq!(links.backlinks.iter().map(|b| b.rel.as_str()).collect::<Vec<_>>(), vec!["丙笔记.md"]);
        assert!(
            links.unlinked_mentions.iter().any(|m| m.rel == "乙笔记.md"),
            "未链接提及: {:?}",
            links.unlinked_mentions
        );
        assert!(!s.links_stale(), "缓存热了");

        // Cached: a second query does not rebuild.
        assert!(!s.ensure_links());
        // Related falls back to keywords (no embedding index) and never writes anything.
        let related = s.related_notes_current(5);
        assert!(related.iter().all(|r| r.rel != "甲笔记.md"), "{related:?}");
        assert!(related.iter().any(|r| r.rel == "丙笔记.md"), "{related:?}");
        // Saving a note drops the cache so the next query sees the new text.
        fs::write(vault_dir.join("甲笔记.md"), "# 甲笔记\n\n现在链接 [[丙笔记]]。\n").unwrap();
        s.set_mode(EditorMode::Edit);
        s.editor.text = "# 甲笔记\n\n现在链接 [[丙笔记]]。\n".into();
        s.flush_editor_to_tab();
        assert!(s.save_active());
        assert!(s.links_stale(), "保存后链接图失效");
        let links = s.current_links();
        assert_eq!(
            links.outgoing.iter().map(|l| l.target.as_str()).collect::<Vec<_>>(),
            vec!["丙笔记"]
        );
        // A missing wikilink target is reported, never created.
        assert!(links.outgoing.iter().all(|l| l.is_missing() || l.resolved.is_some()));
        assert!(!vault_dir.join("不是笔记.md").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn embedding_index_key_is_path_free_and_state_reports_missing_damaged_ready() {
        let (root, mut s) = state_with_vault("embed-state");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n正文\n").unwrap();
        s.refresh_vault();

        // The directory key is a digest, not the vault path.
        let key = vault_index_key(&vault_dir);
        assert_eq!(key.len(), 16);
        assert!(key.chars().all(|c| c.is_ascii_hexdigit()), "{key}");
        assert!(!key.contains("vault"), "key must not leak the path: {key}");
        let dir = embed_index_dir(&s.app_dir, &vault_dir);
        assert!(dir.starts_with(s.app_dir.join(EMBED_INDEX_DIR)));

        // No index on disk + no embedding model: disabled with a Chinese reason.
        assert!(!s.embedding_role_enabled());
        assert_eq!(s.embedding_index_len(), 0);
        assert!(s.embedding_status_label().starts_with("未启用"));

        // Enable the role: the status becomes 「未建立索引」 (still no request).
        s.config.ai.embedding.model = "embed-x".into();
        assert!(s.embedding_role_enabled());
        s.ensure_embed_index();
        assert_eq!(s.embed_index.status, EmbedIndexStatus::Missing);
        assert_eq!(s.embedding_status_label(), "未建立索引");

        // A ready index on disk is loaded.
        let mut index = crate::embed::EmbedIndex::open(&dir);
        index.ensure_model("embed-x");
        index
            .update(
                &[crate::embed::NoteText::new("a.md", "sha-a", "A: 正文")],
                &mut |_| Ok(vec![0.5, 0.5, 0.5]),
            );
        index.save().unwrap();
        s.embed_index.vault_key = None;
        s.embed_index.index = None;
        s.ensure_embed_index();
        assert_eq!(s.embed_index.status, EmbedIndexStatus::Ready);
        assert_eq!(s.embedding_index_len(), 1);
        assert_eq!(s.embedding_status_label(), "索引就绪");

        // 「重建索引」 clears the stored vectors; the note itself is untouched.
        assert!(s.reset_embedding_index());
        assert_eq!(s.embedding_index_len(), 0);
        assert_eq!(s.embed_index.status, EmbedIndexStatus::Missing);
        assert_eq!(fs::read_to_string(vault_dir.join("a.md")).unwrap(), "# A\n\n正文\n");

        // A damaged index degrades to an empty one with a Chinese hint, never a panic.
        fs::write(dir.join(crate::embed::MANIFEST_FILE), "{ not json").unwrap();
        s.embed_index.vault_key = None;
        s.embed_index.index = None;
        s.ensure_embed_index();
        assert!(matches!(s.embed_index.status, EmbedIndexStatus::Damaged(_)), "{:?}", s.embed_index.status);
        assert_eq!(s.embedding_index_len(), 0);
        assert!(s.embedding_status_label().contains("索引损坏"));
        let _ = fs::remove_dir_all(&root);
    }

    /// One-shot OpenAI-embeddings mock (std only). Returns the base URL and a handle
    /// yielding the raw request.
    fn start_embed_mock(vector: &'static str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = format!(r#"{{"data":[{{"embedding":{vector}}}]}}"#);
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut expected: Option<usize> = None;
            loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if expected.is_none() {
                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..pos]).to_string();
                        let len = head
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.trim()
                                    .eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        expected = Some(pos + 4 + len);
                    }
                }
                if expected.is_some_and(|total| buf.len() >= total) {
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (format!("http://{addr}/v1"), handle)
    }

    // L2 P1-8: the embedding build prepares note texts on the worker thread (the UI call
    // no longer reads/truncates/hashes the vault) and still updates + saves the index.
    #[test]
    fn embedding_build_prepares_texts_in_the_background_and_updates_the_index() {
        let (root, mut s) = state_with_vault("embed-build");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n正文\n").unwrap();
        s.refresh_vault();
        let (base, mock) = start_embed_mock("[0.25,0.5]");
        s.config.ai.embedding =
            AiRoleSettings { base_url: base, api_key: "sk-test".into(), model: "embed-x".into() };
        assert!(s.body_cache.is_empty());
        assert!(s.start_embedding_index_build());
        assert!(s.embed_index.building);
        assert_eq!(s.embed_index.total, 1);
        assert!(s.body_cache.is_empty(), "preparation must not run on the UI thread");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.embed_index.building && std::time::Instant::now() < deadline {
            let _ = s.poll_embedding_index();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!s.embed_index.building, "background build finishes");
        let summary = s.embed_index.last_summary.clone().unwrap_or_default();
        assert!(summary.contains("新增 1"), "{summary}");
        assert_eq!(s.embedding_index_len(), 1);
        assert_eq!(s.embed_index.total, 1);
        let request = mock.join().unwrap();
        assert!(request.contains("embed-x"), "{request}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn saved_views_load_persist_and_stay_isolated_per_vault() {
        let (root, mut s) = state_with_vault("views");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::create_dir_all(vault_dir.join("项目")).unwrap();
        fs::write(vault_dir.join("项目/a.md"), "# A\n\n紫水晶 项目\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n\nother\n").unwrap();
        s.refresh_vault();
        assert!(s.saved_views().is_empty(), "还没有 views.json");

        let id = s.add_saved_view("紫水晶", "紫水晶", None, None).expect("added");
        assert_eq!(s.saved_views().len(), 1);
        let path = vault_dir.join(".runenote/views.json");
        assert!(path.exists(), "views.json 写在 vault 的隐藏目录里");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "views.json 只给 owner");
        }
        assert!(
            s.vault.as_ref().unwrap().notes.iter().all(|n| !n.rel.starts_with(".runenote/")),
            "隐藏目录不参与扫描"
        );

        assert!(s.open_saved_view(&id));
        assert_eq!(s.active_view_id.as_deref(), Some(id.as_str()));
        assert_eq!(s.view_results(&id), vec!["项目/a.md".to_string()]);
        assert!(s.active_view().is_some());

        // Validation: duplicate / empty names are refused and leave the store alone.
        assert!(s.add_saved_view("紫水晶", "x", None, None).is_err());
        assert!(s.add_saved_view("   ", "x", None, None).is_err());
        assert_eq!(s.saved_views().len(), 1);

        // Update in place keeps the id and re-runs the query.
        let mut view = s.saved_views()[0].clone();
        view.query = "other".into();
        s.update_saved_view(&id, view).expect("updated");
        assert_eq!(s.view_results(&id), vec!["b.md".to_string()]);

        // Switching vault: no views, no results, nothing leaks over.
        let other = root.join("vault2");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("x.md"), "# X\n").unwrap();
        s.switch_vault(&other).expect("switched");
        assert!(s.saved_views().is_empty(), "视图属于各自的 vault");
        assert!(s.active_view_id.is_none());
        assert!(s.view_results.is_empty());

        // Switching back reloads the first vault's views from disk.
        s.switch_vault(&vault_dir).expect("switched back");
        assert_eq!(s.saved_views().len(), 1);
        let id = s.saved_views()[0].id.clone();
        assert!(s.remove_saved_view(&id));
        assert!(s.saved_views().is_empty());
        assert!(crate::views::ViewsStore::load(&vault_dir).unwrap().views().is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    // The index only narrows the candidate bodies; the exact matcher still decides.
    // Both paths must return byte-identical view results.
    #[test]
    fn view_results_narrowed_by_index_match_the_full_scan() {
        let (root, mut s) = state_with_vault("views-narrow");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("body.md"), "alpha beta both\n").unwrap();
        fs::write(vault_dir.join("alpha title beta.md"), "unrelated body\n").unwrap();
        fs::write(vault_dir.join("alpha-only.md"), "alpha only\n").unwrap();
        fs::write(vault_dir.join("tagged.md"), "---\ntags: [proj]\n---\nalpha beta\n").unwrap();
        s.refresh_vault();

        let full_scan = |s: &mut AppState, view: crate::views::View| {
            let v = s.vault.as_ref().unwrap();
            let mut bodies: Vec<(String, String)> = Vec::new();
            for n in &v.notes {
                if let Ok(c) = vault::read_note(&v.root, &n.rel) {
                    bodies.push((n.rel.clone(), vault::split_frontmatter(&c).1.to_string()));
                }
            }
            let borrowed: Vec<(&str, &str)> =
                bodies.iter().map(|(r, b)| (r.as_str(), b.as_str())).collect();
            crate::views::apply_view_borrowed(
                &crate::views::ViewSpec::User(view),
                &v.notes,
                &borrowed,
                SAVED_VIEW_RESULT_LIMIT,
            )
        };

        let id = s.add_saved_view("两词", "alpha beta", None, None).expect("added");
        let view = s.saved_views().iter().find(|v| v.id == id).unwrap().clone();
        let got = s.view_results(&id);
        assert_eq!(got, full_scan(&mut s, view), "index prefilter must not change results");

        // Tag filters skip the narrowing path; results still come from the same matcher.
        let id = s.add_saved_view("带标签", "alpha", None, Some(vec!["proj".into()])).expect("added");
        let view = s.saved_views().iter().find(|v| v.id == id).unwrap().clone();
        let got = s.view_results(&id);
        assert_eq!(got, full_scan(&mut s, view));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn views_form_creates_edits_deletes_and_reports_errors() {
        let (root, mut s) = state_with_vault("views-form");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();

        // Create: fields are trimmed, folder/tags become Some, and the file lands on disk.
        s.views_form_open_new();
        assert!(s.views_form.open);
        s.views_form.name = TextEdit::new("表单视图");
        s.views_form.query = TextEdit::new("a");
        s.views_form.folder = TextEdit::new("项目");
        s.views_form.tags = TextEdit::new("工作, 2026");
        s.views_form_submit();
        assert!(!s.views_form.open, "a successful save closes the form");
        assert!(s.views_form.error.is_none());
        assert_eq!(s.saved_views().len(), 1);
        let stored = crate::views::ViewsStore::load(&vault_dir).unwrap();
        assert_eq!(stored.views().len(), 1, "the form persists through the store");
        let saved = &stored.views()[0];
        assert_eq!(saved.name, "表单视图");
        assert_eq!(saved.folder.as_deref(), Some("项目"));
        assert_eq!(
            saved.tags.as_deref(),
            Some(&["工作".to_string(), "2026".to_string()][..])
        );
        let id = saved.id.clone();

        // Empty / duplicate names keep the form open with an inline error, nothing written.
        s.views_form_open_new();
        s.views_form.name = TextEdit::new("   ");
        s.views_form_submit();
        assert!(s.views_form.open);
        assert_eq!(s.views_form.error.as_deref(), Some("视图名称不能为空"));
        s.views_form.name = TextEdit::new("表单视图");
        s.views_form_submit();
        assert!(s.views_form.open);
        assert_eq!(s.views_form.error.as_deref(), Some("已有同名视图"));
        assert_eq!(crate::views::ViewsStore::load(&vault_dir).unwrap().views().len(), 1);

        // Edit: pre-filled, id stable, new query persisted.
        s.views_form_open_edit(&id);
        assert_eq!(s.views_form.name.text, "表单视图");
        assert_eq!(s.views_form.editing.as_deref(), Some(id.as_str()));
        assert_eq!(s.views_form.tags.text, "工作, 2026");
        s.views_form.query = TextEdit::new("b");
        s.views_form_submit();
        assert!(!s.views_form.open);
        let stored = crate::views::ViewsStore::load(&vault_dir).unwrap();
        assert_eq!(stored.views()[0].id, id);
        assert_eq!(stored.views()[0].query, "b");

        // Delete is two-step: the first press only arms it.
        s.views_form_open_edit(&id);
        assert!(!s.views_form_delete());
        assert!(s.views_form.delete_armed);
        assert_eq!(s.saved_views().len(), 1);
        assert!(s.views_form_delete());
        assert!(!s.views_form.open);
        assert!(crate::views::ViewsStore::load(&vault_dir).unwrap().views().is_empty());

        // Switching vault drops an open form bound to the old views.
        s.views_form_open_new();
        let other = root.join("vault2");
        fs::create_dir_all(&other).unwrap();
        s.switch_vault(&other).unwrap();
        assert!(!s.views_form.open);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn layouts_load_switch_save_and_reject_unknown_names() {
        let (root, mut s) = state_with_vault("layouts");
        assert_eq!(s.active_layout_name(), "workbench", "默认布局");
        assert_eq!(s.effective_layout().label, "默认 · 阅读工作台");
        assert_eq!(s.left_width, 240.0, "宽度跟着布局预设");
        assert_eq!(s.right_width, 320.0);

        // Switch: written to app_dir/layouts.json and the panel widths follow.
        assert!(s.set_layout("studio"));
        assert_eq!(s.active_layout_name(), "studio");
        assert_eq!(s.left_width, 220.0);
        assert_eq!(s.right_width, 380.0);
        let path = crate::layout::layout_path(&s.app_dir);
        assert!(path.exists(), "layouts.json 已写入");
        assert_eq!(crate::layout::LayoutConfig::load_path(&path).active_name(), "studio");
        assert!(s.layout_preset_names().iter().any(|n| n == "reading"));

        // Unknown name: false, nothing changes.
        assert!(!s.set_layout("nope"));
        assert_eq!(s.active_layout_name(), "studio");
        assert_eq!(s.left_width, 220.0);

        // An external edit is picked up by the focus reload (and only then).
        fs::write(&path, r#"{"version":1,"active":"reading"}"#).unwrap();
        assert!(s.reload_layout_config(), "文件变了 → 重新加载");
        assert_eq!(s.active_layout_name(), "reading");
        assert_eq!(s.left_width, 220.0);
        assert_eq!(s.right_width, 360.0);
        assert!(!s.reload_layout_config(), "文件没变 → 空操作");

        // Bad JSON falls back to the built-ins with a diagnostic note.
        fs::write(&path, "{ not json").unwrap();
        assert!(s.reload_layout_config());
        assert_eq!(s.active_layout_name(), "workbench");
        assert!(!s.layout_diagnostics().is_empty(), "坏 JSON 留下诊断信息");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn legacy_widths_migrate_into_the_workbench_preset() {
        let root = tmp("legacy-widths");
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let mut cfg = Config::default();
        cfg.left_width = 300.0;
        cfg.right_width = 400.0;
        save_config(&app_dir, &cfg).unwrap();
        let s = AppState::setup(app_dir, Some(vault_dir));
        assert_eq!(s.left_width, 300.0, "旧 left_width 迁移进 workbench");
        assert_eq!(s.right_width, 400.0, "旧 right_width 迁移进 workbench");
        assert_eq!(s.active_layout_name(), "workbench");
        let _ = fs::remove_dir_all(&root);
    }
}

/// P1 multi-note: retrieval settings, scope, configurable budgets and the cross-note
/// rewrite diff confirmation. Kept in its own module so the P0 search tests stay as-is.
#[cfg(test)]
mod multi_note_p1_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-p1-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn state_with_vault(name: &str) -> (PathBuf, AppState) {
        let root = tmp(name);
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let s = AppState::setup(app_dir, Some(vault_dir));
        (root, s)
    }

    fn candidate_message(text: &str) -> AiMessage {
        AiMessage::assistant(text)
    }

    // 旧 config.json 没有 ai_search：全部走默认；自定义值能 roundtrip；手改的离谱值在加载时被 clamp。
    #[test]
    fn ai_search_config_defaults_roundtrips_and_clamps() {
        let dir = tmp("config");
        fs::write(config_path(&dir), r#"{"theme":"dark"}"#).unwrap();
        let cfg = load_config(&dir);
        assert_eq!(cfg.ai_search, AiSearchConfig::default());
        assert!(cfg.ai_search.auto_attach, "auto attach defaults on");
        assert_eq!(cfg.ai_search.scope, AiSearchScope::Vault);
        assert_eq!(
            (
                cfg.ai_search.effective_top_k(),
                cfg.ai_search.effective_snippet_chars(),
                cfg.ai_search.effective_total_chars()
            ),
            (6, 600, 4_000)
        );

        let mut custom = Config::default();
        custom.ai_search = AiSearchConfig {
            auto_attach: false,
            scope: AiSearchScope::CurrentFolder,
            top_k: 3,
            snippet_chars: 250,
            total_chars: 900,
        };
        save_config(&dir, &custom).unwrap();
        assert_eq!(load_config(&dir).ai_search, custom.ai_search);

        fs::write(
            config_path(&dir),
            r#"{"ai_search":{"auto_attach":true,"scope":"current_folder","top_k":0,"snippet_chars":999999,"total_chars":1}}"#,
        )
        .unwrap();
        let back = load_config(&dir);
        assert_eq!(back.ai_search.top_k, AI_SEARCH_TOP_K_MIN);
        assert_eq!(back.ai_search.snippet_chars, AI_SEARCH_SNIPPET_MAX);
        assert_eq!(back.ai_search.total_chars, AI_SEARCH_TOTAL_MIN);
        assert_eq!(back.ai_search.scope, AiSearchScope::CurrentFolder);
        let _ = fs::remove_dir_all(&dir);
    }

    // 自定义提问：开关关着不检索；打开自动附带；无命中按原行为继续（仍发出提问）。
    #[test]
    fn auto_attach_switch_and_zero_hits_keep_the_original_behaviour() {
        let (root, mut s) = state_with_vault("auto");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("n1.md"), "# N1\n\n紫水晶 项目记录\n").unwrap();
        s.refresh_vault();

        s.config.ai_search.auto_attach = false;
        s.send_ai("紫水晶".into());
        assert!(s.ai.sources.is_empty(), "{:?}", s.ai.sources);
        assert!(s.ai.last_related.is_none());

        s.config.ai_search.auto_attach = true;
        s.send_ai("紫水晶".into());
        assert_eq!(s.ai.sources.len(), 1, "{:?}", s.ai.sources);
        assert_eq!(s.ai.sources[0].rel, "n1.md");
        assert_eq!(s.ai.sources_query.as_deref(), Some("紫水晶"));
        let sys = s.ai_system_prompt_with_related(None, s.ai.last_related.as_ref());
        assert!(sys.contains("# Related Notes"), "{sys}");
        assert!(sys.contains("[[n1.md]]"), "{sys}");

        // No hit: no related payload, but the question still goes out unchanged.
        let before = s.ai.messages.len();
        s.send_ai("完全不存在的关键词组合".into());
        assert!(s.ai.sources.is_empty());
        assert!(s.ai.last_related.is_none());
        assert!(s.ai.messages.len() > before);
        assert_eq!(s.ai.messages[before].role, "user");
        assert!(s.ai.messages[before].content.contains("完全不存在的关键词组合"));
        let _ = fs::remove_dir_all(&root);
    }

    // 自动附带做了签名缓存：同一提问 + 同一设置 + 同一 vault 代次在 TTL 内不重复校验全库；
    // 换提问、rescan（代次变化）或超过 TTL 都会失效重算。
    #[test]
    fn auto_attach_caches_by_signature_and_invalidates_on_vault_change_and_ttl() {
        let (root, mut s) = state_with_vault("auto-cache");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("n1.md"), "# N1\n\n紫水晶 项目记录\n").unwrap();
        fs::write(vault_dir.join("n2.md"), "# N2\n\n别的内容\n").unwrap();
        s.refresh_vault();
        s.config.ai_search.auto_attach = true;

        let base = body_cache_stat_count();
        let first = s.auto_related_for("紫水晶");
        let after_first = body_cache_stat_count();
        assert!(after_first > base, "第一个查询要校验全库");
        assert_eq!(first.as_ref().map(|b| b.notes.len()), Some(1));

        let second = s.auto_related_for("紫水晶");
        assert_eq!(
            body_cache_stat_count(),
            after_first,
            "同一签名在 TTL 内不得再次全库校验"
        );
        assert_eq!(second, first, "缓存命中返回同一结果");

        // 换一个提问 = 换签名：重新校验。
        s.auto_related_for("别的内容");
        assert!(body_cache_stat_count() > after_first, "不同提问应重算");

        // vault 变更（rescan 提升代次）后旧缓存失效。
        let before_change = body_cache_stat_count();
        s.refresh_vault();
        s.auto_related_for("紫水晶");
        assert!(
            body_cache_stat_count() > before_change,
            "vault 变更后必须重算"
        );

        // TTL 过期后同样失效。
        let before_expiry = body_cache_stat_count();
        if let Some(c) = s.ai.auto_cache.as_mut() {
            c.at = std::time::Instant::now()
                - AppState::AUTO_ATTACH_CACHE_TTL
                - std::time::Duration::from_secs(1);
        }
        s.auto_related_for("紫水晶");
        assert!(body_cache_stat_count() > before_expiry, "过期条目必须重算");
        let _ = fs::remove_dir_all(&root);
    }

    // 关键词 AND 无命中时回退 OR：分居两篇的命中都能捞到；一旦有整行 AND 命中，保持原语义。
    #[test]
    fn retrieval_falls_back_to_or_only_when_and_has_no_hits() {
        let (root, mut s) = state_with_vault("or-fallback");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n\n紫水晶\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n\n项目\n").unwrap();
        s.refresh_vault();

        s.ai.input = TextEdit::new("紫水晶 项目");
        s.send_ai_search_notes();
        let mut rels: Vec<&str> = s.ai.sources.iter().map(|n| n.rel.as_str()).collect();
        rels.sort();
        assert_eq!(
            rels,
            vec!["a.md", "b.md"],
            "AND 无命中后 OR 应返回两篇: {rels:?}"
        );

        // 现在有一篇同时含两个词：AND 有命中，只返回它，不再放宽。
        fs::write(vault_dir.join("c.md"), "# C\n\n紫水晶 项目 一起\n").unwrap();
        s.refresh_vault();
        s.ai.input = TextEdit::new("紫水晶 项目");
        s.send_ai_search_notes();
        let rels: Vec<&str> = s.ai.sources.iter().map(|n| n.rel.as_str()).collect();
        assert_eq!(rels, vec!["c.md"], "AND 有命中时保持原语义: {rels:?}");
        let _ = fs::remove_dir_all(&root);
    }

    // 当前文件夹范围：只搜当前笔记目录子树；切回全库恢复；没有打开的笔记时回退全库。
    #[test]
    fn current_folder_scope_filters_retrieval_and_falls_back_without_a_note() {
        let (root, mut s) = state_with_vault("scope");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::create_dir_all(vault_dir.join("项目")).unwrap();
        fs::create_dir_all(vault_dir.join("其他")).unwrap();
        fs::write(vault_dir.join("项目/当前.md"), "# 当前\n\n无关键词\n").unwrap();
        fs::write(vault_dir.join("项目/周报.md"), "# 周报\n\n紫水晶 项目\n").unwrap();
        fs::write(vault_dir.join("其他/笔记.md"), "# 笔记\n\n紫水晶 其他\n").unwrap();
        s.refresh_vault();
        s.open_note("项目/当前.md");

        s.config.ai_search.scope = AiSearchScope::CurrentFolder;
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        let rels: Vec<&str> = s.ai.sources.iter().map(|n| n.rel.as_str()).collect();
        assert_eq!(rels, vec!["项目/周报.md"], "{rels:?}");

        s.config.ai_search.scope = AiSearchScope::Vault;
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        let rels: Vec<&str> = s.ai.sources.iter().map(|n| n.rel.as_str()).collect();
        assert_eq!(rels, vec!["其他/笔记.md", "项目/周报.md"], "{rels:?}");

        // No active note: the folder scope falls back to the whole vault instead of empty.
        s.tabs.clear();
        s.active_tab = None;
        s.config.ai_search.scope = AiSearchScope::CurrentFolder;
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert_eq!(s.ai.sources.len(), 2, "{:?}", s.ai.sources);
        let _ = fs::remove_dir_all(&root);
    }

    // top-k / 每篇片段 / 总预算来自配置，并且都参与截断。
    #[test]
    fn retrieval_budgets_come_from_config_and_truncate() {
        let (root, mut s) = state_with_vault("budget");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        for i in 0..5 {
            // Short lines so each snippet really fills its 120-char budget.
            let body = format!("# N{i}\n\n紫水晶\n{}\n", "填充行\n".repeat(100));
            fs::write(vault_dir.join(format!("n{i}.md")), body).unwrap();
        }
        s.refresh_vault();
        s.config.ai_search.top_k = 2;
        s.config.ai_search.snippet_chars = 120;
        s.config.ai_search.total_chars = 200;
        s.ai.input = TextEdit::new("紫水晶");
        s.send_ai_search_notes();
        assert!(s.ai.sources.len() <= 2, "{:?}", s.ai.sources);
        assert!(s.ai.sources_truncated, "200 chars cannot hold 2 x 120");
        for n in &s.ai.sources {
            assert!(n.snippet.chars().count() <= 120, "{}: {}", n.rel, n.snippet.chars().count());
        }
        let total: usize = s.ai.sources.iter().map(|n| n.snippet.chars().count()).sum();
        assert!(total <= 200, "{total}");
        let sys = s.ai_system_prompt_with_related(None, s.ai.last_related.as_ref());
        assert!(sys.contains("200"), "the truncation note uses the configured budget: {sys}");

        // Out-of-range values clamp at use.
        let bad = AiSearchConfig { top_k: 0, snippet_chars: 0, total_chars: 0, ..Default::default() };
        assert_eq!(bad.effective_top_k(), AI_SEARCH_TOP_K_MIN);
        assert_eq!(bad.effective_snippet_chars(), AI_SEARCH_SNIPPET_MIN);
        assert_eq!(bad.effective_total_chars(), AI_SEARCH_TOTAL_MIN);
        let _ = fs::remove_dir_all(&root);
    }

    // 跨笔记改写走发送前确认；取消零副作用；发送后记录目标与 base sha，候选答案才有预览入口。
    #[test]
    fn cross_note_rewrite_stages_with_confirmation_and_records_the_target() {
        let (root, mut s) = state_with_vault("cross-stage");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), "# B\n\n原文\n").unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        s.config.ai.confirm_before_send = true;

        assert!(s.stage_cross_note_rewrite("b.md"));
        let pending = s.pending_ai().expect("staged").clone();
        assert_eq!(pending.action.kind, crate::ai_confirm::PendingKind::CrossRewrite);
        assert_eq!(pending.action.target_rel, "b.md");
        assert!(!pending.action.include_note, "the target is in the prompt, not the active note");
        assert!(pending.action.prompt.contains("原文"), "{}", pending.action.prompt);
        assert!(pending.action.summary_text().contains("目标笔记全文"), "{}", pending.action.summary_text());
        let seed = pending.meta.cross.clone().expect("sha baseline");
        assert_eq!(seed.rel, "b.md");
        assert_eq!(seed.base_sha, crate::sync::sha256_hex("# B\n\n原文\n".as_bytes()));
        s.cancel_pending_ai();
        assert!(s.ai.messages.is_empty(), "cancel sends nothing");
        assert!(s.ai.cross_target.is_none());

        // Sending (here against a listener that never answers) records the answer bubble.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        s.config.ai.base_url = format!("http://{addr}/v1");
        s.config.ai.api_key = "sk-test-not-real".into();
        s.config.ai.model = "mock".into();
        s.config.ai.confirm_before_send = false;
        assert!(s.stage_cross_note_rewrite("b.md"));
        let target = s.ai.cross_target.clone().expect("target recorded");
        assert_eq!(target.rel, "b.md");
        assert_eq!(target.message_index, s.ai.messages.len() - 1);
        assert_eq!(s.ai.messages.last().unwrap().role, "assistant");
        s.stop_ai();
        drop(listener);
        let _ = fs::remove_dir_all(&root);
    }

    // 预览不写盘、取消不写；外部改动与未保存草稿都拒绝；确认后原子写入。
    #[test]
    fn cross_note_preview_cancel_conflict_and_confirm() {
        let (root, mut s) = state_with_vault("cross-apply");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        let original = "# B\n\n原文\n";
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), original).unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        let base_sha = crate::sync::sha256_hex(original.as_bytes());
        s.ai.messages = vec![candidate_message("```markdown\n# B\n\n改后\n```\n")];
        s.ai.cross_target = Some(CrossTarget {
            rel: "b.md".into(),
            base_sha: base_sha.clone(),
            message_index: 0,
        });

        // Preview then cancel: the file is byte-identical and the preview is gone.
        assert!(s.preview_cross_note_rewrite(0));
        assert!(s.cross_apply.is_some());
        s.cancel_cross_apply();
        assert!(s.cross_apply.is_none());
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), original);

        // External change after the preview: refused, external content kept.
        assert!(s.preview_cross_note_rewrite(0));
        fs::write(vault_dir.join("b.md"), "# B\n\n外部改的\n").unwrap();
        assert!(!s.confirm_cross_apply());
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), "# B\n\n外部改的\n");
        assert!(s.cross_apply.is_none(), "a conflicted preview is dropped");
        assert!(s.toast.as_deref().unwrap_or("").contains("sha"), "{:?}", s.toast);

        // Restore and stage an unsaved draft in an open tab: refused, disk untouched.
        fs::write(vault_dir.join("b.md"), original).unwrap();
        s.refresh_vault();
        s.open_note("b.md");
        // Keep b.md open in a tab but return the AI conversation to a.md (switching notes
        // binds that note's chat, so the cross target is set afterwards).
        s.open_note("a.md");
        let idx = s.tabs.iter().position(|t| t.note_path == "b.md").expect("b.md tab");
        s.ai.messages = vec![candidate_message("```markdown\n# B\n\n改后\n```\n")];
        s.ai.cross_target =
            Some(CrossTarget { rel: "b.md".into(), base_sha: base_sha.clone(), message_index: 0 });
        s.tabs[idx].draft = "# B\n\n未保存草稿\n".into();
        s.tabs[idx].dirty = true;
        assert!(s.preview_cross_note_rewrite(0));
        assert!(!s.confirm_cross_apply());
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), original);
        assert!(s.toast.as_deref().unwrap_or("").contains("未保存"), "{:?}", s.toast);

        // Clean open tab: confirm updates the tab, saves it and clears the pending target.
        s.tabs[idx].draft = original.into();
        s.tabs[idx].dirty = false;
        assert!(s.preview_cross_note_rewrite(0));
        let proposed = s.cross_apply.as_ref().unwrap().preview.proposed().to_string();
        assert!(s.confirm_cross_apply());
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), proposed);
        assert_eq!(s.tabs[idx].draft, proposed);
        assert!(!s.tabs[idx].dirty);
        assert!(s.ai.cross_target.is_none());
        let _ = fs::remove_dir_all(&root);
    }

    // 目标没在 tab 里打开时直接原子写盘；解析失败/没有上下文给出可操作错误。
    #[test]
    fn cross_note_confirm_without_a_tab_writes_and_bad_candidates_are_rejected() {
        let (root, mut s) = state_with_vault("cross-disk");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        let original = "# B\n\n原文\n";
        fs::write(vault_dir.join("a.md"), "# A\n").unwrap();
        fs::write(vault_dir.join("b.md"), original).unwrap();
        s.refresh_vault();
        s.open_note("a.md");
        let base_sha = crate::sync::sha256_hex(original.as_bytes());

        // No cross target: nothing to preview.
        s.ai.messages = vec![candidate_message("# B\n\n改后\n")];
        assert!(!s.preview_cross_note_rewrite(0));
        assert!(s.toast.as_deref().unwrap_or("").contains("上下文"), "{:?}", s.toast);

        s.ai.cross_target =
            Some(CrossTarget { rel: "b.md".into(), base_sha, message_index: 0 });
        // Empty answer: actionable error, no preview, no write.
        s.ai.messages[0] = candidate_message("   ");
        assert!(!s.preview_cross_note_rewrite(0));
        assert!(s.cross_apply.is_none());
        assert!(s.toast.as_deref().unwrap_or("").contains("改写候选"), "{:?}", s.toast);
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), original);

        // A real candidate: b.md is not open, so confirm writes it atomically.
        s.ai.messages[0] = candidate_message("# B\n\n改后\n");
        assert!(s.preview_cross_note_rewrite(0));
        assert!(s.confirm_cross_apply());
        assert_eq!(fs::read_to_string(vault_dir.join("b.md")).unwrap(), "# B\n\n改后\n");
        assert_eq!(s.clipboard_copy, None);
        let _ = fs::remove_dir_all(&root);
    }
}

/// v0.5.1 single-page first-run guide + AI takeover: config persistence, the AI form and
/// the "never writes the vault / never sends a request" guarantees.
#[cfg(test)]
mod onboarding_state_tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("runenote-onboarding-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// App dir + one-note vault, set up through the normal `AppState::setup` path.
    fn state_with_vault(name: &str) -> (PathBuf, AppState) {
        state_with_vault_inner(name, false)
    }

    /// Same, through the real GUI startup path (`setup_shell`, scans deferred then flushed):
    /// only that path auto-opens the first-run guide.
    fn state_with_vault_shell(name: &str) -> (PathBuf, AppState) {
        state_with_vault_inner(name, true)
    }

    fn state_with_vault_inner(name: &str, shell: bool) -> (PathBuf, AppState) {
        let root = tmp(name);
        let vault_dir = root.join("vault");
        fs::create_dir_all(&vault_dir).unwrap();
        fs::write(vault_dir.join("a.md"), "# A\n\n原文\n").unwrap();
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let s = if shell {
            let mut s = AppState::setup_shell(app_dir, Some(vault_dir));
            s.flush_pending_vault();
            s
        } else {
            AppState::setup(app_dir, Some(vault_dir))
        };
        (root, s)
    }

    /// Every file under `dir` (relative name + bytes), for "nothing was written" checks.
    fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let rel = entry.file_name().to_string_lossy().to_string();
            if path.is_dir() {
                for (name, bytes) in snapshot(&path) {
                    out.push((format!("{rel}/{name}"), bytes));
                }
            } else {
                out.push((rel, fs::read(&path).unwrap()));
            }
        }
        out.sort();
        out
    }

    #[test]
    fn fresh_config_opens_the_guide_and_finishing_persists() {
        let (root, mut s) = state_with_vault_shell("fresh");
        assert!(s.onboarding_open, "a brand-new install shows the guide");
        assert!(!s.config.onboarding_done);
        s.finish_onboarding();
        assert!(!s.onboarding_open);
        assert!(s.config.onboarding_done);
        assert!(load_config(&s.app_dir).onboarding_done, "skip/finish is persisted");
        let vault = s.vault.as_ref().unwrap().root.clone();
        let mut reloaded = AppState::setup_shell(s.app_dir.clone(), Some(vault));
        reloaded.flush_pending_vault();
        assert!(!reloaded.onboarding_open, "the next start does not show it again");
        let _ = fs::remove_dir_all(&root);
    }

    // An old config.json has no `onboarding_done`: it shows the guide once, then the
    // persisted `true` keeps it away.
    #[test]
    fn old_config_without_onboarding_field_shows_the_guide_once() {
        let root = tmp("old-config");
        let app_dir = root.join("app");
        fs::create_dir_all(&app_dir).unwrap();
        let vault = root.join("vault");
        fs::create_dir_all(&vault).unwrap();
        fs::write(config_path(&app_dir), r#"{"theme":"Dark"}"#).unwrap();
        let mut s = AppState::setup_shell(app_dir.clone(), Some(vault.clone()));
        s.flush_pending_vault();
        assert!(s.onboarding_open, "missing field deserializes to false → one-time guide");
        s.finish_onboarding();
        let mut reloaded = AppState::setup_shell(app_dir, Some(vault));
        reloaded.flush_pending_vault();
        assert!(!reloaded.onboarding_open);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ai_form_save_validates_then_saves_and_takes_over_without_touching_the_vault() {
        let (root, mut s) = state_with_vault("ai-form");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        let before = snapshot(&vault_dir);
        s.config.ai.base_url = String::new();
        s.config.ai.model = String::new();
        s.open_onboarding();

        // Empty Base URL / model → inline error, config untouched, guide stays open.
        s.onboarding_ai_base = TextEdit::new("  ");
        s.onboarding_ai_model = TextEdit::new("");
        s.onboarding_save_ai();
        assert!(s.onboarding_ai_error.is_some());
        assert!(s.onboarding_open);
        assert_eq!(s.config.ai.base_url, "");
        assert!(!s.config.onboarding_done);

        // Valid drafts are trimmed, saved to config.json and the takeover runs.
        s.onboarding_ai_base = TextEdit::new(" http://127.0.0.1:3435/v1 ");
        s.onboarding_ai_key = TextEdit::new("sk-test");
        s.onboarding_ai_model = TextEdit::new(" chat-model ");
        s.onboarding_save_ai();
        assert!(s.onboarding_ai_error.is_none());
        assert_eq!(s.config.ai.base_url, "http://127.0.0.1:3435/v1", "drafts are trimmed");
        assert_eq!(s.config.ai.model, "chat-model");
        assert_eq!(load_config(&s.app_dir).ai.model, "chat-model", "saved to config.json");
        assert!(!s.onboarding_open, "a successful takeover closes the guide");
        assert!(s.config.onboarding_done);
        assert_eq!(s.right_tab, RightTab::Ai);
        assert_eq!(s.ai.input.text, AI_TAKEOVER_PROMPT);
        assert!(s.ai.messages.is_empty(), "nothing is sent");

        assert_eq!(snapshot(&vault_dir), before, "the guide never writes the vault");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn guide_takeover_opens_or_creates_a_note_first() {
        let (root, mut s) = state_with_vault("takeover-open-note");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        s.config.ai.base_url = "http://127.0.0.1:3435/v1".into();
        s.config.ai.model = "chat-model".into();
        s.config.last_note = None;
        s.tabs.clear();
        s.active_tab = None;

        // An existing welcome note is opened before the takeover.
        fs::write(vault_dir.join("欢迎.md"), "# 欢迎\n").unwrap();
        s.refresh_vault();
        s.open_onboarding();
        s.onboarding_start_takeover();
        assert_eq!(s.active_tab().unwrap().note_path, "欢迎.md");
        assert!(!s.onboarding_open);

        // An empty vault gets a fresh welcome note.
        fs::remove_file(vault_dir.join("a.md")).unwrap();
        fs::remove_file(vault_dir.join("欢迎.md")).unwrap();
        s.refresh_vault();
        s.tabs.clear();
        s.active_tab = None;
        s.config.last_note = None;
        s.open_onboarding();
        s.onboarding_start_takeover();
        assert!(vault_dir.join("欢迎.md").is_file());
        assert_eq!(s.active_tab().unwrap().note_path, "欢迎.md");
        assert!(!s.onboarding_open);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn takeover_prefills_the_prompt_without_sending_or_writing() {
        let (root, mut s) = state_with_vault("takeover");
        let vault_dir = s.vault.as_ref().unwrap().root.clone();
        s.open_note("a.md");
        s.config.ai.base_url = "http://127.0.0.1:3435/v1".into();
        s.config.ai.model = "chat-model".into();
        let before = fs::read_to_string(vault_dir.join("a.md")).unwrap();

        assert!(s.begin_ai_takeover());
        assert_eq!(s.right_tab, RightTab::Ai);
        assert_eq!(s.view, View::Notes);
        assert!(s.ai.include_note);
        assert_eq!(s.ai.input.text, AI_TAKEOVER_PROMPT);
        assert!(s.ai.input.focused);
        assert!(s.ai.messages.is_empty(), "nothing is sent");
        assert!(s.ai_pending.is_none());
        assert_eq!(fs::read_to_string(vault_dir.join("a.md")).unwrap(), before, "no file write");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn takeover_without_a_note_or_ai_config_is_safe() {
        let (root, mut s) = state_with_vault("takeover-guard");
        // No active tab (the startup scan opens a note, so clear it explicitly).
        s.tabs.clear();
        s.active_tab = None;
        assert!(!s.begin_ai_takeover());
        assert!(s.ai.messages.is_empty());
        assert!(s.toast.as_deref().unwrap_or("").contains("先打开"));

        // Note open, AI unconfigured: Settings → AI opens, nothing is sent.
        s.open_note("a.md");
        s.config.ai.base_url = String::new();
        s.config.ai.model = String::new();
        assert!(!s.begin_ai_takeover());
        assert!(s.settings_open);
        assert_eq!(s.settings_section, SettingsSection::Ai);
        assert!(s.ai.messages.is_empty());
        assert!(s.ai.input.text.is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn onboarding_and_takeover_commands_are_registered() {
        let (root, mut s) = state_with_vault("commands");
        s.finish_onboarding();
        s.run_command("onboarding");
        assert!(s.onboarding_open, "the palette command reopens the guide");
        let ids: Vec<&str> = COMMANDS.iter().map(|(id, _, _)| *id).collect();
        assert!(ids.contains(&"onboarding"));
        assert!(ids.contains(&"ai-takeover"));
        let _ = fs::remove_dir_all(&root);
    }

    fn large_note_text() -> String {
        let mut body = String::from("# 大笔记\n\n");
        let mut i = 0usize;
        while body.len() < LARGE_EDITOR_MIN_BYTES + 24 * 1024 {
            body.push_str(&format!(
                "## 小节 {i}\n\n这是第 {i} 段中文内容，带一些 ASCII abcdefghijklmnopqrstuvwxyz 0123456789。\n\n"
            ));
            i += 1;
        }
        body
    }

    #[test]
    fn editor_chunks_cover_text_in_utf8_safe_ranges() {
        let text = large_note_text();
        let chunks = split_editor_chunks(&text, EDITOR_CHUNK_TARGET_BYTES);
        assert!(chunks.len() > 1);
        assert_eq!(chunks.first().unwrap().0, 0);
        assert_eq!(chunks.last().unwrap().1, text.len());
        for (i, &(s, e)) in chunks.iter().enumerate() {
            assert!(s < e || text.is_empty());
            assert!(text.is_char_boundary(s) && text.is_char_boundary(e));
            assert!(e - s <= EDITOR_CHUNK_TARGET_BYTES);
            if i > 0 {
                assert_eq!(chunks[i - 1].1, s, "chunks must be contiguous");
            }
        }
        // A single huge line still splits on a char boundary, never mid-UTF-8.
        let long = "中".repeat(5000);
        let chunks = split_editor_chunks(&long, 200);
        assert!(chunks.len() > 50);
        assert_eq!(chunks.last().unwrap().1, long.len());
        for (s, e) in chunks {
            assert!(long.is_char_boundary(s) && long.is_char_boundary(e));
        }
        assert_eq!(split_editor_chunks("", 1024), vec![(0, 0)]);
    }

    #[test]
    fn large_note_opens_in_chunk_mode_and_edits_flush_into_full_draft() {
        let (root, mut s) = state_with_vault("large-editor");
        let vault_root = s.vault.as_ref().unwrap().root.clone();
        let original = large_note_text();
        fs::write(vault_root.join("big.md"), &original).unwrap();
        s.refresh_vault();
        s.open_note("big.md");
        s.set_mode(EditorMode::Edit);
        let chunk = s.editor_chunk.clone().expect("large note must use chunked editing");
        assert_eq!(chunk.start, 0);
        assert_eq!(chunk.tab_id, s.active_tab().unwrap().id);
        assert_eq!(s.editor.text, original[chunk.start..chunk.end]);
        assert!(chunk.end - chunk.start <= EDITOR_CHUNK_TARGET_BYTES);
        assert!(chunk.total > 1);

        // Edit the first chunk and move on: the full draft must receive exactly this slice.
        let marker = "\nCHUNK-EDIT-ONE\n";
        let end = s.editor.text.len();
        s.editor.set_selection(end, end);
        s.editor.insert(marker);
        let (_, _, full_snapshot) = s.apply_target().expect("apply target snapshot");
        assert_eq!(full_snapshot.len(), original.len() + marker.len());
        assert!(full_snapshot.contains(marker));
        assert!(s.editor_chunk_next());
        let after_first = s.active_tab().unwrap().draft.clone();
        let first_end = chunk.end;
        assert_eq!(
            &after_first[..first_end + marker.len()],
            format!("{}{}", &original[..first_end], marker)
        );
        assert_eq!(&after_first[first_end + marker.len()..], &original[first_end..]);

        // The second chunk starts where the edited first chunk ends and can be edited too.
        let second = s.editor_chunk.clone().unwrap();
        assert_eq!(second.start, first_end + marker.len());
        let marker2 = "\nCHUNK-EDIT-TWO\n";
        let end = s.editor.text.len();
        s.editor.set_selection(end, end);
        s.editor.insert(marker2);
        assert!(s.editor_chunk_prev());
        let after_second = s.active_tab().unwrap().draft.clone();
        let at = second.end;
        assert_eq!(
            after_second,
            format!("{}{}{}", &after_first[..at], marker2, &after_first[at..])
        );

        // 上一块 loads the first chunk again (with its edit), and save writes the whole note.
        let first_now = s.editor_chunk.clone().unwrap();
        assert_eq!(first_now.start, 0);
        assert!(s.editor.text.ends_with(marker));
        assert!(s.save_active());
        let saved = fs::read_to_string(vault_root.join("big.md")).unwrap();
        assert!(saved.contains("CHUNK-EDIT-ONE"));
        assert!(saved.contains("CHUNK-EDIT-TWO"));
        let tab = s.active_tab().unwrap();
        assert_eq!(tab.full_text(), saved);
        assert!(!tab.dirty);

        // Jump box: 1-based block number; out-of-range is rejected with a toast.
        let chunks = split_editor_chunks(&s.active_tab().unwrap().draft, EDITOR_CHUNK_TARGET_BYTES);
        s.editor_chunk_jump = TextEdit::new("3");
        assert!(s.editor_chunk_jump_from_input());
        let third = s.editor_chunk.clone().unwrap();
        assert_eq!(third.start, chunks[2].0);
        assert!(s.editor_chunk_jump.text.is_empty());
        s.editor_chunk_jump = TextEdit::new("9999");
        assert!(!s.editor_chunk_jump_from_input());
        assert!(s.toast.as_deref().unwrap_or("").contains("超出范围"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn small_note_keeps_whole_editor_and_preview_roundtrip_keeps_chunk() {
        let (root, mut s) = state_with_vault("small-editor");
        s.open_note("a.md");
        s.set_mode(EditorMode::Edit);
        assert!(s.editor_chunk.is_none(), "small notes keep the plain editor");
        assert_eq!(s.editor.text, s.active_tab().unwrap().draft);

        let vault_root = s.vault.as_ref().unwrap().root.clone();
        let big = large_note_text();
        fs::write(vault_root.join("big2.md"), &big).unwrap();
        s.refresh_vault();
        s.open_note("big2.md");
        s.set_mode(EditorMode::Edit);
        let first = s.editor_chunk.clone().unwrap();
        assert!(s.editor_chunk_next());
        let second = s.editor_chunk.clone().unwrap();
        assert!(second.start >= first.end);
        // Preview → edit returns to the remembered chunk, not the first one.
        s.set_mode(EditorMode::Preview);
        assert!(s.editor_chunk.is_none());
        s.set_mode(EditorMode::Edit);
        let back = s.editor_chunk.clone().unwrap();
        assert_eq!(back.start, second.start);
        assert!(s.editor_chunk_prev());
        assert_eq!(s.editor_chunk.as_ref().unwrap().start, 0);
        let _ = fs::remove_dir_all(&root);
    }
}
