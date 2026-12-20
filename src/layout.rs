//! Layout presets v1 — the three built-in layouts plus user overrides in
//! `<app_dir>/layouts.json`.
//!
//! Pure configuration module for the Wave 1 lane `arch-layout-config`. It never
//! touches a vault or a note file: the only filesystem access is reading and
//! atomically writing `layouts.json` in the app directory.
//!
//! ## JSON model (`version: 1`)
//!
//! ```json
//! {
//!   "version": 1,
//!   "active": "workbench",
//!   "presets": {
//!     "workbench": { "label": "默认 · 阅读工作台", "ribbon": true, "tabs": true,
//!       "left": { "visible": true, "width": 240, "savedViews": true },
//!       "center": { "mode": "preview", "readingWidth": 720 },
//!       "right": { "visible": true, "width": 320, "tabs": ["links", "ai", "outline"], "activeTab": "links" } }
//!   },
//!   "custom": {}
//! }
//! ```
//!
//! - `presets` overrides the built-ins `workbench`, `reading` and `studio`; each
//!   entry may be partial. Other names are ignored (put new layouts in `custom`).
//! - `custom` adds named layouts. A partial entry is merged over the resolved
//!   `workbench` preset; a complete entry simply overrides every field.
//! - `active` selects the layout. An unknown name falls back to `workbench`.
//!
//! ## Tolerance and normalization
//!
//! Missing file, unreadable file, empty file or invalid JSON yields the built-in
//! defaults plus an explanatory note ([`LayoutConfig::notes`]) — never a panic.
//! Unknown fields are ignored, pane widths are clamped to
//! [`PANE_MIN_WIDTH`]..=[`PANE_MAX_WIDTH`], `readingWidth` to
//! [`READING_MIN_WIDTH`]..=[`READING_MAX_WIDTH`], `splitRatio` to
//! [`SPLIT_MIN_RATIO`]..=[`SPLIT_MAX_RATIO`]. Tabs are limited to `links`, `ai`
//! and `outline`; unknown tabs are dropped, duplicates removed, and an
//! `activeTab` that is not in `tabs` becomes the first tab.
//!
//! See `docs/LAYOUT-CONFIG.md` and `docs/layouts.schema.json`.

#![allow(dead_code)] // Wave 1 `arch-layout-config` lane: standalone module, wired in during Wave 2.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

/// File name inside the app directory.
pub const LAYOUT_FILE: &str = "layouts.json";
/// Current on-disk format version.
pub const LAYOUT_VERSION: u32 = 1;
/// Preset used when `active` is missing or unknown.
pub const DEFAULT_ACTIVE: &str = "workbench";

/// Smallest accepted width for the left/right panes (logical pixels).
pub const PANE_MIN_WIDTH: u32 = 160;
/// Largest accepted width for the left/right panes (logical pixels).
pub const PANE_MAX_WIDTH: u32 = 560;
/// Smallest accepted reading column.
pub const READING_MIN_WIDTH: u32 = 480;
/// Largest accepted reading column.
pub const READING_MAX_WIDTH: u32 = 1200;
/// Smallest accepted editor/preview split ratio.
pub const SPLIT_MIN_RATIO: f32 = 0.2;
/// Largest accepted editor/preview split ratio.
pub const SPLIT_MAX_RATIO: f32 = 0.8;
/// Split ratio used when the stored value is not finite.
pub const DEFAULT_SPLIT_RATIO: f32 = 0.5;

/// The three built-in layout names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PresetId {
    /// Default reading workbench.
    Workbench,
    /// Immersive reading.
    Reading,
    /// Writing / AI studio.
    Studio,
}

impl PresetId {
    /// All built-ins in display order.
    pub const ALL: [PresetId; 3] = [PresetId::Workbench, PresetId::Reading, PresetId::Studio];

    /// Stable JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            PresetId::Workbench => "workbench",
            PresetId::Reading => "reading",
            PresetId::Studio => "studio",
        }
    }

    /// Human-readable Chinese label used by the default presets.
    pub fn label(self) -> &'static str {
        match self {
            PresetId::Workbench => "默认 · 阅读工作台",
            PresetId::Reading => "沉浸阅读",
            PresetId::Studio => "创作 · AI 工作台",
        }
    }

    /// Parse an exact JSON name (`workbench` / `reading` / `studio`).
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "workbench" => Some(PresetId::Workbench),
            "reading" => Some(PresetId::Reading),
            "studio" => Some(PresetId::Studio),
            _ => None,
        }
    }

    /// The built-in preset value for this id.
    pub fn preset(self) -> LayoutPreset {
        match self {
            PresetId::Workbench => LayoutPreset::default(),
            PresetId::Reading => LayoutPreset::reading(),
            PresetId::Studio => LayoutPreset::studio(),
        }
    }
}

impl fmt::Display for PresetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Tabs available in the right-hand context panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextTab {
    /// Outgoing / backlinks / mentions / related notes.
    Links,
    /// AI chat and actions.
    Ai,
    /// Document outline.
    Outline,
}

impl ContextTab {
    /// All tabs in canonical order.
    pub const ALL: [ContextTab; 3] = [ContextTab::Links, ContextTab::Ai, ContextTab::Outline];

    /// Stable JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            ContextTab::Links => "links",
            ContextTab::Ai => "ai",
            ContextTab::Outline => "outline",
        }
    }

    /// Parse a tab name case-insensitively; unknown names return `None`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "links" => Some(ContextTab::Links),
            "ai" => Some(ContextTab::Ai),
            "outline" => Some(ContextTab::Outline),
            _ => None,
        }
    }
}

impl fmt::Display for ContextTab {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How the center pane is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CenterMode {
    /// Rendered markdown only (the default for existing notes).
    Preview,
    /// Editor only.
    Edit,
    /// Editor and preview side by side.
    Split,
}

impl CenterMode {
    /// All modes in canonical order.
    pub const ALL: [CenterMode; 3] = [CenterMode::Preview, CenterMode::Edit, CenterMode::Split];

    /// Stable JSON name.
    pub fn as_str(self) -> &'static str {
        match self {
            CenterMode::Preview => "preview",
            CenterMode::Edit => "edit",
            CenterMode::Split => "split",
        }
    }

    /// Parse a mode name case-insensitively; unknown names return `None`.
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "preview" => Some(CenterMode::Preview),
            "edit" => Some(CenterMode::Edit),
            "split" => Some(CenterMode::Split),
            _ => None,
        }
    }
}

impl fmt::Display for CenterMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Resolved left sidebar settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LeftPane {
    /// Whether the sidebar is shown.
    pub visible: bool,
    /// Sidebar width in logical pixels (clamped).
    pub width: u32,
    /// Whether saved virtual views are listed in the sidebar.
    #[serde(rename = "savedViews")]
    pub saved_views: bool,
}

impl Default for LeftPane {
    fn default() -> Self {
        Self { visible: true, width: 240, saved_views: true }
    }
}

/// Resolved center pane settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CenterPane {
    /// Preview / edit / split.
    pub mode: CenterMode,
    /// Maximum reading column width (clamped).
    #[serde(rename = "readingWidth")]
    pub reading_width: u32,
    /// Editor share in split mode, 0.2..=0.8.
    #[serde(rename = "splitRatio")]
    pub split_ratio: f32,
}

impl Default for CenterPane {
    fn default() -> Self {
        Self { mode: CenterMode::Preview, reading_width: 720, split_ratio: DEFAULT_SPLIT_RATIO }
    }
}

/// Resolved right context panel settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RightPane {
    /// Whether the panel is shown.
    pub visible: bool,
    /// Panel width in logical pixels (clamped).
    pub width: u32,
    /// Visible tabs, in order.
    pub tabs: Vec<ContextTab>,
    /// Selected tab; always one of `tabs`.
    #[serde(rename = "activeTab")]
    pub active_tab: ContextTab,
}

impl Default for RightPane {
    fn default() -> Self {
        Self {
            visible: true,
            width: 320,
            tabs: default_tabs(),
            active_tab: ContextTab::Links,
        }
    }
}

/// A fully resolved layout preset.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LayoutPreset {
    /// Display name.
    pub label: String,
    /// Show the top ribbon.
    pub ribbon: bool,
    /// Show the tab bar.
    pub tabs: bool,
    /// Left sidebar.
    pub left: LeftPane,
    /// Center pane.
    pub center: CenterPane,
    /// Right context panel.
    pub right: RightPane,
}

impl Default for LayoutPreset {
    fn default() -> Self {
        Self {
            label: PresetId::Workbench.label().to_string(),
            ribbon: true,
            tabs: true,
            left: LeftPane::default(),
            center: CenterPane::default(),
            right: RightPane::default(),
        }
    }
}

impl LayoutPreset {
    /// `reading` baseline: no chrome, centered reading column.
    pub fn reading() -> Self {
        Self {
            label: PresetId::Reading.label().to_string(),
            ribbon: false,
            tabs: false,
            left: LeftPane { visible: false, width: 220, saved_views: true },
            center: CenterPane {
                mode: CenterMode::Preview,
                reading_width: 760,
                split_ratio: DEFAULT_SPLIT_RATIO,
            },
            right: RightPane {
                visible: false,
                width: 360,
                tabs: default_tabs(),
                active_tab: ContextTab::Links,
            },
        }
    }

    /// `studio` baseline: compact tree, split editor, wide AI panel.
    pub fn studio() -> Self {
        Self {
            label: PresetId::Studio.label().to_string(),
            ribbon: true,
            tabs: true,
            left: LeftPane { visible: true, width: 220, saved_views: true },
            center: CenterPane {
                mode: CenterMode::Split,
                reading_width: 720,
                split_ratio: DEFAULT_SPLIT_RATIO,
            },
            right: RightPane {
                visible: true,
                width: 380,
                tabs: vec![ContextTab::Ai, ContextTab::Links, ContextTab::Outline],
                active_tab: ContextTab::Ai,
            },
        }
    }

    /// Apply a (possibly partial) JSON patch on top of this preset.
    fn apply_patch(&mut self, patch: &PresetPatch) {
        if let Some(label) = &patch.label {
            self.label = label.clone();
        }
        if let Some(ribbon) = patch.ribbon {
            self.ribbon = ribbon;
        }
        if let Some(tabs) = patch.tabs {
            self.tabs = tabs;
        }
        if let Some(left) = &patch.left {
            left.apply(&mut self.left);
        }
        if let Some(center) = &patch.center {
            center.apply(&mut self.center);
        }
        if let Some(right) = &patch.right {
            right.apply(&mut self.right);
        }
    }

    /// Clamp ranges, drop unknown/duplicate tabs and repair `activeTab` / `label`.
    fn normalize(&mut self, name: &str) {
        self.label = self.label.trim().to_string();
        if self.label.is_empty() {
            self.label = PresetId::from_name(name)
                .map(|id| id.label().to_string())
                .unwrap_or_else(|| name.to_string());
        }

        self.left.width = clamp_pane_width(self.left.width);
        self.right.width = clamp_pane_width(self.right.width);
        self.center.reading_width = clamp_reading_width(self.center.reading_width);
        self.center.split_ratio = clamp_split_ratio(self.center.split_ratio);

        let mut tabs: Vec<ContextTab> = Vec::with_capacity(self.right.tabs.len());
        for tab in &self.right.tabs {
            if !tabs.contains(tab) {
                tabs.push(*tab);
            }
        }
        if tabs.is_empty() {
            tabs = default_tabs();
        }
        self.right.tabs = tabs;
        if !self.right.tabs.contains(&self.right.active_tab) {
            let first = self.right.tabs[0];
            self.right.active_tab = first;
        }
    }
}

/// The full set of layouts plus the active selection and load diagnostics.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutConfig {
    active: String,
    presets: BTreeMap<String, LayoutPreset>,
    notes: Vec<String>,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self::builtin()
    }
}

impl LayoutConfig {
    /// Built-in defaults with `workbench` active and no notes.
    pub fn builtin() -> Self {
        let presets = PresetId::ALL
            .iter()
            .map(|id| (id.as_str().to_string(), id.preset()))
            .collect();
        Self { active: DEFAULT_ACTIVE.to_string(), presets, notes: Vec::new() }
    }

    fn with_notes(notes: Vec<String>) -> Self {
        let mut config = Self::builtin();
        config.notes = notes;
        config
    }

    /// Load `<app_dir>/layouts.json`, falling back to the built-ins on any problem.
    pub fn load(app_dir: impl AsRef<Path>) -> Self {
        Self::load_path(layout_path(app_dir))
    }

    /// Load a specific file path (used by tests and CLI validation).
    pub fn load_path(path: impl AsRef<Path>) -> Self {
        let path = path.as_ref();
        match fs::read_to_string(path) {
            Ok(text) => Self::parse_text(&text, &path.display().to_string()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                Self::with_notes(vec![format!("未找到 {}，使用内置默认布局", path.display())])
            }
            Err(err) => Self::with_notes(vec![format!(
                "读取 {} 失败（{err}），使用内置默认布局",
                path.display()
            )]),
        }
    }

    /// Parse a JSON string. Bad input yields the built-ins plus a note; it never panics.
    pub fn from_json_str(text: &str) -> Self {
        Self::parse_text(text, "布局 JSON")
    }

    fn parse_text(text: &str, source: &str) -> Self {
        if text.trim().is_empty() {
            return Self::with_notes(vec![format!("{source} 为空，使用内置默认布局")]);
        }
        match serde_json::from_str::<LayoutsFile>(text) {
            Ok(file) => Self::from_file(file),
            Err(err) => Self::with_notes(vec![format!(
                "{source} 不是有效的布局 JSON（{err}），使用内置默认布局"
            )]),
        }
    }

    fn from_file(file: LayoutsFile) -> Self {
        let mut notes = Vec::new();

        if let Some(version) = file.version {
            if version != LAYOUT_VERSION {
                notes.push(format!(
                    "layouts.json 版本 {version} 未知（当前支持 {LAYOUT_VERSION}），按 v1 尽力解析"
                ));
            }
        }

        let mut presets: BTreeMap<String, LayoutPreset> = PresetId::ALL
            .iter()
            .map(|id| (id.as_str().to_string(), id.preset()))
            .collect();

        for (name, patch) in file.presets.unwrap_or_default() {
            match presets.get_mut(&name) {
                Some(base) => {
                    let mut preset = base.clone();
                    preset.apply_patch(&patch);
                    preset.normalize(&name);
                    *base = preset;
                }
                None => notes.push(format!(
                    "presets.{name} 不是内置布局（workbench/reading/studio），已忽略；自定义布局请写在 custom"
                )),
            }
        }

        // Partial custom layouts inherit the (already overridden) workbench preset.
        let base = presets.get(DEFAULT_ACTIVE).cloned().unwrap_or_default();
        for (name, patch) in file.custom.unwrap_or_default() {
            let name = name.trim().to_string();
            if name.is_empty() {
                notes.push("custom 中存在空名称布局，已忽略".to_string());
                continue;
            }
            if PresetId::from_name(&name).is_some() {
                notes.push(format!("custom.{name} 与内置布局同名，已忽略"));
                continue;
            }
            let mut preset = base.clone();
            preset.apply_patch(&patch);
            preset.normalize(&name);
            presets.insert(name, preset);
        }

        let requested = file
            .active
            .unwrap_or_else(|| DEFAULT_ACTIVE.to_string())
            .trim()
            .to_string();
        let active = if presets.contains_key(&requested) {
            requested
        } else {
            notes.push(format!("active={requested:?} 不存在，回退到 {DEFAULT_ACTIVE}"));
            DEFAULT_ACTIVE.to_string()
        };

        Self { active, presets, notes }
    }

    /// Save to `<app_dir>/layouts.json`.
    pub fn save(&self, app_dir: impl AsRef<Path>) -> io::Result<()> {
        self.save_path(layout_path(app_dir))
    }

    /// Save to a specific path: creates the parent directory, writes atomically
    /// and (on Unix) keeps the file owner-only (`0600`).
    pub fn save_path(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let text = self.to_json_pretty().map_err(io::Error::other)?;
        write_atomic(path, text.as_bytes())
    }

    fn to_json_pretty(&self) -> serde_json::Result<String> {
        let mut presets = BTreeMap::new();
        let mut custom = BTreeMap::new();
        for (name, preset) in &self.presets {
            if PresetId::from_name(name).is_some() {
                presets.insert(name.as_str(), preset);
            } else {
                custom.insert(name.as_str(), preset);
            }
        }
        serde_json::to_string_pretty(&LayoutsFileOut {
            version: LAYOUT_VERSION,
            active: &self.active,
            presets,
            custom,
        })
    }

    /// Name of the active layout (always resolves to an existing preset).
    pub fn active_name(&self) -> &str {
        &self.active
    }

    /// The active layout; same as [`Self::effective_preset`].
    pub fn active(&self) -> &LayoutPreset {
        self.effective_preset()
    }

    /// The resolved active layout. `active` is normalized on load and on every
    /// mutation, so this always returns a real preset.
    pub fn effective_preset(&self) -> &LayoutPreset {
        match self.presets.get(&self.active) {
            Some(preset) => preset,
            None => self
                .presets
                .get(DEFAULT_ACTIVE)
                .expect("builtin workbench preset is always present"),
        }
    }

    /// A named preset, built-in or custom.
    pub fn preset(&self, name: &str) -> Option<&LayoutPreset> {
        self.presets.get(name)
    }

    /// All preset names: the three built-ins first, then custom names sorted.
    pub fn preset_names(&self) -> Vec<&str> {
        let mut names = Vec::with_capacity(self.presets.len());
        for id in PresetId::ALL {
            if self.presets.contains_key(id.as_str()) {
                names.push(id.as_str());
            }
        }
        for name in self.presets.keys() {
            if PresetId::from_name(name).is_none() {
                names.push(name.as_str());
            }
        }
        names
    }

    /// Switch the active layout. Returns `false` (and keeps the current one) when
    /// `name` does not exist.
    pub fn set_active(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !self.presets.contains_key(name) {
            return false;
        }
        if self.active != name {
            self.active = name.to_string();
        }
        true
    }

    /// Add or replace a preset (built-in names may be overridden). The preset is
    /// normalized (clamped, tabs repaired) before it is stored.
    pub fn set_preset(&mut self, name: &str, mut preset: LayoutPreset) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        preset.normalize(name);
        self.presets.insert(name.to_string(), preset);
        true
    }

    /// Remove a custom preset. Built-ins cannot be removed; the active layout
    /// falls back to `workbench` if it was the removed one.
    pub fn remove_preset(&mut self, name: &str) -> bool {
        if PresetId::from_name(name).is_some() {
            return false;
        }
        let removed = self.presets.remove(name).is_some();
        if removed && self.active == name {
            self.active = DEFAULT_ACTIVE.to_string();
        }
        removed
    }

    /// Restore a built-in to its factory value, or drop a custom preset.
    pub fn reset_preset(&mut self, name: &str) -> bool {
        let name = name.trim();
        if let Some(id) = PresetId::from_name(name) {
            self.presets.insert(name.to_string(), id.preset());
            return true;
        }
        let removed = self.presets.remove(name).is_some();
        if removed && self.active == name {
            self.active = DEFAULT_ACTIVE.to_string();
        }
        removed
    }

    /// Diagnostics collected by the last load (empty for a clean file).
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Migrate the legacy `left_width` / `right_width` config fields into the
    /// `workbench` preset (clamped). Returns whether anything changed.
    pub fn apply_legacy_widths(&mut self, left_width: Option<f32>, right_width: Option<f32>) -> bool {
        let mut changed = false;
        if let Some(width) = left_width {
            if let Some(preset) = self.presets.get_mut(DEFAULT_ACTIVE) {
                let width = clamp_pane_width(width_from_f64(width as f64));
                if preset.left.width != width {
                    preset.left.width = width;
                    changed = true;
                }
            }
        }
        if let Some(width) = right_width {
            if let Some(preset) = self.presets.get_mut(DEFAULT_ACTIVE) {
                let width = clamp_pane_width(width_from_f64(width as f64));
                if preset.right.width != width {
                    preset.right.width = width;
                    changed = true;
                }
            }
        }
        if changed {
            self.notes.push("已从旧配置 left_width/right_width 迁移布局宽度".to_string());
        }
        changed
    }

    /// Built-ins with legacy widths applied.
    pub fn from_legacy_widths(left_width: Option<f32>, right_width: Option<f32>) -> Self {
        let mut config = Self::builtin();
        config.apply_legacy_widths(left_width, right_width);
        config
    }
}

/// Path of the layout file inside an app directory.
pub fn layout_path(app_dir: impl AsRef<Path>) -> PathBuf {
    app_dir.as_ref().join(LAYOUT_FILE)
}

fn default_tabs() -> Vec<ContextTab> {
    vec![ContextTab::Links, ContextTab::Ai, ContextTab::Outline]
}

fn clamp_pane_width(width: u32) -> u32 {
    width.clamp(PANE_MIN_WIDTH, PANE_MAX_WIDTH)
}

fn clamp_reading_width(width: u32) -> u32 {
    width.clamp(READING_MIN_WIDTH, READING_MAX_WIDTH)
}

fn clamp_split_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(SPLIT_MIN_RATIO, SPLIT_MAX_RATIO)
    } else {
        DEFAULT_SPLIT_RATIO
    }
}

/// Tolerant float → width conversion (saturating, never panics).
fn width_from_f64(value: f64) -> u32 {
    if value.is_finite() {
        value.round().clamp(0.0, u32::MAX as f64) as u32
    } else {
        0
    }
}

/// Raw on-disk document. Unknown fields are ignored by serde.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct LayoutsFile {
    version: Option<u32>,
    active: Option<String>,
    presets: Option<BTreeMap<String, PresetPatch>>,
    custom: Option<BTreeMap<String, PresetPatch>>,
}

/// Serialized form: resolved presets split into built-in overrides and custom.
#[derive(Serialize)]
struct LayoutsFileOut<'a> {
    version: u32,
    active: &'a str,
    presets: BTreeMap<&'a str, &'a LayoutPreset>,
    custom: BTreeMap<&'a str, &'a LayoutPreset>,
}

/// A partial preset as accepted from JSON. Every field is optional so the same
/// type reads both `presets` overrides and `custom` entries.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct PresetPatch {
    label: Option<String>,
    ribbon: Option<bool>,
    tabs: Option<bool>,
    left: Option<LeftPatch>,
    center: Option<CenterPatch>,
    right: Option<RightPatch>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct LeftPatch {
    visible: Option<bool>,
    width: Option<f64>,
    #[serde(rename = "savedViews", alias = "saved_views")]
    saved_views: Option<bool>,
}

impl LeftPatch {
    fn apply(&self, pane: &mut LeftPane) {
        if let Some(visible) = self.visible {
            pane.visible = visible;
        }
        if let Some(width) = self.width {
            pane.width = width_from_f64(width);
        }
        if let Some(saved_views) = self.saved_views {
            pane.saved_views = saved_views;
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct CenterPatch {
    mode: Option<String>,
    #[serde(rename = "readingWidth", alias = "reading_width")]
    reading_width: Option<f64>,
    #[serde(rename = "splitRatio", alias = "split_ratio")]
    split_ratio: Option<f64>,
}

impl CenterPatch {
    fn apply(&self, pane: &mut CenterPane) {
        if let Some(mode) = &self.mode {
            if let Some(mode) = CenterMode::from_name(mode) {
                pane.mode = mode;
            }
        }
        if let Some(width) = self.reading_width {
            pane.reading_width = width_from_f64(width);
        }
        if let Some(ratio) = self.split_ratio {
            pane.split_ratio = ratio as f32;
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RightPatch {
    visible: Option<bool>,
    width: Option<f64>,
    tabs: Option<Vec<String>>,
    #[serde(rename = "activeTab", alias = "active_tab")]
    active_tab: Option<String>,
}

impl RightPatch {
    fn apply(&self, pane: &mut RightPane) {
        if let Some(visible) = self.visible {
            pane.visible = visible;
        }
        if let Some(width) = self.width {
            pane.width = width_from_f64(width);
        }
        if let Some(tabs) = &self.tabs {
            let mut parsed: Vec<ContextTab> = Vec::with_capacity(tabs.len());
            for name in tabs {
                if let Some(tab) = ContextTab::from_name(name) {
                    if !parsed.contains(&tab) {
                        parsed.push(tab);
                    }
                }
            }
            // An explicit but fully invalid list keeps the inherited tabs.
            if !parsed.is_empty() {
                pane.tabs = parsed;
            }
        }
        if let Some(active) = &self.active_tab {
            pane.active_tab = ContextTab::from_name(active)
                .unwrap_or_else(|| pane.tabs.first().copied().unwrap_or(ContextTab::Links));
        }
    }
}

/// Atomic, owner-only write: sibling temp file, then `rename`. Any failure
/// removes the temp file and leaves the target untouched.
fn write_atomic(path: &Path, data: &[u8]) -> io::Result<()> {
    static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path.file_name().and_then(|name| name.to_str()).unwrap_or(LAYOUT_FILE);
    let tmp_name = format!(".{file_name}.{}.{n}.tmp", std::process::id());
    let tmp = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };

    let file = (|| -> io::Result<fs::File> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
        }
        #[cfg(not(unix))]
        {
            fs::File::create(&tmp)
        }
    })();
    let mut file = match file {
        Ok(file) => file,
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            return Err(err);
        }
    };
    if let Err(err) = file.write_all(data).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    match fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ContextTab::{Ai, Links, Outline};

    fn temp_dir() -> PathBuf {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir()
            .join(format!("runenote-layout-{}-{}", std::process::id(), n));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn builtin_presets_match_the_baseline() {
        let config = LayoutConfig::builtin();
        assert_eq!(config.active_name(), "workbench");
        assert_eq!(config.preset_names(), vec!["workbench", "reading", "studio"]);
        assert!(config.notes().is_empty());

        let workbench = config.preset("workbench").unwrap();
        assert_eq!(workbench.label, "默认 · 阅读工作台");
        assert!(workbench.ribbon);
        assert!(workbench.tabs);
        assert_eq!(workbench.left, LeftPane { visible: true, width: 240, saved_views: true });
        assert_eq!(workbench.center.mode, CenterMode::Preview);
        assert_eq!(workbench.center.reading_width, 720);
        assert!(workbench.right.visible);
        assert_eq!(workbench.right.width, 320);
        assert_eq!(workbench.right.tabs, vec![Links, Ai, Outline]);
        assert_eq!(workbench.right.active_tab, Links);

        let reading = config.preset("reading").unwrap();
        assert_eq!(reading.label, "沉浸阅读");
        assert!(!reading.ribbon);
        assert!(!reading.tabs);
        assert!(!reading.left.visible);
        assert_eq!(reading.left.width, 220);
        assert_eq!(reading.center.mode, CenterMode::Preview);
        assert_eq!(reading.center.reading_width, 760);
        assert!(!reading.right.visible);
        assert_eq!(reading.right.width, 360);

        let studio = config.preset("studio").unwrap();
        assert_eq!(studio.label, "创作 · AI 工作台");
        assert!(studio.ribbon);
        assert!(studio.tabs);
        assert!(studio.left.visible);
        assert_eq!(studio.left.width, 220);
        assert_eq!(studio.center.mode, CenterMode::Split);
        assert_eq!(studio.center.split_ratio, 0.5);
        assert!(studio.right.visible);
        assert_eq!(studio.right.width, 380);
        assert_eq!(studio.right.tabs, vec![Ai, Links, Outline]);
        assert_eq!(studio.right.active_tab, Ai);
    }

    #[test]
    fn save_then_load_roundtrips_active_and_presets() {
        let dir = temp_dir();
        let mut config = LayoutConfig::builtin();
        assert!(config.set_active("studio"));

        let mut custom = config.preset("reading").unwrap().clone();
        custom.label = "我的阅读".to_string();
        custom.center.reading_width = 900;
        assert!(config.set_preset("my-reading", custom));

        config.save(&dir).unwrap();
        let loaded = LayoutConfig::load(&dir);
        assert_eq!(loaded.active_name(), "studio");
        assert_eq!(loaded.presets, config.presets);
        assert!(loaded.notes().is_empty(), "{:?}", loaded.notes());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn saved_layouts_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir();
        LayoutConfig::builtin().save(&dir).unwrap();
        let mode = fs::metadata(layout_path(&dir)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_uses_defaults_with_a_note() {
        let dir = temp_dir();
        let config = LayoutConfig::load(&dir);
        assert_eq!(config.active_name(), "workbench");
        assert_eq!(config.preset_names(), vec!["workbench", "reading", "studio"]);
        assert!(config.notes().iter().any(|note| note.contains("未找到")), "{:?}", config.notes());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bad_json_falls_back_to_builtin_layouts() {
        let dir = temp_dir();
        fs::write(layout_path(&dir), b"{ this is not json").unwrap();

        let config = LayoutConfig::load(&dir);
        assert_eq!(config.active_name(), "workbench");
        assert_eq!(config.preset_names(), vec!["workbench", "reading", "studio"]);
        assert_eq!(config.active(), &LayoutPreset::default());
        assert!(
            config.notes().iter().any(|note| note.contains("不是有效的布局 JSON")),
            "{:?}",
            config.notes()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_or_wrong_shape_json_never_panics() {
        for text in [
            "",
            "   ",
            "{",
            "null",
            "[]",
            "42",
            r#"{"presets": 3}"#,
            r#"{"custom": [1, 2]}"#,
            r#"{"active": {"nested": true}}"#,
        ] {
            let config = LayoutConfig::from_json_str(text);
            assert_eq!(config.active_name(), "workbench", "input: {text:?}");
            assert!(config.preset("workbench").is_some(), "input: {text:?}");
        }
    }

    #[test]
    fn partial_custom_merges_over_workbench() {
        let config = LayoutConfig::from_json_str(
            r#"{"custom": {"wide": {"label": "宽阅读", "center": {"readingWidth": 1000}}}}"#,
        );
        let wide = config.preset("wide").expect("custom preset");
        assert_eq!(wide.label, "宽阅读");
        assert_eq!(wide.center.reading_width, 1000);
        // Fields that were not written inherit workbench.
        assert_eq!(wide.left.width, 240);
        assert!(wide.left.visible);
        assert_eq!(wide.right.width, 320);
        assert_eq!(wide.right.tabs, vec![Links, Ai, Outline]);
        assert!(wide.ribbon);
    }

    #[test]
    fn complete_custom_definition_is_honored() {
        let config = LayoutConfig::from_json_str(
            r#"{
              "custom": {"zen": {
                "label": "极简", "ribbon": false, "tabs": false,
                "left": {"visible": false, "width": 180, "savedViews": false},
                "center": {"mode": "edit", "readingWidth": 900, "splitRatio": 0.7},
                "right": {"visible": true, "width": 400, "tabs": ["outline"], "activeTab": "outline"}
              }}
            }"#,
        );
        let zen = config.preset("zen").unwrap();
        assert_eq!(zen.label, "极简");
        assert!(!zen.ribbon);
        assert!(!zen.tabs);
        assert_eq!(zen.left, LeftPane { visible: false, width: 180, saved_views: false });
        assert_eq!(zen.center.mode, CenterMode::Edit);
        assert_eq!(zen.center.reading_width, 900);
        assert_eq!(zen.center.split_ratio, 0.7);
        assert_eq!(zen.right.width, 400);
        assert_eq!(zen.right.tabs, vec![Outline]);
        assert_eq!(zen.right.active_tab, Outline);
    }

    #[test]
    fn unknown_active_falls_back_to_workbench() {
        let config = LayoutConfig::from_json_str(r#"{"active": "does-not-exist"}"#);
        assert_eq!(config.active_name(), "workbench");
        assert!(config.notes().iter().any(|note| note.contains("active")), "{:?}", config.notes());
    }

    #[test]
    fn unknown_tabs_are_dropped_and_duplicates_removed() {
        let config = LayoutConfig::from_json_str(
            r#"{"presets": {"workbench": {"right": {"tabs": ["links", "graph", "ai", "LINKS", "outline"]}}}}"#,
        );
        let workbench = config.preset("workbench").unwrap();
        assert_eq!(workbench.right.tabs, vec![Links, Ai, Outline]);
    }

    #[test]
    fn active_tab_outside_tabs_uses_the_first_tab() {
        let config = LayoutConfig::from_json_str(
            r#"{"presets": {"studio": {"right": {"tabs": ["outline", "links"], "activeTab": "ai"}}}}"#,
        );
        let studio = config.preset("studio").unwrap();
        assert_eq!(studio.right.tabs, vec![Outline, Links]);
        assert_eq!(studio.right.active_tab, Outline);

        let config = LayoutConfig::from_json_str(
            r#"{"presets": {"studio": {"right": {"tabs": ["ai"], "activeTab": "graph"}}}}"#,
        );
        let studio = config.preset("studio").unwrap();
        assert_eq!(studio.right.active_tab, Ai);
    }

    #[test]
    fn widths_and_split_ratio_are_clamped() {
        let config = LayoutConfig::from_json_str(
            r#"{
              "presets": {"workbench": {
                "left": {"width": 5},
                "center": {"readingWidth": 5000, "splitRatio": 2.0},
                "right": {"width": 9999}
              }}
            }"#,
        );
        let workbench = config.preset("workbench").unwrap();
        assert_eq!(workbench.left.width, PANE_MIN_WIDTH);
        assert_eq!(workbench.right.width, PANE_MAX_WIDTH);
        assert_eq!(workbench.center.reading_width, READING_MAX_WIDTH);
        assert_eq!(workbench.center.split_ratio, SPLIT_MAX_RATIO);

        let config = LayoutConfig::from_json_str(
            r#"{
              "presets": {"workbench": {
                "left": {"width": 9999},
                "center": {"readingWidth": 10, "splitRatio": 0.0},
                "right": {"width": -40}
              }}
            }"#,
        );
        let workbench = config.preset("workbench").unwrap();
        assert_eq!(workbench.left.width, PANE_MAX_WIDTH);
        assert_eq!(workbench.right.width, PANE_MIN_WIDTH);
        assert_eq!(workbench.center.reading_width, READING_MIN_WIDTH);
        assert_eq!(workbench.center.split_ratio, SPLIT_MIN_RATIO);
    }

    #[test]
    fn set_active_persists_across_save_and_load() {
        let dir = temp_dir();
        let mut config = LayoutConfig::builtin();
        assert!(!config.set_active("does-not-exist"));
        assert_eq!(config.active_name(), "workbench");
        assert!(config.set_active("reading"));
        config.save(&dir).unwrap();
        assert_eq!(LayoutConfig::load(&dir).active_name(), "reading");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_presets_can_be_partially_overridden() {
        let config = LayoutConfig::from_json_str(
            r#"{"presets": {"reading": {"center": {"readingWidth": 800}, "right": {"visible": true}}}}"#,
        );
        let reading = config.preset("reading").unwrap();
        assert_eq!(reading.center.reading_width, 800);
        assert!(reading.right.visible);
        // Other fields keep the reading baseline.
        assert!(!reading.left.visible);
        assert_eq!(reading.left.width, 220);
    }

    #[test]
    fn custom_cannot_shadow_a_builtin_name() {
        let config =
            LayoutConfig::from_json_str(r#"{"custom": {"reading": {"left": {"visible": true}}}}"#);
        assert!(!config.preset("reading").unwrap().left.visible);
        assert!(config.notes().iter().any(|note| note.contains("同名")), "{:?}", config.notes());
    }

    #[test]
    fn unknown_center_mode_keeps_the_base_mode() {
        let config = LayoutConfig::from_json_str(
            r#"{"presets": {"studio": {"center": {"mode": "hologram"}}}}"#,
        );
        assert_eq!(config.preset("studio").unwrap().center.mode, CenterMode::Split);
    }

    #[test]
    fn unknown_version_is_noted_but_still_parsed() {
        let config = LayoutConfig::from_json_str(r#"{"version": 99, "active": "reading"}"#);
        assert_eq!(config.active_name(), "reading");
        assert!(config.notes().iter().any(|note| note.contains("版本 99")), "{:?}", config.notes());
    }

    #[test]
    fn set_reset_and_remove_presets() {
        let mut config = LayoutConfig::builtin();

        let mut custom = config.preset("reading").unwrap().clone();
        custom.label = "自定义".to_string();
        assert!(config.set_preset("mine", custom.clone()));
        assert_eq!(config.preset("mine"), Some(&custom));
        assert!(config.set_active("mine"));
        assert!(config.remove_preset("mine"));
        assert_eq!(config.active_name(), "workbench");
        assert!(config.preset("mine").is_none());

        // Built-ins cannot be removed, but they can be overridden and reset.
        assert!(!config.remove_preset("reading"));
        let mut modified = config.preset("workbench").unwrap().clone();
        modified.left.width = 300;
        assert!(config.set_preset("workbench", modified));
        assert_eq!(config.preset("workbench").unwrap().left.width, 300);
        assert!(config.reset_preset("workbench"));
        assert_eq!(config.preset("workbench").unwrap().left.width, 240);
    }

    #[test]
    fn legacy_widths_migrate_into_workbench() {
        let mut config = LayoutConfig::builtin();
        assert!(config.apply_legacy_widths(Some(300.0), Some(400.0)));
        assert_eq!(config.preset("workbench").unwrap().left.width, 300);
        assert_eq!(config.preset("workbench").unwrap().right.width, 400);
        // Applying the same values again changes nothing.
        assert!(!config.apply_legacy_widths(Some(300.0), Some(400.0)));

        let mut config = LayoutConfig::builtin();
        assert!(config.apply_legacy_widths(Some(-10.0), Some(10_000.0)));
        assert_eq!(config.preset("workbench").unwrap().left.width, PANE_MIN_WIDTH);
        assert_eq!(config.preset("workbench").unwrap().right.width, PANE_MAX_WIDTH);
    }
}
