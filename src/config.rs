use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::provider::Provider;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(skip)]
    pub settings_file: Option<PathBuf>,
    /// Optional secret-only JSON file, resolved beside the settings file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credentials_file: Option<PathBuf>,
    #[serde(skip)]
    pub(crate) external_secrets: ExternalSecrets,
    pub port: u16,
    #[serde(default)]
    pub provider: Provider,
    pub model: String,
    /// Session graduation policy. Defaults to deterministic local compression;
    /// cloud generation is optional enrichment and always has a local fallback.
    #[serde(default)]
    pub compression: CompressionConfig,
    /// Vertex AI (Google Cloud) project for `provider = "vertex"`. ADC auth, so
    /// it bills GCP credit instead of a metered API key. Falls back to the
    /// IRONMEM_VERTEX_PROJECT env var when unset.
    #[serde(default)]
    pub vertex_project: Option<String>,
    /// Vertex region (or "global"). Override with IRONMEM_VERTEX_LOCATION.
    #[serde(default = "default_vertex_location")]
    pub vertex_location: String,
    pub inject_limit: usize,
    #[serde(default)]
    pub working_set: crate::working_set::Config,
    #[serde(default)]
    pub assertions: crate::assertions::Config,
    pub max_observation_bytes: usize,
    pub db_path: String,
    #[serde(default)]
    pub database_url: Option<String>,
    #[serde(default = "default_mcp_transport")]
    pub mcp_transport: String,
    #[serde(default = "default_mcp_sse_port")]
    pub mcp_sse_port: u16,
    #[serde(default)]
    pub auth_token: Option<String>,
    /// Administrative capabilities granted to the shared-token Streamable HTTP
    /// MCP endpoint. Stdio MCP is a local-operator channel; remote/shared MCP
    /// receives no influence-policy authority unless explicitly configured.
    #[serde(default)]
    pub mcp_capabilities: Vec<String>,
    /// Namespace allowlist for shared-token MCP administrative capabilities.
    /// Empty means all namespaces, but only after a capability is granted.
    #[serde(default)]
    pub mcp_namespaces: Vec<String>,
    /// Optional authenticated proxy for the loopback Streamable HTTP endpoint.
    pub mcp_gateway: Option<McpGatewayConfig>,
    #[serde(default)]
    pub embedding: EmbeddingConfig,
    #[serde(default)]
    pub rerank: RerankConfig,
    #[serde(default)]
    pub llm_retry: LlmRetryConfig,
    #[serde(default)]
    pub temporal_trust: TemporalTrustConfig,
    #[serde(default)]
    pub governance_router: GovernanceRouterConfig,
    #[serde(default)]
    pub multi_hop: MultiHopConfig,
    #[serde(default)]
    pub ranking: RankingLeversConfig,
    /// Per-agent API keys for the REST server. Empty (default) = no agent
    /// auth (local single-user mode). Non-empty = every REST request must
    /// present a listed bearer token; the resolved agent identity is enforced
    /// against namespace allowlists and stamped as writer_identity on writes.
    #[serde(default)]
    pub agent_keys: Vec<AgentKeyConfig>,
    #[serde(default)]
    pub observer: ObserverConfig,
    #[serde(default)]
    pub storage: StorageConfig,
    #[serde(default)]
    pub auto_dream: AutoDreamConfig,
    #[serde(default)]
    pub auto_compress: AutoCompressConfig,
    #[serde(default)]
    pub scheduler: SchedulerConfig,
    /// Purpose-bound memory egress. Disabled and permissive by default.
    #[serde(default)]
    pub influence: InfluenceConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpGatewayConfig {
    pub issuer: String,
    pub audience: String,
    #[serde(default)]
    pub diagnostics_emails: Vec<String>,
    #[serde(default)]
    pub diagnostics_namespaces: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InfluenceMode {
    #[default]
    Advisory,
    Strict,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContradictionHighRiskMode {
    #[default]
    Annotate,
    RequireSource,
    RequireConfirmation,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InfluenceConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub mode: InfluenceMode,
    #[serde(default)]
    pub require_purpose: bool,
    #[serde(default)]
    pub require_trusted_attestation: bool,
    #[serde(default = "default_true")]
    pub record_denials: bool,
    #[serde(default = "default_true")]
    pub fail_closed_on_policy_error: bool,
    #[serde(default = "default_true")]
    pub confirmation_replay_protection: bool,
    #[serde(default)]
    pub high_risk_requires_source: bool,
    #[serde(default)]
    pub critical_risk_requires_confirmation: bool,
    #[serde(default)]
    pub contradiction_high_risk_mode: ContradictionHighRiskMode,
    /// Protected file containing the trusted-runtime HMAC key. Never inline key material.
    #[serde(default)]
    pub attestation_key_file: Option<String>,
    /// Protected file containing the confirmation-receipt HMAC key.
    #[serde(default)]
    pub confirmation_key_file: Option<String>,
}

impl Default for InfluenceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: InfluenceMode::Advisory,
            require_purpose: false,
            require_trusted_attestation: false,
            record_denials: true,
            fail_closed_on_policy_error: true,
            confirmation_replay_protection: true,
            high_risk_requires_source: false,
            critical_risk_requires_confirmation: false,
            contradiction_high_risk_mode: ContradictionHighRiskMode::Annotate,
            attestation_key_file: None,
            confirmation_key_file: None,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CompressionMode {
    #[default]
    Local,
    CloudWithLocalFallback,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompressionConfig {
    #[serde(default)]
    pub mode: CompressionMode,
}

impl Default for CompressionConfig {
    fn default() -> Self {
        Self {
            mode: CompressionMode::Local,
        }
    }
}

/// (W3.1) Iterative multi-hop retrieval. For questions that chain facts across
/// turns, the retriever runs extra retrieve→reason→re-query hops. Gated to
/// multi-hop-looking queries only (see `retrieval::is_multi_hop_query`), so
/// single-hop recall pays no extra latency. `enabled` is overridable at runtime
/// via `IRONMEM_MULTI_HOP_ENABLED` (0/1) when latency needs to be cut fast.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultiHopConfig {
    #[serde(default = "default_multi_hop_enabled")]
    pub enabled: bool,
    /// Total retrieval passes (>=1). 2 = one bridge hop after the first search.
    #[serde(default = "default_multi_hop_max_hops")]
    pub max_hops: usize,
}

impl Default for MultiHopConfig {
    fn default() -> Self {
        Self {
            enabled: default_multi_hop_enabled(),
            max_hops: default_multi_hop_max_hops(),
        }
    }
}

fn default_multi_hop_enabled() -> bool {
    true
}

fn default_multi_hop_max_hops() -> usize {
    2
}

/// (#3) Heuristic auto-dream trigger. When enabled, a background watcher fires a
/// consolidation + synthesis pass for a project after it has been idle past the
/// gap threshold. Opt-in (default OFF) and intentionally thin: one signal (idle
/// gap), ledgered with a trigger_reason. Volume triggers and depth scaling are
/// deliberately deferred.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoDreamConfig {
    #[serde(default = "default_auto_dream_enabled")]
    pub enabled: bool,
    /// Idle minutes after a project's last activity before a consolidation pass
    /// is triggered.
    #[serde(default = "default_auto_dream_gap_minutes")]
    pub gap_minutes: u32,
}

impl Default for AutoDreamConfig {
    fn default() -> Self {
        Self {
            enabled: default_auto_dream_enabled(),
            gap_minutes: default_auto_dream_gap_minutes(),
        }
    }
}

fn default_auto_dream_enabled() -> bool {
    false
}

fn default_auto_dream_gap_minutes() -> u32 {
    15
}

/// Sleep-cycle compression defaults. This stays off until the user runs
/// `ironmem scheduler run` or explicitly enables a launcher, but the CLI uses
/// these conservative thresholds when no flags are provided.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoCompressConfig {
    #[serde(default = "default_auto_compress_enabled")]
    pub enabled: bool,
    #[serde(default = "default_auto_compress_idle_minutes")]
    pub idle_minutes: u32,
    #[serde(default = "default_auto_compress_min_observations")]
    pub min_observations: i64,
    #[serde(default = "default_auto_compress_limit")]
    pub limit: i64,
    #[serde(default = "default_auto_compress_provider_backoff_minutes")]
    pub provider_backoff_minutes: u32,
    #[serde(default = "default_auto_compress_lease_minutes")]
    pub lease_minutes: u32,
}

impl Default for AutoCompressConfig {
    fn default() -> Self {
        Self {
            enabled: default_auto_compress_enabled(),
            idle_minutes: default_auto_compress_idle_minutes(),
            min_observations: default_auto_compress_min_observations(),
            limit: default_auto_compress_limit(),
            provider_backoff_minutes: default_auto_compress_provider_backoff_minutes(),
            lease_minutes: default_auto_compress_lease_minutes(),
        }
    }
}

fn default_auto_compress_enabled() -> bool {
    false
}

fn default_auto_compress_idle_minutes() -> u32 {
    30
}

fn default_auto_compress_min_observations() -> i64 {
    50
}

fn default_auto_compress_limit() -> i64 {
    20
}

fn default_auto_compress_provider_backoff_minutes() -> u32 {
    30
}

fn default_auto_compress_lease_minutes() -> u32 {
    30
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SchedulerConfig {
    #[serde(default = "default_scheduler_enabled")]
    pub enabled: bool,
    #[serde(default = "default_scheduler_sweep_interval_minutes")]
    pub sweep_interval_minutes: u32,
    #[serde(default = "default_scheduler_dream_interval_hours")]
    pub dream_interval_hours: u32,
    #[serde(default = "default_scheduler_launchd_label")]
    pub launchd_label: String,
}

impl Default for SchedulerConfig {
    fn default() -> Self {
        Self {
            enabled: default_scheduler_enabled(),
            sweep_interval_minutes: default_scheduler_sweep_interval_minutes(),
            dream_interval_hours: default_scheduler_dream_interval_hours(),
            launchd_label: default_scheduler_launchd_label(),
        }
    }
}

fn default_scheduler_enabled() -> bool {
    false
}

fn default_scheduler_sweep_interval_minutes() -> u32 {
    15
}

fn default_scheduler_dream_interval_hours() -> u32 {
    24
}

fn default_scheduler_launchd_label() -> String {
    "com.execlayer.ironmem.sleep".to_string()
}

/// (#1) Governed retrieval router (paper M3): the writer trust-tier recorded on
/// every memory becomes a query-time ranking signal, so user-explicit (`High`)
/// facts outrank machine-derived (`Medium`) ones and `Low`/`Untrusted` writers
/// are demoted. Additive and symmetric around `Medium`, so it only reorders
/// near-ties. See `governance::tier_authority_boost`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GovernanceRouterConfig {
    /// Authority weight added to a candidate's retrieval score by writer tier.
    /// 0.0 = off. Defaults to a conservative on-value (matches `temporal_trust`).
    #[serde(default = "default_router_weight")]
    pub weight: f64,
}

impl Default for GovernanceRouterConfig {
    fn default() -> Self {
        Self {
            weight: default_router_weight(),
        }
    }
}

fn default_router_weight() -> f64 {
    0.05
}

/// Phase 1 ranking levers (memory-leadership roadmap): each defaults to the
/// pre-lever behavior so a deploy is a no-op until a weight is raised, and each
/// can be A/B-tuned via env at startup (see `server::router`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankingLeversConfig {
    /// Times the chunk-parent (skim layer) id-list is fused for open-domain
    /// queries. 0 disables chunk recall; 1 (default) gives it FTS footing.
    #[serde(default = "default_chunk_fusion_weight")]
    pub chunk_fusion_weight: usize,
    /// Graph evidence-chain bridge depth. 1 (default) = historical single hop.
    #[serde(default = "default_graph_chain_depth")]
    pub graph_chain_depth: usize,
    /// Demotion weight for candidates whose only edge support was superseded
    /// by another candidate's live edge. 0.0 (default) = off.
    #[serde(default)]
    pub stale_demotion_weight: f64,
    /// Activation boost weight (importance × maturity × recency). 0.0 = off.
    #[serde(default)]
    pub activation_weight: f64,
    /// Recency half-life (days) for the activation boost.
    #[serde(default = "default_activation_halflife_days")]
    pub activation_halflife_days: f64,
    /// Abstention guard: drop results sharing less than this fraction of the
    /// query's salient terms. 0.0 (default) = off.
    #[serde(default)]
    pub abstention_min_overlap: f64,
    /// T0 lexical early exit: skip embedding/auxiliary recall when the top FTS
    /// hit already contains every salient query term. false (default) = off.
    #[serde(default)]
    pub tier_early_exit: bool,
}

impl Default for RankingLeversConfig {
    fn default() -> Self {
        Self {
            chunk_fusion_weight: default_chunk_fusion_weight(),
            graph_chain_depth: default_graph_chain_depth(),
            stale_demotion_weight: 0.0,
            activation_weight: 0.0,
            activation_halflife_days: default_activation_halflife_days(),
            abstention_min_overlap: 0.0,
            tier_early_exit: false,
        }
    }
}

/// External storage engines (HYBRID mode): route vector recall through Qdrant
/// and/or graph recall through Neo4j while IronMem keeps identity, governance,
/// and the audit trail. Defaults are the native engine — a deploy with this
/// section absent behaves exactly as before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageConfig {
    /// "native" (default) or "qdrant".
    #[serde(default = "default_backend_native")]
    pub vector_backend: String,
    #[serde(default = "default_qdrant_url")]
    pub qdrant_url: String,
    #[serde(default = "default_qdrant_collection")]
    pub qdrant_collection: String,
    /// Vector dimension for the Qdrant collection (must match the embedder).
    #[serde(default = "default_qdrant_dim")]
    pub qdrant_dim: usize,
    /// "native" (default) or "neo4j".
    #[serde(default = "default_backend_native")]
    pub graph_backend: String,
    #[serde(default = "default_neo4j_url")]
    pub neo4j_url: String,
    #[serde(default = "default_neo4j_database")]
    pub neo4j_database: String,
    #[serde(default = "default_neo4j_user")]
    pub neo4j_user: String,
    #[serde(default)]
    pub neo4j_pass: String,
}

impl Default for StorageConfig {
    fn default() -> Self {
        Self {
            vector_backend: default_backend_native(),
            qdrant_url: default_qdrant_url(),
            qdrant_collection: default_qdrant_collection(),
            qdrant_dim: default_qdrant_dim(),
            graph_backend: default_backend_native(),
            neo4j_url: default_neo4j_url(),
            neo4j_database: default_neo4j_database(),
            neo4j_user: default_neo4j_user(),
            neo4j_pass: String::new(),
        }
    }
}

fn default_backend_native() -> String {
    "native".to_string()
}
fn default_qdrant_url() -> String {
    "http://localhost:6333".to_string()
}
fn default_qdrant_collection() -> String {
    "ironmem".to_string()
}
fn default_qdrant_dim() -> usize {
    384
}
fn default_neo4j_url() -> String {
    "http://localhost:7474".to_string()
}
fn default_neo4j_database() -> String {
    "neo4j".to_string()
}
fn default_neo4j_user() -> String {
    "neo4j".to_string()
}

/// Observer pass (Phase 2): append-only, timestamped, priority-tagged
/// observation log emitted beside the narrative at compression time — the
/// non-destructive alternative to lossy summarization. Off by default: it
/// adds one LLM call per compression; set a cheap `model` to control cost.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserverConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Model for the observer call. Empty = the main compression model.
    #[serde(default)]
    pub model: String,
    /// Cap on stored log lines per session.
    #[serde(default = "default_observer_max_lines")]
    pub max_lines: usize,
}

impl Default for ObserverConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: String::new(),
            max_lines: default_observer_max_lines(),
        }
    }
}

fn default_observer_max_lines() -> usize {
    60
}

/// One agent's API key: bearer `token` resolves to `agent_id`, which may only
/// touch the listed `namespaces` (empty = all). Writes performed under this
/// key carry `writer_identity = "agent:<agent_id>"` so the ledger attributes
/// every memory to the agent that wrote it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentKeyConfig {
    pub token: String,
    pub agent_id: String,
    #[serde(default)]
    pub namespaces: Vec<String>,
    /// Administrative capabilities are independent of namespace read/write.
    /// Influence policy uses `influence_policy:read` and
    /// `influence_policy:write`; neither is implied by namespace access.
    #[serde(default)]
    pub capabilities: Vec<String>,
}

fn default_chunk_fusion_weight() -> usize {
    1
}

fn default_graph_chain_depth() -> usize {
    1
}

fn default_activation_halflife_days() -> f64 {
    30.0
}

/// Temporal trust trajectory as a retrieval signal (paper Finding 4: "standard
/// semantic consolidation often destroys crucial chronological cues"). Each
/// memory accrues a trajectory — first_seen / last_validated / receipt-confirmed
/// ref_count — and this controls how much that trajectory boosts retrieval rank.
/// `weight = 0.0` (the default) is a pure no-op: the trajectory is still recorded
/// and exposed, but ranking is unchanged, so the lever can be A/B-tuned against
/// the funnel without a rebuild.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemporalTrustConfig {
    /// Multiplier on the trajectory boost added to a candidate's retrieval score.
    /// 0.0 = off. Small values (≈0.05–0.15) nudge recently-validated, frequently-
    /// referenced memories up without overriding semantic relevance. Defaults to a
    /// conservative on-value so the trust trajectory actually shapes ranking; the
    /// base reciprocal-rank term stays dominant, so it only reorders near-ties.
    #[serde(default = "default_trust_weight")]
    pub weight: f64,
    /// Half-life (days) for the recency term: a memory last validated this many
    /// days ago contributes half the recency boost of one validated just now.
    #[serde(default = "default_trust_halflife_days")]
    pub recency_halflife_days: f64,
    /// Saturating scale on the reference-count term, so a heavily-referenced
    /// memory can't dominate purely on popularity.
    #[serde(default = "default_trust_ref_saturation")]
    pub ref_saturation: f64,
    /// (B) Times the date-bearing temporal-event id-list is pushed into RRF
    /// fusion (>=1). 1 = unchanged; higher lifts exact dated facts that semantic
    /// and keyword channels rank low (LoCoMo temporal questions). Gated, A/B-able.
    #[serde(default = "default_temporal_event_fusion_weight")]
    pub temporal_event_fusion_weight: usize,
}

impl Default for TemporalTrustConfig {
    fn default() -> Self {
        Self {
            weight: default_trust_weight(),
            recency_halflife_days: default_trust_halflife_days(),
            ref_saturation: default_trust_ref_saturation(),
            temporal_event_fusion_weight: default_temporal_event_fusion_weight(),
        }
    }
}

fn default_trust_weight() -> f64 {
    0.05
}

fn default_trust_halflife_days() -> f64 {
    30.0
}

fn default_trust_ref_saturation() -> f64 {
    5.0
}

fn default_temporal_event_fusion_weight() -> usize {
    1
}

/// LLM reranking of retrieval candidates. Off by default: it adds one provider
/// call (and its latency) per query. When enabled, retrieval pulls a `pool`-sized
/// candidate set that a fast model reranks down to the requested limit — the
/// precision lever for date- and answer-specific questions where the answer
/// memory is in the pool but not yet in the top few.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RerankConfig {
    /// Default on/off when a request doesn't specify `?rerank=`.
    #[serde(default)]
    pub enabled: bool,
    /// Model for the rerank scoring call. Empty (the default) means "use the
    /// compression `model`" — always available and as capable as the model the
    /// user already trusts. Set a cheaper/faster model id here to override.
    #[serde(default = "default_rerank_model")]
    pub model: String,
    /// Minimum candidate-pool size to rerank from (the effective pool is at least
    /// twice the requested limit, so there is always headroom to promote a buried
    /// answer memory into the top results).
    #[serde(default = "default_rerank_pool")]
    pub pool: usize,
    /// Rerank backend: "llm" (generative reorder, default) or "cross_encoder"
    /// (on-device ONNX cross-encoder via fastembed — stable calibrated scores).
    /// The cross-encoder falls back to the LLM reranker if its model can't load.
    #[serde(default = "default_rerank_backend")]
    pub backend: String,
    /// Cross-encoder model id when `backend = "cross_encoder"`
    /// (e.g. "bge-reranker-v2-m3", "bge-reranker-base").
    #[serde(default = "default_cross_encoder_model")]
    pub cross_encoder_model: String,
    /// Max candidates the cross-encoder scores per query. Reranking the full wide
    /// pool (~100+) on CPU is slow; capping to the top-N by base rank keeps the
    /// per-query cost bounded while still covering most buried answers. The tail
    /// beyond N keeps its base order (recall-safe).
    #[serde(default = "default_cross_encoder_max_candidates")]
    pub cross_encoder_max_candidates: usize,
    /// T2→T3 escalation threshold on the cross-encoder's top-two score margin
    /// (raw model logits). When the margin is below this, the ordering is
    /// ambiguous and the LLM reranker is invoked instead. 0.0 (default) never
    /// escalates — cross-encoder results stay final.
    #[serde(default)]
    pub escalate_margin: f64,
}

impl RerankConfig {
    pub fn local_only(&self) -> bool {
        self.backend.eq_ignore_ascii_case("cross_encoder_only")
    }

    pub fn cross_encoder(&self) -> bool {
        self.local_only() || self.backend.eq_ignore_ascii_case("cross_encoder")
    }
}

impl Default for RerankConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            model: default_rerank_model(),
            pool: default_rerank_pool(),
            backend: default_rerank_backend(),
            cross_encoder_model: default_cross_encoder_model(),
            cross_encoder_max_candidates: default_cross_encoder_max_candidates(),
            escalate_margin: 0.0,
        }
    }
}

fn default_rerank_backend() -> String {
    "llm".to_string()
}

fn default_cross_encoder_model() -> String {
    "bge-reranker-v2-m3".to_string()
}

fn default_cross_encoder_max_candidates() -> usize {
    64
}

fn default_rerank_model() -> String {
    // Empty ⇒ fall back to the compression `model` at call time (see retrieval).
    String::new()
}

fn default_rerank_pool() -> usize {
    50
}

/// Retry policy for provider calls that are safe to repeat: compression,
/// profile/reflection completions, and retrieval reranking. The defaults are
/// intentionally conservative for Vertex quota bursts while still surfacing
/// hard failures quickly.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmRetryConfig {
    #[serde(default = "default_llm_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_llm_initial_backoff_ms")]
    pub initial_backoff_ms: u64,
}

impl Default for LlmRetryConfig {
    fn default() -> Self {
        Self {
            max_attempts: default_llm_max_attempts(),
            initial_backoff_ms: default_llm_initial_backoff_ms(),
        }
    }
}

fn default_llm_max_attempts() -> u32 {
    3
}

fn default_llm_initial_backoff_ms() -> u64 {
    500
}

/// Semantic-retrieval configuration. Local-first / no-egress by default.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbeddingConfig {
    /// auto | ollama | openai | google | onnx | none
    #[serde(default = "default_embed_provider")]
    pub provider: String,
    /// Override the per-provider default model.
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default = "default_ollama_url")]
    pub ollama_url: String,
    /// When `provider` is `auto` and no local embedder is available, send
    /// memory text to OpenAI if `OPENAI_API_KEY` is set. Off by default.
    /// `IRONMEM_EMBED_ALLOW_CLOUD=1` enables the same path.
    #[serde(default)]
    pub allow_cloud_fallback: bool,
    #[serde(default)]
    pub weights: Weights,
    #[serde(default = "default_half_life")]
    pub recency_half_life_days: f64,
}

impl Default for EmbeddingConfig {
    fn default() -> Self {
        Self {
            provider: default_embed_provider(),
            model: None,
            ollama_url: default_ollama_url(),
            allow_cloud_fallback: false,
            weights: Weights::default(),
            recency_half_life_days: default_half_life(),
        }
    }
}

/// Blend weights for session-start injection ranking.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Weights {
    #[serde(default = "default_w_relevance")]
    pub relevance: f64,
    #[serde(default = "default_w_recency")]
    pub recency: f64,
    #[serde(default = "default_w_importance")]
    pub importance: f64,
    /// Optional per-`kind` score multipliers that override the built-in priors
    /// in [`Weights::kind_multiplier`]. Absent in legacy settings → empty map →
    /// built-in defaults apply. Keys are memory kinds (e.g. `"preference"`).
    #[serde(default)]
    pub kind_boosts: std::collections::HashMap<String, f64>,
}

impl Default for Weights {
    fn default() -> Self {
        Self {
            relevance: default_w_relevance(),
            recency: default_w_recency(),
            importance: default_w_importance(),
            kind_boosts: std::collections::HashMap::new(),
        }
    }
}

impl Weights {
    /// Score multiplier for a memory `kind`. A configured `kind_boosts` entry
    /// wins; otherwise built-in priors gently lift durable, high-signal kinds
    /// (profile/error_solution/preference) over plain session summaries. Unknown
    /// kinds are neutral (1.0).
    pub fn kind_multiplier(&self, kind: &str) -> f64 {
        if let Some(&m) = self.kind_boosts.get(kind) {
            return m;
        }
        match kind {
            "profile" => 1.4,
            "error_solution" => 1.3,
            "procedural" => 1.28,
            "preference" => 1.25,
            "architecture" | "learned_pattern" => 1.15,
            "project_config" => 1.1,
            _ => 1.0,
        }
    }
}

fn default_embed_provider() -> String {
    "auto".to_string()
}

/// Env wins when it is a recognized boolean. An unrecognized value stays off
/// so a typo cannot send memory text to a cloud embedder.
pub fn cloud_fallback_allowed(config_flag: bool, env_value: Option<&str>) -> bool {
    match env_value.map(str::trim).map(str::to_ascii_lowercase) {
        Some(value) if matches!(value.as_str(), "1" | "true" | "yes" | "on") => true,
        Some(value) if matches!(value.as_str(), "0" | "false" | "no" | "off") => false,
        Some(_) => false,
        None => config_flag,
    }
}
fn default_ollama_url() -> String {
    "http://localhost:11434".to_string()
}
fn default_half_life() -> f64 {
    30.0
}
fn default_w_relevance() -> f64 {
    0.5
}
fn default_w_recency() -> f64 {
    0.3
}
fn default_w_importance() -> f64 {
    0.2
}

fn default_mcp_transport() -> String {
    "stdio".to_string()
}

fn default_mcp_sse_port() -> u16 {
    37779
}

fn default_vertex_location() -> String {
    "us-central1".to_string()
}

impl Default for Config {
    fn default() -> Self {
        let provider = Provider::default();
        Self {
            settings_file: None,
            credentials_file: None,
            external_secrets: ExternalSecrets::default(),
            port: 37778,
            provider,
            model: provider.default_model().to_string(),
            compression: CompressionConfig::default(),
            vertex_project: None,
            vertex_location: default_vertex_location(),
            inject_limit: 5,
            working_set: crate::working_set::Config::default(),
            assertions: crate::assertions::Config::default(),
            max_observation_bytes: 2048,
            db_path: ironmem_dir().join("mem.db").to_string_lossy().to_string(),
            database_url: None,
            mcp_transport: default_mcp_transport(),
            mcp_sse_port: default_mcp_sse_port(),
            auth_token: None,
            mcp_capabilities: Vec::new(),
            mcp_namespaces: Vec::new(),
            mcp_gateway: None,
            embedding: EmbeddingConfig::default(),
            rerank: RerankConfig::default(),
            llm_retry: LlmRetryConfig::default(),
            temporal_trust: TemporalTrustConfig::default(),
            governance_router: GovernanceRouterConfig::default(),
            multi_hop: MultiHopConfig::default(),
            ranking: RankingLeversConfig::default(),
            agent_keys: Vec::new(),
            observer: ObserverConfig::default(),
            storage: StorageConfig::default(),
            auto_dream: AutoDreamConfig::default(),
            auto_compress: AutoCompressConfig::default(),
            scheduler: SchedulerConfig::default(),
            influence: InfluenceConfig::default(),
        }
    }
}

impl Config {
    fn apply_influence_runtime(&mut self) -> Result<()> {
        fn env_bool(name: &str) -> Result<Option<bool>> {
            let Ok(value) = std::env::var(name) else {
                return Ok(None);
            };
            match value.trim().to_ascii_lowercase().as_str() {
                "1" | "true" | "yes" | "on" => Ok(Some(true)),
                "0" | "false" | "no" | "off" => Ok(Some(false)),
                _ => anyhow::bail!("{name} must be a boolean"),
            }
        }
        if let Some(value) = env_bool("IRONMEM_INFLUENCE_ENABLED")? {
            self.influence.enabled = value;
        }
        if let Some(value) = env_bool("IRONMEM_INFLUENCE_REQUIRE_PURPOSE")? {
            self.influence.require_purpose = value;
        }
        if let Some(value) = env_bool("IRONMEM_INFLUENCE_RECORD_DENIALS")? {
            self.influence.record_denials = value;
        }
        if let Some(value) = env_bool("IRONMEM_INFLUENCE_FAIL_CLOSED")? {
            self.influence.fail_closed_on_policy_error = value;
        }
        if let Ok(mode) = std::env::var("IRONMEM_INFLUENCE_MODE") {
            self.influence.mode = match mode.trim().to_ascii_lowercase().as_str() {
                "advisory" => InfluenceMode::Advisory,
                "strict" => InfluenceMode::Strict,
                _ => anyhow::bail!("IRONMEM_INFLUENCE_MODE must be advisory or strict"),
            };
        }
        if self.influence.mode == InfluenceMode::Strict {
            self.influence.require_purpose = true;
            self.influence.require_trusted_attestation = true;
            self.influence.fail_closed_on_policy_error = true;
        }
        Ok(())
    }
    /// Whether iterative multi-hop retrieval is active. `IRONMEM_MULTI_HOP_ENABLED`
    /// (0/1/true/false/on/off) overrides the configured default at runtime.
    pub fn multi_hop_enabled(&self) -> bool {
        match std::env::var("IRONMEM_MULTI_HOP_ENABLED") {
            Ok(v) => matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ),
            Err(_) => self.multi_hop.enabled,
        }
    }

    pub fn effective_database_url(&self) -> String {
        std::env::var("DATABASE_URL")
            .ok()
            .or_else(|| self.database_url.clone())
            .unwrap_or_else(|| crate::db::sqlite_file_url(std::path::Path::new(&self.db_path)))
    }

    pub fn effective_mcp_transport(&self) -> String {
        std::env::var("IRONMEM_MCP_TRANSPORT").unwrap_or_else(|_| self.mcp_transport.clone())
    }

    /// `auto` may call OpenAI only when this is true and a key is present.
    pub fn embedding_cloud_fallback_enabled(&self) -> bool {
        let env = std::env::var("IRONMEM_EMBED_ALLOW_CLOUD").ok();
        cloud_fallback_allowed(self.embedding.allow_cloud_fallback, env.as_deref())
    }

    pub fn effective_llm_max_attempts(&self) -> u32 {
        std::env::var("IRONMEM_LLM_MAX_ATTEMPTS")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(self.llm_retry.max_attempts)
            .clamp(1, 10)
    }

    pub fn effective_llm_initial_backoff_ms(&self) -> u64 {
        std::env::var("IRONMEM_LLM_INITIAL_BACKOFF_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(self.llm_retry.initial_backoff_ms)
            .clamp(50, 30_000)
    }

    /// Get or generate the auth token for SSE. Persists to settings on first generation.
    #[allow(dead_code)]
    pub fn ensure_auth_token(&mut self) -> Result<String> {
        if let Some(ref token) = self.auth_token {
            return Ok(token.clone());
        }
        anyhow::ensure!(
            self.credentials_file.is_none(),
            "set auth_token in your credentials file before serving"
        );
        let token = uuid::Uuid::new_v4().to_string();
        self.auth_token = Some(token.clone());
        save(self)?;
        Ok(token)
    }
}

pub fn ironmem_dir() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| {
            // Fallback for environments where home dir detection fails
            #[cfg(windows)]
            {
                PathBuf::from(std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".to_string()))
            }
            #[cfg(not(windows))]
            {
                PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string()))
            }
        })
        .join(".ironmem")
}

pub fn settings_path() -> PathBuf {
    ironmem_dir().join("settings.json")
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ExternalSecrets {
    auth: bool,
    database: bool,
    neo4j: bool,
    agents: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CredentialValues {
    auth_token: Option<String>,
    database_url: Option<String>,
    neo4j_pass: Option<String>,
    #[serde(default)]
    agent_tokens: std::collections::BTreeMap<String, String>,
}

impl Config {
    fn load_credentials(&mut self, settings: &std::path::Path) -> Result<()> {
        let Some(file) = &self.credentials_file else {
            return Ok(());
        };
        let path = settings
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."))
            .join(file);
        let file = std::fs::File::open(path)?;
        let meta = file.metadata()?;
        anyhow::ensure!(
            meta.is_file() && meta.len() <= 1024 * 1024,
            "invalid credentials file"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            anyhow::ensure!(
                meta.permissions().mode() & 0o077 == 0,
                "credentials file must be private (chmod 600)"
            );
        }
        let mut values: CredentialValues = serde_json::from_reader(file)
            .map_err(|_| anyhow::anyhow!("invalid credentials JSON"))?;
        anyhow::ensure!(
            values.auth_token.is_some()
                || values.database_url.is_some()
                || values.neo4j_pass.is_some()
                || !values.agent_tokens.is_empty(),
            "empty credentials file"
        );
        let valid = |v: &str| !v.trim().is_empty() && !v.chars().any(char::is_control);
        if let Some(token) = values.auth_token {
            anyhow::ensure!(
                self.auth_token.is_none() && valid(&token),
                "invalid or conflicting auth_token"
            );
            self.auth_token = Some(token);
            self.external_secrets.auth = true;
        }
        if let Some(url) = values.database_url {
            anyhow::ensure!(
                self.database_url.is_none()
                    && valid(&url)
                    && (url.starts_with("postgres://") || url.starts_with("postgresql://")),
                "invalid or conflicting database_url"
            );
            self.database_url = Some(url);
            self.external_secrets.database = true;
        }
        if let Some(pass) = values.neo4j_pass {
            anyhow::ensure!(
                self.storage.neo4j_pass.is_empty() && valid(&pass),
                "invalid or conflicting neo4j_pass"
            );
            self.storage.neo4j_pass = pass;
            self.external_secrets.neo4j = true;
        }
        if !values.agent_tokens.is_empty() {
            let mut unique = std::collections::BTreeSet::new();
            for agent in &mut self.agent_keys {
                let token = values
                    .agent_tokens
                    .remove(&agent.agent_id)
                    .ok_or_else(|| anyhow::anyhow!("missing external agent token"))?;
                anyhow::ensure!(
                    agent.token.is_empty() && valid(&token) && unique.insert(token.clone()),
                    "invalid, duplicate or conflicting agent token"
                );
                agent.token = token;
            }
            anyhow::ensure!(
                values.agent_tokens.is_empty(),
                "unrecognized agent in credentials file"
            );
            self.external_secrets.agents = true;
        }
        anyhow::ensure!(
            self.agent_keys.iter().all(|a| valid(&a.token)),
            "missing agent token"
        );
        Ok(())
    }

    fn without_secrets(&self, redact_all: bool) -> Self {
        let mut clean = self.clone();
        if redact_all || self.external_secrets.auth {
            clean.auth_token = None;
        }
        if redact_all || self.external_secrets.database {
            clean.database_url = None;
        }
        if redact_all || self.external_secrets.neo4j {
            clean.storage.neo4j_pass.clear();
        }
        if redact_all || self.external_secrets.agents {
            for agent in &mut clean.agent_keys {
                agent.token.clear();
            }
        }
        clean
    }

    pub fn display_settings(&self) -> Result<String> {
        let mut clean = self.without_secrets(true);
        for url in [
            &mut clean.storage.qdrant_url,
            &mut clean.storage.neo4j_url,
            &mut clean.embedding.ollama_url,
        ] {
            if url.contains(['@', '?', '#']) {
                *url = "[redacted]".into();
            }
        }
        Ok(serde_json::to_string_pretty(&clean)?)
    }
}

pub fn load() -> Result<Config> {
    let path = settings_path();
    let mut config = if !path.exists() {
        let config = Config::default();
        save(&config)?;
        config
    } else {
        let raw = std::fs::read_to_string(&path)?;
        serde_json::from_str(&raw)?
    };
    config.load_credentials(&path)?;
    config.apply_influence_runtime()?;
    config.working_set.validate()?;
    Ok(config)
}

/// Explicit configuration never creates or reads the user's default settings.
pub fn load_from(path: &std::path::Path) -> Result<Config> {
    let mut config: Config = serde_json::from_slice(&std::fs::read(path)?)?;
    config.settings_file = Some(path.canonicalize()?);
    config.load_credentials(path)?;
    config.apply_influence_runtime()?;
    config.working_set.validate()?;
    Ok(config)
}

pub fn save(config: &Config) -> Result<()> {
    use std::io::Write;
    let path = config.settings_file.clone().unwrap_or_else(settings_path);
    let dir = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("settings path has no parent"))?;
    std::fs::create_dir_all(dir)?;
    let mut temporary = tempfile::NamedTempFile::new_in(dir)?;
    temporary
        .write_all(serde_json::to_string_pretty(&config.without_secrets(false))?.as_bytes())?;
    temporary.as_file().sync_all()?;
    temporary.persist(path)?;
    Ok(())
}

/// Opt-in physical format. Disabling writes never disables the chunked reader.
pub fn ccr_chunk_threshold() -> Result<Option<usize>> {
    let Some(value) = std::env::var_os("IRONMEM_CCR_CHUNK_THRESHOLD_BYTES") else {
        return Ok(None);
    };
    let threshold: usize = value
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("invalid CCR threshold encoding"))?
        .parse()?;
    anyhow::ensure!(
        (128 * 1024..=512 * 1024 * 1024).contains(&threshold),
        "CCR threshold must be between 128 KiB and 512 MiB"
    );
    Ok(Some(threshold))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"{
        "port": 37778,
        "model": "claude-sonnet-4-6",
        "inject_limit": 5,
        "max_observation_bytes": 2048,
        "db_path": "/tmp/mem.db"
    }"#;

    #[test]
    fn explicit_config_saves_only_to_selected_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, r#"{"port":39999}"#).unwrap();
        let mut cfg = load_from(&path).unwrap();
        cfg.port = 39998;
        save(&cfg).unwrap();
        assert_eq!(load_from(&path).unwrap().port, 39998);
        assert!(!std::fs::read_to_string(&path)
            .unwrap()
            .contains("settings_file"));
    }

    #[test]
    fn configured_database_paths_use_portable_sqlite_urls() {
        assert!(
            std::env::var_os("DATABASE_URL").is_none(),
            "isolated configuration test requires DATABASE_URL unset"
        );
        let mut cfg = Config {
            db_path: r"C:\Users\runner\memory.db".into(),
            ..Default::default()
        };
        assert_eq!(
            cfg.effective_database_url(),
            "sqlite:///C:/Users/runner/memory.db?mode=rwc"
        );
        cfg.db_path = "/tmp/memory.db".into();
        assert_eq!(
            cfg.effective_database_url(),
            "sqlite:///tmp/memory.db?mode=rwc"
        );
        cfg.database_url = Some("postgres://example.invalid/memory".into());
        assert_eq!(
            cfg.effective_database_url(),
            "postgres://example.invalid/memory"
        );
    }

    #[test]
    fn missing_embedding_key_yields_defaults() {
        let cfg: Config = serde_json::from_str(BASE).unwrap();
        assert_eq!(cfg.embedding.provider, "auto");
        assert!(!cfg.embedding.allow_cloud_fallback);
        assert_eq!(cfg.embedding.weights.relevance, 0.5);
        assert_eq!(cfg.embedding.weights.recency, 0.3);
        assert_eq!(cfg.embedding.weights.importance, 0.2);
        assert_eq!(cfg.embedding.recency_half_life_days, 30.0);
        assert_eq!(cfg.embedding.ollama_url, "http://localhost:11434");
    }

    #[test]
    fn missing_rerank_key_yields_defaults() {
        let cfg: Config = serde_json::from_str(BASE).unwrap();
        assert!(
            !cfg.rerank.enabled,
            "rerank is off unless explicitly enabled"
        );
        assert_eq!(cfg.rerank.pool, 50);
        // Empty default ⇒ rerank falls back to the compression model.
        assert!(
            cfg.rerank.model.is_empty(),
            "default rerank model defers to compression model"
        );
    }

    #[test]
    fn missing_retry_key_yields_defaults() {
        let cfg: Config = serde_json::from_str(BASE).unwrap();
        assert_eq!(cfg.llm_retry.max_attempts, 3);
        assert_eq!(cfg.llm_retry.initial_backoff_ms, 500);
        assert_eq!(cfg.effective_llm_max_attempts(), 3);
    }

    #[test]
    fn cloud_fallback_env_override_is_explicit() {
        assert!(!cloud_fallback_allowed(false, None));
        assert!(cloud_fallback_allowed(true, None));
        assert!(cloud_fallback_allowed(false, Some("1")));
        assert!(cloud_fallback_allowed(false, Some("true")));
        assert!(!cloud_fallback_allowed(true, Some("0")));
        assert!(!cloud_fallback_allowed(true, Some("false")));
        assert!(!cloud_fallback_allowed(true, Some("maybe")));
    }

    #[test]
    fn provider_none_round_trips() {
        let raw = BASE.replace(
            "\"db_path\": \"/tmp/mem.db\"",
            "\"db_path\": \"/tmp/mem.db\", \"embedding\": { \"provider\": \"none\" }",
        );
        let cfg: Config = serde_json::from_str(&raw).unwrap();
        assert_eq!(cfg.embedding.provider, "none");
        // Round-trip through JSON preserves the explicit provider.
        let back = serde_json::to_string(&cfg).unwrap();
        let cfg2: Config = serde_json::from_str(&back).unwrap();
        assert_eq!(cfg2.embedding.provider, "none");
    }

    #[test]
    fn compression_defaults_to_local_without_cloud_credentials() {
        let cfg: Config = serde_json::from_str(
            r#"{"port":37778,"provider":"vertex","model":"gemini-2.5-flash",
                "inject_limit":5,"max_observation_bytes":2048,"db_path":"/tmp/mem.db"}"#,
        )
        .unwrap();
        assert_eq!(cfg.compression.mode, CompressionMode::Local);
    }

    #[test]
    fn missing_sleep_cycle_keys_yield_defaults() {
        let cfg: Config = serde_json::from_str(BASE).unwrap();
        assert!(!cfg.auto_compress.enabled);
        assert_eq!(cfg.auto_compress.idle_minutes, 30);
        assert_eq!(cfg.auto_compress.min_observations, 50);
        assert_eq!(cfg.auto_compress.limit, 20);
        assert_eq!(cfg.auto_compress.provider_backoff_minutes, 30);
        assert_eq!(cfg.scheduler.sweep_interval_minutes, 15);
        assert_eq!(cfg.scheduler.dream_interval_hours, 24);
        assert_eq!(cfg.scheduler.launchd_label, "com.execlayer.ironmem.sleep");
    }

    #[test]
    fn influence_defaults_are_legacy_permissive() {
        let cfg: Config = serde_json::from_str(BASE).unwrap();
        assert!(!cfg.influence.enabled);
        assert_eq!(cfg.influence.mode, InfluenceMode::Advisory);
        assert!(!cfg.influence.require_purpose);
        assert!(cfg.influence.record_denials);
        assert_eq!(
            cfg.influence.contradiction_high_risk_mode,
            ContradictionHighRiskMode::Annotate
        );
    }

    #[test]
    fn strict_influence_implies_fail_closed_requirements() {
        let raw = BASE.replace(
            "\"db_path\": \"/tmp/mem.db\"",
            "\"db_path\": \"/tmp/mem.db\", \"influence\": { \"enabled\": true, \"mode\": \"strict\" }",
        );
        let mut cfg: Config = serde_json::from_str(&raw).unwrap();
        cfg.apply_influence_runtime().unwrap();
        assert!(cfg.influence.require_purpose);
        assert!(cfg.influence.require_trusted_attestation);
        assert!(cfg.influence.fail_closed_on_policy_error);
    }
}

#[cfg(test)]
mod credential_tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    #[test]
    fn external_credentials_rotate_without_leaking_into_saved_or_displayed_settings() -> Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let mut file = tempfile::NamedTempFile::new_in(tmp.path())?;
        let settings = tmp.path().join("settings.json");
        let secret = file
            .path()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let base = json!({"credentials_file":secret, "agent_keys":[{"agent_id":"a","token":"","namespaces":["work"]}]});
        std::fs::write(&settings, base.to_string())?;
        let mut values = json!({"auth_token":"private-mcp","agent_tokens":{"a":"private-agent"},"neo4j_pass":"private-graph","database_url":"postgres://private-db/memory"});
        file.write_all(values.to_string().as_bytes())?;
        let cfg = load_from(&settings)?;
        assert_eq!(cfg.auth_token.as_deref(), Some("private-mcp"));
        assert_eq!(cfg.storage.neo4j_pass, "private-graph");
        assert_eq!(cfg.agent_keys[0].token, "private-agent");
        assert_eq!(cfg.agent_keys[0].namespaces, ["work"]);
        assert_eq!(
            cfg.database_url.as_deref(),
            Some("postgres://private-db/memory")
        );
        assert!(!cfg.display_settings()?.contains("private-"));
        save(&cfg)?;
        assert!(!std::fs::read_to_string(&settings)?.contains("private-"));
        values["auth_token"] = json!("rotated");
        std::fs::write(file.path(), values.to_string())?;
        assert_eq!(load_from(&settings)?.auth_token.as_deref(), Some("rotated"));
        for bad in [
            json!({"auth_token":" "}),
            json!({"agent_tokens":{"b":"other"}}),
            json!({"unknown":"private-invalid"}),
            json!({}),
        ] {
            std::fs::write(file.path(), bad.to_string())?;
            assert!(!load_from(&settings)
                .unwrap_err()
                .to_string()
                .contains("private-invalid"));
        }
        std::fs::write(file.path(), values.to_string())?;
        let mut conflict = base.clone();
        conflict["auth_token"] = json!("conflicting");
        std::fs::write(&settings, conflict.to_string())?;
        assert!(load_from(&settings).is_err());
        std::fs::write(&settings, json!({"credentials_file":secret}).to_string())?;
        std::fs::write(
            file.path(),
            json!({"neo4j_pass":"private-graph"}).to_string(),
        )?;
        assert!(load_from(&settings)?.ensure_auth_token().is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(file.path(), std::fs::Permissions::from_mode(0o644))?;
            assert!(load_from(&settings).is_err());
        }
        drop(file);
        assert!(load_from(&settings).is_err());
        Ok(())
    }
}
