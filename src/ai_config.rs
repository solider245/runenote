//! AI 模型配置：chat / embedding / vision 三槽位的纯数据模型、解析、继承与校验。
//!
//! `config.json` 的 `ai` 段保持旧字段兼容：
//!
//! - `base_url` / `api_key` / `model`：chat 角色的配置，同时是其他角色的默认地址与 key；
//! - `max_tokens` / `temperature` / `confirm_before_send`：请求参数与确认开关；
//! - `embedding` / `vision`：可选的 [`RoleConfig`]，每个都只有
//!   `base_url` / `api_key` / `model`。
//!
//! 解析规则（见 [`AiConfig::role`]）：
//!
//! - role 自己的 `base_url` / `api_key` 非空时优先，否则继承顶层；
//! - role 的 `model` **不继承**：为空表示该能力禁用（不会误发请求）；
//! - chat 没有独立的 role 对象，直接使用顶层三个字段。
//!
//! 本模块是纯逻辑：不做 IO，也不接 Settings / CLI / `AppState`。整合层负责
//! 把 [`AiConfig`] 映射进 `state::AiConfig`，决定日志、退出码和 UI 展示。

#![allow(dead_code)] // Wave 1 module: the integration lane consumes this API.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 顶层默认地址（与旧版 `state::AiConfig` 的默认值一致）。
pub const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
/// 顶层默认 chat 模型（与旧版 `state::AiConfig` 的默认值一致）。
pub const DEFAULT_CHAT_MODEL: &str = "gpt-4o-mini";
/// `max_tokens` 默认值。
pub const DEFAULT_MAX_TOKENS: u32 = 4096;
/// `max_tokens` 允许的最小值。
pub const MIN_MAX_TOKENS: u32 = 1;
/// `max_tokens` 允许的最大值（防止坏配置要求一个荒谬的预算）。
pub const MAX_MAX_TOKENS: u32 = 1_000_000;
/// `temperature` 默认值（与 `ai::DEFAULT_TEMPERATURE` 一致）。
pub const DEFAULT_TEMPERATURE: f32 = 0.7;
/// `temperature` 允许的最小值。
pub const MIN_TEMPERATURE: f32 = 0.0;
/// `temperature` 允许的最大值。
pub const MAX_TEMPERATURE: f32 = 2.0;

/// AI 能力槽位。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AiRole {
    /// 对话 / 写作 / 看图问答的主模型，配置在 `ai.model`。
    Chat,
    /// 本地语义索引 / 相关笔记，配置在 `ai.embedding`。
    Embedding,
    /// 显式「让 AI 看图」时使用，配置在 `ai.vision`。
    Vision,
}

impl AiRole {
    /// 三个角色，按 UI 展示顺序（chat → embedding → vision）。
    pub const ALL: [AiRole; 3] = [AiRole::Chat, AiRole::Embedding, AiRole::Vision];

    /// 稳定的英文标识（写进 JSON / 日志 / 测试）。
    pub fn as_str(self) -> &'static str {
        match self {
            AiRole::Chat => "chat",
            AiRole::Embedding => "embedding",
            AiRole::Vision => "vision",
        }
    }

    /// 中文短名，给 Settings / 提示语用。
    pub fn label(self) -> &'static str {
        match self {
            AiRole::Chat => "对话",
            AiRole::Embedding => "向量",
            AiRole::Vision => "视觉",
        }
    }
}

impl fmt::Display for AiRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// API key 包装：`Debug` / `Display` 永远只显示「是否配置 + 长度」，不显示内容。
///
/// 仍然实现 `Serialize`，因为 `config.json` 需要持久化真实 key。**不要**把
/// 这个类型序列化进日志、CLI 输出或文档；用户可见的地方请用
/// [`ApiKey::redacted`] / [`KeyStatus`] / [`RedactedRole`]。
#[derive(Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ApiKey(String);

impl ApiKey {
    /// 包装一个 key（空字符串表示未配置）。
    pub fn new(key: impl Into<String>) -> Self {
        Self(key.into())
    }

    /// 原始 key。只给真正发请求的客户端用，不要打印。
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// 非空白即视为已配置。
    pub fn is_configured(&self) -> bool {
        !self.0.trim().is_empty()
    }

    /// 未配置（空白也算未配置）。
    pub fn is_empty(&self) -> bool {
        !self.is_configured()
    }

    /// key 的字符数（只在已配置时有意义；用于 redacted 摘要）。
    pub fn len(&self) -> usize {
        self.0.chars().count()
    }

    /// 不含 key 内容的状态摘要（未配置时长度为 0）。
    pub fn status(&self) -> KeyStatus {
        let configured = self.is_configured();
        KeyStatus { configured, len: if configured { self.len() } else { 0 } }
    }

    /// 用户可见的短描述：`configured(12 chars)` 或 `missing`。
    pub fn redacted(&self) -> String {
        self.status().to_string()
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ApiKey({})", self.redacted())
    }
}

impl fmt::Display for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.redacted())
    }
}

/// key 是否配置 + 字符数；永远不含 key 内容。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyStatus {
    /// key 是否已配置（非空白）。
    pub configured: bool,
    /// key 的字符数（未配置时为 0）。
    pub len: usize,
}

impl fmt::Display for KeyStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.configured {
            write!(f, "configured({} chars)", self.len)
        } else {
            f.write_str("missing")
        }
    }
}

/// `embedding` / `vision` 的独立配置。空字符串表示「继承顶层」或「未启用」。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoleConfig {
    /// 空 → 继承 `ai.base_url`。
    pub base_url: String,
    /// 空 → 继承 `ai.api_key`。
    pub api_key: ApiKey,
    /// 空 → 该角色禁用（**不会**回退到 chat 模型）。
    pub model: String,
}

impl RoleConfig {
    /// 构造一个角色配置。
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>, model: impl Into<String>) -> Self {
        Self { base_url: base_url.into(), api_key: ApiKey::new(api_key), model: model.into() }
    }

    /// 三个字段都为空（等价于没有配置这个角色）。
    pub fn is_empty(&self) -> bool {
        self.base_url.trim().is_empty() && self.api_key.is_empty() && self.model.trim().is_empty()
    }

    /// 容错解析：坏类型按「空」处理（于是角色禁用 / 继承顶层），不 panic。
    pub fn from_value(value: &Value) -> Self {
        let mut role = Self::default();
        let Some(obj) = value.as_object() else {
            return role;
        };
        if let Some(v) = obj.get("base_url") {
            role.base_url = v.as_str().unwrap_or_default().to_string();
        }
        if let Some(v) = obj.get("api_key") {
            role.api_key = ApiKey::new(v.as_str().unwrap_or_default());
        }
        if let Some(v) = obj.get("model") {
            role.model = v.as_str().unwrap_or_default().to_string();
        }
        role
    }
}

/// `config.json` 的 `ai` 段（纯配置视图）。
///
/// 旧配置缺字段时全部走 [`Default`]：chat 保持原有行为，
/// `embedding` / `vision` 为空对象（禁用），`confirm_before_send` 默认 `true`。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    /// chat 地址，同时是 embedding / vision 的默认地址。
    pub base_url: String,
    /// chat key，同时是 embedding / vision 的默认 key。
    pub api_key: ApiKey,
    /// chat 模型。embedding / vision 不继承它。
    pub model: String,
    /// 单次回复的最大 token 数（解析保留原值；使用时用 [`AiConfig::effective_max_tokens`]）。
    pub max_tokens: u32,
    /// 采样温度（解析保留原值；使用时用 [`AiConfig::effective_temperature`]）。
    pub temperature: f32,
    /// 发送前是否弹确认。默认 `true`；应用前 diff 确认不受它控制。
    pub confirm_before_send: bool,
    /// 向量模型配置。
    pub embedding: RoleConfig,
    /// 视觉模型配置。
    pub vision: RoleConfig,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            base_url: DEFAULT_BASE_URL.into(),
            api_key: ApiKey::default(),
            model: DEFAULT_CHAT_MODEL.into(),
            max_tokens: DEFAULT_MAX_TOKENS,
            temperature: DEFAULT_TEMPERATURE,
            confirm_before_send: true,
            embedding: RoleConfig::default(),
            vision: RoleConfig::default(),
        }
    }
}

impl AiConfig {
    /// 容错解析一个 `ai` 对象：字段类型不对时逐字段回退到安全默认值。
    ///
    /// 未知字段自然忽略（前向兼容）；整个值不是对象时返回默认配置。
    /// 数值范围不在这里 clamp，由 [`validate`] 报告、[`AiConfig::effective_max_tokens`]
    /// / [`AiConfig::effective_temperature`] 在使用时收敛。
    pub fn from_value(value: &Value) -> Self {
        let mut cfg = Self::default();
        let Some(obj) = value.as_object() else {
            return cfg;
        };
        if let Some(v) = obj.get("base_url") {
            cfg.base_url = v.as_str().map(str::to_string).unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        }
        if let Some(v) = obj.get("api_key") {
            cfg.api_key = ApiKey::new(v.as_str().unwrap_or_default());
        }
        if let Some(v) = obj.get("model") {
            cfg.model = v.as_str().map(str::to_string).unwrap_or_else(|| DEFAULT_CHAT_MODEL.to_string());
        }
        if let Some(v) = obj.get("max_tokens") {
            cfg.max_tokens = v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(DEFAULT_MAX_TOKENS);
        }
        if let Some(v) = obj.get("temperature") {
            cfg.temperature = v.as_f64().map(|n| n as f32).unwrap_or(DEFAULT_TEMPERATURE);
        }
        if let Some(v) = obj.get("confirm_before_send") {
            cfg.confirm_before_send = v.as_bool().unwrap_or(true);
        }
        if let Some(v) = obj.get("embedding") {
            cfg.embedding = RoleConfig::from_value(v);
        }
        if let Some(v) = obj.get("vision") {
            cfg.vision = RoleConfig::from_value(v);
        }
        cfg
    }

    /// 解析一段 JSON 文本（通常是 `config.json` 的 `ai` 值）。
    ///
    /// 坏 JSON 返回错误交给整合层决定回退策略；字段级的坏类型由
    /// [`AiConfig::from_value`] 容错。
    pub fn from_json_str(text: &str) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_str(text)?;
        Ok(Self::from_value(&value))
    }

    /// 某个角色的独立配置对象；chat 没有独立对象（返回 `None`）。
    pub fn role_config(&self, role: AiRole) -> Option<&RoleConfig> {
        match role {
            AiRole::Chat => None,
            AiRole::Embedding => Some(&self.embedding),
            AiRole::Vision => Some(&self.vision),
        }
    }

    /// 解析出某个角色的有效配置（继承后的地址 / key / 模型）。
    pub fn role(&self, role: AiRole) -> ResolvedRole {
        let own = self.role_config(role);

        let (base_url, base_url_source) = match own {
            Some(own) => resolve_base_url(&own.base_url, &self.base_url),
            None => {
                let base = normalize_base_url(&self.base_url);
                if base.is_empty() {
                    (String::new(), FieldSource::Unset)
                } else {
                    (base, FieldSource::TopLevel)
                }
            }
        };

        let (api_key, api_key_source) = match own {
            Some(own) => resolve_api_key(&own.api_key, &self.api_key),
            None if self.api_key.is_configured() => (self.api_key.clone(), FieldSource::TopLevel),
            None => (ApiKey::default(), FieldSource::Unset),
        };

        let (model, model_source) = match own {
            Some(own) => {
                let model = own.model.trim();
                if model.is_empty() {
                    (String::new(), FieldSource::Unset)
                } else {
                    (model.to_string(), FieldSource::Role)
                }
            }
            None => {
                let model = self.model.trim();
                if model.is_empty() {
                    (String::new(), FieldSource::Unset)
                } else {
                    (model.to_string(), FieldSource::TopLevel)
                }
            }
        };

        ResolvedRole {
            role,
            base_url,
            api_key,
            model,
            base_url_source,
            api_key_source,
            model_source,
        }
    }

    /// 三个角色的有效配置。
    pub fn roles(&self) -> [ResolvedRole; 3] {
        AiRole::ALL.map(|role| self.role(role))
    }

    /// 三个角色的 redacted 摘要（可直接序列化成 CLI `--json` 输出）。
    pub fn redacted_roles(&self) -> [RedactedRole; 3] {
        AiRole::ALL.map(|role| self.role(role).redacted())
    }

    /// 使用时的 `max_tokens`：0 回退默认值，过大截到上限。
    pub fn effective_max_tokens(&self) -> u32 {
        clamp_max_tokens(self.max_tokens)
    }

    /// 使用时的 `temperature`：非有限值回退默认值，越界 clamp 到 `0..=2`。
    pub fn effective_temperature(&self) -> f32 {
        clamp_temperature(self.temperature)
    }
}

/// 独立解析一个角色（[`AiConfig::role`] 的自由函数版本）。
pub fn resolve_role(config: &AiConfig, role: AiRole) -> ResolvedRole {
    config.role(role)
}

fn resolve_base_url(own: &str, top: &str) -> (String, FieldSource) {
    let own = own.trim();
    if !own.is_empty() {
        return (normalize_base_url(own), FieldSource::Role);
    }
    let top = top.trim();
    if !top.is_empty() {
        return (normalize_base_url(top), FieldSource::TopLevel);
    }
    (String::new(), FieldSource::Unset)
}

fn resolve_api_key(own: &ApiKey, top: &ApiKey) -> (ApiKey, FieldSource) {
    if own.is_configured() {
        (own.clone(), FieldSource::Role)
    } else if top.is_configured() {
        (top.clone(), FieldSource::TopLevel)
    } else {
        (ApiKey::default(), FieldSource::Unset)
    }
}

/// 去掉首尾空白与末尾 `/`（`http://` 这种只有协议的值保持原样）。
pub fn normalize_base_url(url: &str) -> String {
    let trimmed = url.trim();
    match trimmed.split_once("://") {
        Some((scheme, rest)) if !rest.trim_end_matches('/').is_empty() => {
            format!("{scheme}://{}", rest.trim_end_matches('/'))
        }
        _ => trimmed.to_string(),
    }
}

/// 值来自哪里：角色独立对象、`ai` 顶层，还是根本没配。
///
/// 对 embedding / vision，`TopLevel` 就是「继承默认」；对 chat，
/// 顶层本来就是它自己的配置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldSource {
    /// 来自 `ai.embedding` / `ai.vision` 的独立对象。
    Role,
    /// 来自 `ai` 顶层（embedding / vision 的继承来源）。
    TopLevel,
    /// 没有配置。
    Unset,
}

impl FieldSource {
    /// 稳定的英文标识。
    pub fn as_str(self) -> &'static str {
        match self {
            FieldSource::Role => "role",
            FieldSource::TopLevel => "top_level",
            FieldSource::Unset => "unset",
        }
    }

    /// 中文短名，给 Settings / CLI 用。
    pub fn label(self) -> &'static str {
        match self {
            FieldSource::Role => "独立配置",
            FieldSource::TopLevel => "顶层默认",
            FieldSource::Unset => "未配置",
        }
    }
}

impl fmt::Display for FieldSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 角色被禁用的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DisabledReason {
    /// `model` 为空。
    MissingModel,
    /// 有 `model` 但解析不到地址。
    MissingBaseUrl,
}

impl DisabledReason {
    /// 稳定的英文标识。
    pub fn as_str(self) -> &'static str {
        match self {
            DisabledReason::MissingModel => "missing_model",
            DisabledReason::MissingBaseUrl => "missing_base_url",
        }
    }

    /// 中文提示。
    pub fn message(self) -> &'static str {
        match self {
            DisabledReason::MissingModel => "model 未配置：该能力禁用，不会发送请求",
            DisabledReason::MissingBaseUrl => "base_url 未配置：该能力不可用",
        }
    }
}

impl fmt::Display for DisabledReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 某个角色解析后的有效配置。
///
/// 字段私有，避免把 key 误当普通字符串打印；用 accessor 读取。`Debug` /
/// `Display` 都是 redacted（key 只显示状态）。
#[derive(Clone, PartialEq)]
pub struct ResolvedRole {
    role: AiRole,
    base_url: String,
    api_key: ApiKey,
    model: String,
    base_url_source: FieldSource,
    api_key_source: FieldSource,
    model_source: FieldSource,
}

impl ResolvedRole {
    /// 角色。
    pub fn role(&self) -> AiRole {
        self.role
    }

    /// 有效地址（已 trim、去掉末尾 `/`）。
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// 原始 key（只给请求客户端；不要打印）。
    pub fn api_key(&self) -> &str {
        self.api_key.as_str()
    }

    /// key 的 redacted 状态。
    pub fn key_status(&self) -> KeyStatus {
        self.api_key.status()
    }

    /// 有效模型名（空 = 禁用）。
    pub fn model(&self) -> &str {
        &self.model
    }

    /// `base_url` 的来源。
    pub fn base_url_source(&self) -> FieldSource {
        self.base_url_source
    }

    /// `api_key` 的来源。
    pub fn api_key_source(&self) -> FieldSource {
        self.api_key_source
    }

    /// `model` 的来源。
    pub fn model_source(&self) -> FieldSource {
        self.model_source
    }

    /// `model` 与 `base_url` 都有效（key 可以为空，本地网关可能免鉴权）。
    pub fn is_enabled(&self) -> bool {
        self.disabled_reason().is_none()
    }

    /// 禁用原因；`None` 表示可用。
    pub fn disabled_reason(&self) -> Option<DisabledReason> {
        if self.model.is_empty() {
            Some(DisabledReason::MissingModel)
        } else if self.base_url.is_empty() {
            Some(DisabledReason::MissingBaseUrl)
        } else {
            None
        }
    }

    /// 不含 key 内容的摘要。
    pub fn redacted(&self) -> RedactedRole {
        RedactedRole {
            role: self.role,
            enabled: self.is_enabled(),
            base_url: self.base_url.clone(),
            model: self.model.clone(),
            base_url_source: self.base_url_source,
            api_key_source: self.api_key_source,
            model_source: self.model_source,
            api_key: self.api_key.status(),
            disabled_reason: self.disabled_reason(),
        }
    }
}

impl fmt::Debug for ResolvedRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedRole")
            .field("role", &self.role)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key)
            .field("model", &self.model)
            .field("base_url_source", &self.base_url_source)
            .field("api_key_source", &self.api_key_source)
            .field("model_source", &self.model_source)
            .finish()
    }
}

impl fmt::Display for ResolvedRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.redacted().fmt(f)
    }
}

/// 可以直接给 CLI / 日志 / UI 看的角色摘要：没有 key 内容。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RedactedRole {
    /// 角色。
    pub role: AiRole,
    /// 是否可用。
    pub enabled: bool,
    /// 有效地址（可能为空）。
    pub base_url: String,
    /// 有效模型（可能为空 = 禁用）。
    pub model: String,
    /// 地址来源。
    pub base_url_source: FieldSource,
    /// key 来源。
    pub api_key_source: FieldSource,
    /// 模型来源。
    pub model_source: FieldSource,
    /// key 状态（是否配置 + 长度）。
    pub api_key: KeyStatus,
    /// 禁用原因。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<DisabledReason>,
}

impl fmt::Display for RedactedRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: enabled={} model={} base_url={} base_url_source={} api_key_source={} \
             api_key={} model_source={}",
            self.role.as_str(),
            self.enabled,
            if self.model.is_empty() { "-" } else { &self.model },
            if self.base_url.is_empty() { "-" } else { &self.base_url },
            self.base_url_source.as_str(),
            self.api_key_source.as_str(),
            self.api_key,
            self.model_source.as_str(),
        )?;
        if let Some(reason) = self.disabled_reason {
            write!(f, " disabled_reason={}", reason.as_str())?;
        }
        Ok(())
    }
}

/// 校验严重级别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// 必须修复，`--check` 应返回非 0。
    Error,
    /// 可疑但可用。
    Warning,
    /// 纯提示。
    Info,
}

impl Severity {
    /// 稳定的英文标识。
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
        }
    }
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 一条校验结果。`message` 永远不含 key 内容。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationIssue {
    /// 严重级别。
    pub severity: Severity,
    /// 相关角色（全局问题为 `None`）。
    pub role: Option<AiRole>,
    /// 字段名。
    pub field: &'static str,
    /// 稳定的机器可读 code。
    pub code: &'static str,
    /// 中文说明。
    pub message: String,
}

impl fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(role) = self.role {
            write!(f, "{role}.{}: ", self.field)?;
        } else {
            write!(f, "{}: ", self.field)?;
        }
        f.write_str(&self.message)
    }
}

/// [`validate`] 的结果集合。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValidationReport {
    issues: Vec<ValidationIssue>,
}

impl ValidationReport {
    /// 所有问题（按生成顺序）。
    pub fn issues(&self) -> &[ValidationIssue] {
        &self.issues
    }

    /// 没有问题。
    pub fn is_empty(&self) -> bool {
        self.issues.is_empty()
    }

    /// 没有 `Error`（warning / info 不阻止 `--check` 通过）。
    pub fn is_ok(&self) -> bool {
        !self.issues.iter().any(|i| i.severity == Severity::Error)
    }

    /// 是否有 warning。
    pub fn has_warnings(&self) -> bool {
        self.issues.iter().any(|i| i.severity == Severity::Warning)
    }

    /// 所有 error。
    pub fn errors(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues.iter().filter(|i| i.severity == Severity::Error)
    }

    /// 所有 warning。
    pub fn warnings(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues.iter().filter(|i| i.severity == Severity::Warning)
    }

    /// 所有 code（测试 / CLI 过滤用）。
    pub fn codes(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.issues.iter().map(|i| i.code)
    }

    fn push(&mut self, issue: ValidationIssue) {
        self.issues.push(issue);
    }

    fn error(&mut self, role: Option<AiRole>, field: &'static str, code: &'static str, message: impl Into<String>) {
        self.push(ValidationIssue { severity: Severity::Error, role, field, code, message: message.into() });
    }

    fn warning(&mut self, role: Option<AiRole>, field: &'static str, code: &'static str, message: impl Into<String>) {
        self.push(ValidationIssue { severity: Severity::Warning, role, field, code, message: message.into() });
    }

    fn info(&mut self, role: Option<AiRole>, field: &'static str, code: &'static str, message: impl Into<String>) {
        self.push(ValidationIssue { severity: Severity::Info, role, field, code, message: message.into() });
    }
}

impl fmt::Display for ValidationReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.issues.is_empty() {
            return f.write_str("AI 配置校验通过（无问题）。");
        }
        for (i, issue) in self.issues.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            write!(f, "[{}] {issue}", issue.severity)?;
        }
        Ok(())
    }
}

/// `max_tokens` 收敛：0 回退默认值，超过上限截断。
pub fn clamp_max_tokens(value: u32) -> u32 {
    if value < MIN_MAX_TOKENS {
        DEFAULT_MAX_TOKENS
    } else {
        value.min(MAX_MAX_TOKENS)
    }
}

/// `temperature` 收敛：非有限值回退默认值，越界 clamp 到 `0..=2`。
pub fn clamp_temperature(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(MIN_TEMPERATURE, MAX_TEMPERATURE)
    } else {
        DEFAULT_TEMPERATURE
    }
}

/// 简单检查一个 base URL 是否像 `http(s)://host...`。返回中文原因。
///
/// 不引入 URL crate：这里只做配置期的最低限度检查，真正的请求由 `ai` 模块发。
pub fn check_base_url(url: &str) -> Result<(), String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("为空".into());
    }
    if url.chars().any(char::is_whitespace) {
        return Err("包含空白字符".into());
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err("缺少 http:// 或 https:// 前缀".into());
    };
    if !matches!(scheme, "http" | "https") {
        return Err(format!("不支持的协议 `{scheme}`（只支持 http/https）"));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.starts_with(':') {
        return Err("缺少主机名".into());
    }
    Ok(())
}

/// URL 是否以 `/` 结尾（解析时会自动去掉，这里只用于提示）。
pub fn has_trailing_slash(url: &str) -> bool {
    url.trim().ends_with('/')
}

/// 角色当前原始的有效地址（未 normalize，用于校验尾斜杠等）。
fn raw_base_url(config: &AiConfig, role: AiRole) -> &str {
    if let Some(own) = config.role_config(role) {
        let own = own.base_url.trim();
        if !own.is_empty() {
            return own;
        }
    }
    config.base_url.trim()
}

/// 校验整个 `ai` 配置。不会输出任何 key 内容。
pub fn validate(config: &AiConfig) -> ValidationReport {
    let mut report = ValidationReport::default();

    if config.max_tokens < MIN_MAX_TOKENS {
        report.error(
            None,
            "max_tokens",
            "max_tokens_zero",
            format!(
                "max_tokens 为 0：使用时会回退到 {DEFAULT_MAX_TOKENS}；请设为 {MIN_MAX_TOKENS}..={MAX_MAX_TOKENS}。"
            ),
        );
    } else if config.max_tokens > MAX_MAX_TOKENS {
        report.warning(
            None,
            "max_tokens",
            "max_tokens_large",
            format!("max_tokens {} 超过上限 {MAX_MAX_TOKENS}：使用时会 clamp。", config.max_tokens),
        );
    }

    if !config.temperature.is_finite() {
        report.error(
            None,
            "temperature",
            "temperature_not_finite",
            format!("temperature 不是有限数字：使用时会回退到 {DEFAULT_TEMPERATURE}。"),
        );
    } else if !(MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&config.temperature) {
        report.warning(
            None,
            "temperature",
            "temperature_range",
            format!(
                "temperature {} 超出 {MIN_TEMPERATURE}..={MAX_TEMPERATURE}：使用时会 clamp。",
                config.temperature
            ),
        );
    }

    if !config.confirm_before_send {
        report.info(
            None,
            "confirm_before_send",
            "confirm_off",
            "发送前确认已关闭；应用前 diff 确认始终强制，不能关闭。",
        );
    }

    for role in AiRole::ALL {
        let resolved = config.role(role);
        let name = role.as_str();
        let raw_base = raw_base_url(config, role);

        if raw_base.is_empty() {
            if !resolved.model().is_empty() {
                report.error(
                    Some(role),
                    "base_url",
                    "empty_base_url",
                    format!("{name}: 已配置 model，但 base_url 为空（顶层与角色都没有地址），请求无法发送。"),
                );
            }
        } else if let Err(reason) = check_base_url(raw_base) {
            report.error(
                Some(role),
                "base_url",
                "invalid_base_url",
                format!("{name}: base_url 无效（{reason}）：{raw_base}"),
            );
        } else if has_trailing_slash(raw_base) {
            report.warning(
                Some(role),
                "base_url",
                "trailing_slash",
                format!(
                    "{name}: base_url 末尾有 `/`；解析时会自动去掉，建议直接写成 {}。",
                    normalize_base_url(raw_base)
                ),
            );
        }

        if resolved.model().is_empty() {
            let own_hint = match config.role_config(role) {
                Some(own) if !own.base_url.trim().is_empty() || own.api_key.is_configured() => {
                    "；已填的 base_url/api_key 不会生效"
                }
                _ => "",
            };
            report.warning(
                Some(role),
                "model",
                "empty_model",
                format!("{name}: model 为空 → 角色禁用，不会误发请求{own_hint}。填 model 才会启用。"),
            );
        } else {
            if resolved.model().chars().any(char::is_whitespace) {
                report.warning(
                    Some(role),
                    "model",
                    "model_whitespace",
                    format!("{name}: model 含空白字符：{:?}", resolved.model()),
                );
            }
            if resolved.key_status().configured {
                if resolved.api_key() != resolved.api_key().trim() {
                    report.warning(
                        Some(role),
                        "api_key",
                        "api_key_whitespace",
                        format!("{name}: api_key 前后有空白字符，不会被自动 trim。"),
                    );
                }
            } else {
                report.warning(
                    Some(role),
                    "api_key",
                    "missing_api_key",
                    format!("{name}: api_key 未配置（本地/免鉴权网关可忽略）。"),
                );
            }
        }
    }

    report
}

// ---------------------------------------------------------------------------
// 示例配置（文档与测试共用）
// ---------------------------------------------------------------------------

/// 一个地址 + 一个 key 配齐三个模型。
pub const ONE_ADDRESS_EXAMPLE: &str = r#"{
  "base_url": "http://127.0.0.1:3435/v1",
  "api_key": "local",
  "model": "gemini-2.5-flash-lite",
  "max_tokens": 4096,
  "temperature": 0.7,
  "confirm_before_send": true,
  "embedding": { "base_url": "", "api_key": "", "model": "qwen3-embedding-8b" },
  "vision": { "base_url": "", "api_key": "", "model": "gemini-2.5-flash-lite" }
}"#;

/// 三个地址 + 三个 key 分别配置。
pub const THREE_ADDRESSES_EXAMPLE: &str = r#"{
  "base_url": "http://127.0.0.1:3435/v1",
  "api_key": "local-chat",
  "model": "gemini-2.5-flash-lite",
  "embedding": {
    "base_url": "http://127.0.0.1:3436/v1",
    "api_key": "local-embedding",
    "model": "qwen3-embedding-8b"
  },
  "vision": {
    "base_url": "http://127.0.0.1:3437/v1",
    "api_key": "local-vision",
    "model": "gemini-2.5-flash-lite"
  }
}"#;

/// 混合：共享网关地址、embedding 独立 key、vision 独立地址。
pub const MIXED_EXAMPLE: &str = r#"{
  "base_url": "https://gateway.example.com/v1",
  "api_key": "YOUR_GATEWAY_KEY",
  "model": "chat-model",
  "embedding": {
    "base_url": "",
    "api_key": "YOUR_EMBEDDING_KEY",
    "model": "embedding-model"
  },
  "vision": {
    "base_url": "https://vision.example.com/v1",
    "api_key": "",
    "model": "vision-model"
  }
}"#;

/// 一条示例：机器名、中文标题、JSON（`ai` 对象本身）。
#[derive(Clone, Copy, Debug)]
pub struct ExampleConfig {
    /// 稳定英文名（测试 / CLI 用）。
    pub name: &'static str,
    /// 中文标题。
    pub label: &'static str,
    /// JSON 文本（`ai` 对象）。
    pub json: &'static str,
}

/// 三种推荐配置。
pub const EXAMPLES: [ExampleConfig; 3] = [
    ExampleConfig { name: "one_address", label: "一个地址配齐", json: ONE_ADDRESS_EXAMPLE },
    ExampleConfig { name: "three_addresses", label: "三个地址三个 key", json: THREE_ADDRESSES_EXAMPLE },
    ExampleConfig { name: "mixed", label: "混合继承", json: MIXED_EXAMPLE },
];

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SCHEMA_JSON: &str = include_str!("../docs/ai-config.schema.json");
    const DOC_MD: &str = include_str!("../docs/AI-MODEL-CONFIG.md");

    fn schema() -> Value {
        serde_json::from_str(SCHEMA_JSON).expect("schema is valid JSON")
    }

    fn example(name: &str) -> AiConfig {
        let ex = EXAMPLES.iter().find(|e| e.name == name).expect("known example");
        AiConfig::from_json_str(ex.json).expect("example parses")
    }

    #[test]
    fn legacy_config_without_new_fields_keeps_working() {
        let cfg: AiConfig = serde_json::from_str(
            r#"{"base_url":"http://127.0.0.1:3435/v1","api_key":"sk-legacy","model":"legacy-chat","max_tokens":1024,"temperature":0.3}"#,
        )
        .expect("legacy config parses");

        assert_eq!(cfg.embedding, RoleConfig::default());
        assert_eq!(cfg.vision, RoleConfig::default());
        assert!(cfg.confirm_before_send, "confirm defaults to true");
        assert_eq!(cfg.max_tokens, 1024);
        assert_eq!(cfg.temperature, 0.3);

        let chat = cfg.role(AiRole::Chat);
        assert!(chat.is_enabled());
        assert_eq!(chat.base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(chat.model(), "legacy-chat");
        assert_eq!(chat.api_key(), "sk-legacy");
        assert_eq!(chat.base_url_source(), FieldSource::TopLevel);
        assert_eq!(chat.api_key_source(), FieldSource::TopLevel);

        for role in [AiRole::Embedding, AiRole::Vision] {
            let r = cfg.role(role);
            assert!(!r.is_enabled(), "{role:?} is disabled without a model");
            assert_eq!(r.disabled_reason(), Some(DisabledReason::MissingModel));
            // 地址 / key 仍可继承，便于 UI 展示「填 model 即可启用」。
            assert_eq!(r.base_url(), "http://127.0.0.1:3435/v1");
            assert_eq!(r.api_key(), "sk-legacy");
            assert_eq!(r.base_url_source(), FieldSource::TopLevel);
            assert_eq!(r.api_key_source(), FieldSource::TopLevel);
            assert_eq!(r.model_source(), FieldSource::Unset);
        }
    }

    #[test]
    fn one_address_and_key_serve_all_three_roles() {
        let cfg = AiConfig::from_json_str(
            r#"{
                "base_url": " http://127.0.0.1:3435/v1/ ",
                "api_key": "sk-one",
                "model": "chat-m",
                "embedding": {"model": "embed-m"},
                "vision": {"model": "vision-m"}
            }"#,
        )
        .expect("parses");

        let chat = cfg.role(AiRole::Chat);
        assert_eq!(chat.base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(chat.model(), "chat-m");

        for (role, model) in [(AiRole::Embedding, "embed-m"), (AiRole::Vision, "vision-m")] {
            let r = cfg.role(role);
            assert!(r.is_enabled(), "{role:?}");
            assert_eq!(r.model(), model);
            assert_eq!(r.model_source(), FieldSource::Role);
            assert_eq!(r.base_url(), "http://127.0.0.1:3435/v1");
            assert_eq!(r.base_url_source(), FieldSource::TopLevel);
            assert_eq!(r.api_key(), "sk-one");
            assert_eq!(r.api_key_source(), FieldSource::TopLevel);
        }
    }

    #[test]
    fn three_addresses_and_keys_are_independent() {
        let cfg = AiConfig::from_json_str(THREE_ADDRESSES_EXAMPLE).expect("parses");

        let chat = cfg.role(AiRole::Chat);
        assert_eq!(chat.base_url(), "http://127.0.0.1:3435/v1");
        assert_eq!(chat.api_key(), "local-chat");
        assert_eq!(chat.model(), "gemini-2.5-flash-lite");
        assert_eq!(chat.base_url_source(), FieldSource::TopLevel);

        for (role, base, key, model) in [
            (AiRole::Embedding, "http://127.0.0.1:3436/v1", "local-embedding", "qwen3-embedding-8b"),
            (AiRole::Vision, "http://127.0.0.1:3437/v1", "local-vision", "gemini-2.5-flash-lite"),
        ] {
            let r = cfg.role(role);
            assert!(r.is_enabled(), "{role:?}");
            assert_eq!(r.base_url(), base);
            assert_eq!(r.api_key(), key);
            assert_eq!(r.model(), model);
            assert_eq!(r.base_url_source(), FieldSource::Role);
            assert_eq!(r.api_key_source(), FieldSource::Role);
            assert_eq!(r.model_source(), FieldSource::Role);
        }
    }

    #[test]
    fn mixed_inheritance_is_resolved_per_field() {
        let cfg = AiConfig::from_json_str(MIXED_EXAMPLE).expect("parses");

        let emb = cfg.role(AiRole::Embedding);
        assert_eq!(emb.base_url(), "https://gateway.example.com/v1");
        assert_eq!(emb.base_url_source(), FieldSource::TopLevel);
        assert_eq!(emb.api_key(), "YOUR_EMBEDDING_KEY");
        assert_eq!(emb.api_key_source(), FieldSource::Role);
        assert_eq!(emb.model(), "embedding-model");

        let vis = cfg.role(AiRole::Vision);
        assert_eq!(vis.base_url(), "https://vision.example.com/v1");
        assert_eq!(vis.base_url_source(), FieldSource::Role);
        assert_eq!(vis.api_key(), "YOUR_GATEWAY_KEY");
        assert_eq!(vis.api_key_source(), FieldSource::TopLevel);
        assert_eq!(vis.model(), "vision-model");
    }

    #[test]
    fn empty_model_disables_a_role_without_falling_back_to_chat() {
        let cfg = AiConfig::from_json_str(
            r#"{
                "base_url": "http://127.0.0.1:3435/v1",
                "api_key": "sk-top",
                "model": "chat-m",
                "embedding": {
                    "base_url": "http://127.0.0.1:3436/v1",
                    "api_key": "sk-embed",
                    "model": "   "
                },
                "vision": {"model": ""}
            }"#,
        )
        .expect("parses");

        let emb = cfg.role(AiRole::Embedding);
        assert!(!emb.is_enabled());
        assert_eq!(emb.disabled_reason(), Some(DisabledReason::MissingModel));
        assert_eq!(emb.model(), "");
        assert_ne!(emb.model(), cfg.role(AiRole::Chat).model());
        // 地址 / key 仍按字段解析，方便 UI 显示「只差 model」。
        assert_eq!(emb.base_url(), "http://127.0.0.1:3436/v1");
        assert_eq!(emb.api_key(), "sk-embed");

        let vis = cfg.role(AiRole::Vision);
        assert!(!vis.is_enabled());
        assert_eq!(vis.disabled_reason(), Some(DisabledReason::MissingModel));

        // chat 不受影响。
        assert!(cfg.role(AiRole::Chat).is_enabled());
    }

    #[test]
    fn api_keys_never_appear_in_debug_display_or_redacted_output() {
        let secret = "sk-super-secret-1234567890";
        let cfg = AiConfig::from_value(&json!({
            "base_url": "http://127.0.0.1:3435/v1",
            "api_key": secret,
            "model": "chat-m",
            "embedding": {"api_key": secret, "model": "embed-m"}
        }));

        let chat = cfg.role(AiRole::Chat);
        let redacted = chat.redacted();
        let outputs = [
            format!("{cfg:?}"),
            format!("{chat:?}"),
            format!("{chat}"),
            format!("{redacted:?}"),
            format!("{redacted}"),
            serde_json::to_string(&redacted).expect("redacted serializes"),
            serde_json::to_string(&cfg.redacted_roles()).expect("summary serializes"),
            format!("{:?}", cfg.api_key),
            format!("{}", cfg.api_key),
            format!("{:?}", cfg.embedding),
        ];
        for out in outputs {
            assert!(!out.contains(secret), "full secret leaked: {out}");
            assert!(!out.contains("super-secret"), "secret fragment leaked: {out}");
        }
        assert!(redacted.api_key.configured);
        assert_eq!(redacted.api_key.len, secret.chars().count());
        assert!(format!("{redacted}").contains("configured"));
    }

    #[test]
    fn key_status_reports_only_presence_and_length() {
        let key = ApiKey::new("sk-abc");
        assert!(key.is_configured());
        assert_eq!(key.status(), KeyStatus { configured: true, len: 6 });
        assert_eq!(key.status().to_string(), "configured(6 chars)");
        assert_eq!(ApiKey::new("   ").status(), KeyStatus::default());
        assert!(ApiKey::new("").is_empty());

        let debug = format!("{key:?}");
        assert!(!debug.contains("abc"), "{debug}");
        assert!(!format!("{key}").contains("abc"));
    }

    #[test]
    fn tolerant_parse_keeps_safe_defaults_for_wrong_types() {
        let cfg = AiConfig::from_value(&json!({
            "base_url": 42,
            "api_key": 7,
            "model": false,
            "max_tokens": "many",
            "temperature": "hot",
            "confirm_before_send": "yes",
            "embedding": "nope",
            "vision": {"base_url": 1, "api_key": [], "model": {}}
        }));

        assert_eq!(cfg.base_url, DEFAULT_BASE_URL);
        assert_eq!(cfg.model, DEFAULT_CHAT_MODEL);
        assert!(!cfg.api_key.is_configured());
        assert_eq!(cfg.max_tokens, DEFAULT_MAX_TOKENS);
        assert_eq!(cfg.temperature, DEFAULT_TEMPERATURE);
        assert!(cfg.confirm_before_send);
        assert_eq!(cfg.embedding, RoleConfig::default());
        assert_eq!(cfg.vision, RoleConfig::default());
        assert!(!cfg.role(AiRole::Vision).is_enabled());

        assert_eq!(AiConfig::from_value(&json!("not an object")), AiConfig::default());
        assert!(AiConfig::from_json_str("{ not json").is_err());
    }

    #[test]
    fn base_url_check_and_normalization() {
        assert!(check_base_url("http://127.0.0.1:3435/v1").is_ok());
        assert!(check_base_url("https://api.example.com/v1").is_ok());
        assert!(check_base_url("").is_err());
        assert!(check_base_url("127.0.0.1:3435").is_err());
        assert!(check_base_url("ftp://example.com/v1").is_err());
        assert!(check_base_url("http:///v1").is_err());
        assert!(check_base_url("http://exa mple.com").is_err());

        assert!(has_trailing_slash("http://x/v1/"));
        assert!(!has_trailing_slash("http://x/v1"));

        assert_eq!(normalize_base_url(" http://x/v1/// "), "http://x/v1");
        assert_eq!(normalize_base_url("http://"), "http://");

        let cfg = AiConfig::from_json_str(r#"{"base_url":"  http://x/v1///  ","model":"m"}"#).unwrap();
        assert_eq!(cfg.base_url, "  http://x/v1///  ", "raw value is preserved");
        assert_eq!(cfg.role(AiRole::Chat).base_url(), "http://x/v1");
    }

    #[test]
    fn clamps_keep_numbers_in_range() {
        assert_eq!(clamp_max_tokens(0), DEFAULT_MAX_TOKENS);
        assert_eq!(clamp_max_tokens(5), 5);
        assert_eq!(clamp_max_tokens(u32::MAX), MAX_MAX_TOKENS);
        assert_eq!(clamp_temperature(-1.0), MIN_TEMPERATURE);
        assert_eq!(clamp_temperature(3.0), MAX_TEMPERATURE);
        assert_eq!(clamp_temperature(f32::NAN), DEFAULT_TEMPERATURE);

        let cfg = AiConfig::from_json_str(r#"{"max_tokens":0,"temperature":9.0}"#).unwrap();
        assert_eq!(cfg.effective_max_tokens(), DEFAULT_MAX_TOKENS);
        assert_eq!(cfg.effective_temperature(), MAX_TEMPERATURE);
    }

    #[test]
    fn validation_flags_url_ranges_and_empty_roles() {
        let cfg = AiConfig::from_json_str(
            r#"{
                "base_url": "ftp://example.com/v1/",
                "model": "",
                "max_tokens": 0,
                "temperature": 9.0,
                "confirm_before_send": false,
                "embedding": {
                    "base_url": "http://127.0.0.1:3435/v1/",
                    "api_key": "sk-x",
                    "model": ""
                }
            }"#,
        )
        .unwrap();

        let report = validate(&cfg);
        assert!(!report.is_ok(), "ftp URL and max_tokens=0 are errors");
        let codes: Vec<_> = report.codes().collect();
        for expected in [
            "invalid_base_url",
            "trailing_slash",
            "empty_model",
            "max_tokens_zero",
            "temperature_range",
            "confirm_off",
        ] {
            assert!(codes.contains(&expected), "missing {expected}: {codes:?}\n{report}");
        }
        assert!(report.has_warnings());
        // 报告里没有 key 内容。
        assert!(!format!("{report}").contains("sk-x"));
    }

    #[test]
    fn validation_accepts_default_config_but_notes_missing_key() {
        let report = validate(&AiConfig::default());
        assert!(report.is_ok(), "{report}");
        let codes: Vec<_> = report.codes().collect();
        assert!(codes.contains(&"missing_api_key"));
        // embedding / vision 默认禁用是正常的；chat 有默认模型，不应报 empty_model。
        let chat_codes: Vec<_> =
            report.issues().iter().filter(|i| i.role == Some(AiRole::Chat)).map(|i| i.code).collect();
        assert!(!chat_codes.contains(&"empty_model"), "default chat model is set: {chat_codes:?}");
    }

    #[test]
    fn schema_matches_the_rust_model() {
        let s = schema();
        assert_eq!(s["type"].as_str(), Some("object"));
        assert_eq!(s["additionalProperties"].as_bool(), Some(false));

        let props = s["properties"].as_object().expect("properties object");
        let expected = [
            "base_url",
            "api_key",
            "model",
            "max_tokens",
            "temperature",
            "confirm_before_send",
            "embedding",
            "vision",
        ];
        assert_eq!(props.len(), expected.len());
        for field in expected {
            assert!(props.contains_key(field), "schema missing {field}");
        }

        let role = &s["$defs"]["role"];
        let role_props = role["properties"].as_object().expect("role properties");
        let role_fields = ["base_url", "api_key", "model"];
        assert_eq!(role_props.len(), role_fields.len());
        for field in role_fields {
            assert!(role_props.contains_key(field), "role schema missing {field}");
        }
        assert_eq!(role["additionalProperties"].as_bool(), Some(false));

        assert_eq!(props["base_url"]["default"].as_str(), Some(DEFAULT_BASE_URL));
        assert_eq!(props["model"]["default"].as_str(), Some(DEFAULT_CHAT_MODEL));
        assert_eq!(props["api_key"]["type"].as_str(), Some("string"));
        assert_eq!(props["max_tokens"]["minimum"].as_u64(), Some(u64::from(MIN_MAX_TOKENS)));
        assert_eq!(props["max_tokens"]["maximum"].as_u64(), Some(u64::from(MAX_MAX_TOKENS)));
        assert_eq!(props["max_tokens"]["default"].as_u64(), Some(u64::from(DEFAULT_MAX_TOKENS)));
        // f32 -> f64 不是精确的十进制相等（0.7f32 != 0.7f64），用容差比较。
        let close = |v: Option<f64>, expected: f32| {
            let v = v.expect("schema number");
            assert!((v - f64::from(expected)).abs() < 1e-6, "{v} != {expected}");
        };
        close(props["temperature"]["minimum"].as_f64(), MIN_TEMPERATURE);
        close(props["temperature"]["maximum"].as_f64(), MAX_TEMPERATURE);
        close(props["temperature"]["default"].as_f64(), DEFAULT_TEMPERATURE);
        assert_eq!(props["confirm_before_send"]["default"].as_bool(), Some(true));
        assert_eq!(props["embedding"]["$ref"].as_str(), Some("#/$defs/role"));
        assert_eq!(props["vision"]["$ref"].as_str(), Some("#/$defs/role"));
    }

    #[test]
    fn examples_match_the_schema_and_validate_cleanly() {
        let s = schema();
        for ex in EXAMPLES {
            let value: Value = serde_json::from_str(ex.json).expect("example is JSON");
            check_schema(&value, &s, &s, ex.name).unwrap_or_else(|e| panic!("{}: {e}", ex.name));

            let cfg = AiConfig::from_value(&value);
            let report = validate(&cfg);
            assert!(report.is_ok(), "{}: {report}", ex.name);
            assert!(!report.has_warnings(), "{}: {report}", ex.name);
            for role in AiRole::ALL {
                let r = cfg.role(role);
                assert!(r.is_enabled(), "{}: {role:?} should be enabled", ex.name);
                assert_eq!(r.disabled_reason(), None);
            }
        }
    }

    #[test]
    fn documentation_examples_match_the_code_examples() {
        let blocks = json_code_blocks(DOC_MD);
        let expected: Vec<Value> =
            EXAMPLES.iter().map(|e| serde_json::from_str(e.json).expect("example JSON")).collect();
        let mut seen = vec![false; expected.len()];
        let mut ai_blocks = 0;
        for block in blocks {
            let value: Value = serde_json::from_str(&block).expect("documentation JSON block parses");
            let Some(ai) = value.get("ai") else { continue };
            ai_blocks += 1;
            let Some(pos) = expected.iter().position(|e| e == ai) else {
                panic!("documentation example does not match any EXAMPLES constant: {ai}");
            };
            seen[pos] = true;
        }
        assert_eq!(ai_blocks, EXAMPLES.len(), "documentation should contain exactly the three ai examples");
        assert!(seen.iter().all(|s| *s), "every mode appears in the documentation");
    }

    #[test]
    fn serde_roundtrip_preserves_the_config() {
        let cfg = example("three_addresses");
        let text = serde_json::to_string(&cfg).expect("serializes");
        let back: AiConfig = serde_json::from_str(&text).expect("deserializes");
        assert_eq!(cfg, back);
        // 持久化路径必须保留 key（redacted 输出才是安全的展示路径）。
        assert!(text.contains("local-embedding"));
    }

    // --- helpers -----------------------------------------------------------

    fn resolve_ref<'a>(schema: &'a Value, root: &'a Value) -> &'a Value {
        if let Some(name) = schema
            .get("$ref")
            .and_then(Value::as_str)
            .and_then(|r| r.strip_prefix("#/$defs/"))
        {
            return &root["$defs"][name];
        }
        schema
    }

    /// 只实现本 schema 用到的子集（type / properties / additionalProperties /
    /// minimum / maximum / $ref），避免为测试新增依赖。
    fn check_schema(value: &Value, schema: &Value, root: &Value, path: &str) -> Result<(), String> {
        let schema = resolve_ref(schema, root);
        match schema.get("type").and_then(Value::as_str) {
            Some("object") => {
                let obj = value.as_object().ok_or_else(|| format!("{path}: expected object"))?;
                let props = schema.get("properties").and_then(Value::as_object);
                for (key, child) in obj {
                    let Some(child_schema) = props.and_then(|p| p.get(key)) else {
                        if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
                            return Err(format!("{path}.{key}: additional property not allowed"));
                        }
                        continue;
                    };
                    check_schema(child, child_schema, root, &format!("{path}.{key}"))?;
                }
            }
            Some("string") => {
                value.as_str().ok_or_else(|| format!("{path}: expected string"))?;
            }
            Some("integer") => {
                if value.as_i64().is_none() && value.as_u64().is_none() {
                    return Err(format!("{path}: expected integer"));
                }
            }
            Some("number") => {
                value.as_f64().ok_or_else(|| format!("{path}: expected number"))?;
            }
            Some("boolean") => {
                value.as_bool().ok_or_else(|| format!("{path}: expected boolean"))?;
            }
            Some(other) => return Err(format!("{path}: unsupported schema type {other}")),
            None => {}
        }
        if let Some(min) = schema.get("minimum").and_then(Value::as_f64) {
            let n = value.as_f64().ok_or_else(|| format!("{path}: minimum on non-number"))?;
            if n < min {
                return Err(format!("{path}: {n} < minimum {min}"));
            }
        }
        if let Some(max) = schema.get("maximum").and_then(Value::as_f64) {
            let n = value.as_f64().ok_or_else(|| format!("{path}: maximum on non-number"))?;
            if n > max {
                return Err(format!("{path}: {n} > maximum {max}"));
            }
        }
        Ok(())
    }

    fn json_code_blocks(markdown: &str) -> Vec<String> {
        let mut blocks = Vec::new();
        let mut current: Option<String> = None;
        for line in markdown.lines() {
            match &mut current {
                Some(buf) => {
                    if line.trim() == "```" {
                        blocks.push(std::mem::take(buf));
                        current = None;
                    } else {
                        buf.push_str(line);
                        buf.push('\n');
                    }
                }
                None => {
                    if matches!(line.trim(), "```json" | "```JSON") {
                        current = Some(String::new());
                    }
                }
            }
        }
        blocks
    }
}
