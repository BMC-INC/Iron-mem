use axum::{
    extract::{Path, Query, Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Json, Response},
    routing::{delete, get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use crate::embedder::Embedder;
use crate::vectorstore::{self, VectorStore};
use crate::{compress, config::Config, db, retrieval};

#[derive(Clone)]
pub struct AppState {
    pub db: db::Database,
    pub config: Config,
    pub embedder: Option<Arc<dyn Embedder>>,
    pub store: Arc<dyn VectorStore>,
}

impl AppState {
    /// Hybrid (keyword + semantic) search using this server's embedder + store.
    #[allow(dead_code)]
    async fn hybrid(&self, project: Option<&str>, query: &str, limit: i64) -> Vec<db::Memory> {
        self.hybrid_in_namespace(crate::governance::DEFAULT_NAMESPACE, project, query, limit)
            .await
    }

    async fn hybrid_in_namespace(
        &self,
        namespace: &str,
        project: Option<&str>,
        query: &str,
        limit: i64,
    ) -> Vec<db::Memory> {
        retrieval::hybrid_search_in_namespace(
            &self.db,
            self.embedder.as_deref(),
            self.store.as_ref(),
            namespace,
            project,
            query,
            limit as usize,
        )
        .await
        .unwrap_or_default()
    }
}

pub fn router(state: AppState) -> Router {
    // Install retrieval tuning once from config (B temporal-fusion weight, #5
    // temporal-trust, #1 governance router). Env vars override settings.json so a
    // weight can be A/B-tuned at deploy time without editing config or rebuilding.
    let env_f64 = |key: &str, fallback: f64| {
        std::env::var(key)
            .ok()
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(fallback)
    };
    let env_usize = |key: &str, fallback: usize| {
        std::env::var(key)
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(fallback)
    };
    let retrieval_tuning = crate::retrieval::RetrievalTuning {
        temporal_fusion_weight: state.config.temporal_trust.temporal_event_fusion_weight,
        trust_weight: env_f64(
            "IRONMEM_TEMPORAL_TRUST_WEIGHT",
            state.config.temporal_trust.weight,
        ),
        trust_halflife_days: state.config.temporal_trust.recency_halflife_days,
        trust_ref_saturation: state.config.temporal_trust.ref_saturation,
        tier_weight: env_f64(
            "IRONMEM_GOVERNANCE_ROUTER_WEIGHT",
            state.config.governance_router.weight,
        ),
        chunk_fusion_weight: env_usize(
            "IRONMEM_CHUNK_FUSION_WEIGHT",
            state.config.ranking.chunk_fusion_weight,
        ),
        graph_chain_depth: env_usize(
            "IRONMEM_GRAPH_CHAIN_DEPTH",
            state.config.ranking.graph_chain_depth,
        ),
        stale_demotion_weight: env_f64(
            "IRONMEM_STALE_DEMOTION_WEIGHT",
            state.config.ranking.stale_demotion_weight,
        ),
        activation_weight: env_f64(
            "IRONMEM_ACTIVATION_WEIGHT",
            state.config.ranking.activation_weight,
        ),
        activation_halflife_days: state.config.ranking.activation_halflife_days,
        abstention_min_overlap: env_f64(
            "IRONMEM_ABSTENTION_MIN_OVERLAP",
            state.config.ranking.abstention_min_overlap,
        ),
        tier_early_exit: std::env::var("IRONMEM_TIER_EARLY_EXIT")
            .map(|v| v.trim() == "1" || v.trim().eq_ignore_ascii_case("true"))
            .unwrap_or(state.config.ranking.tier_early_exit),
    };
    // Log the resolved weights so a run can be audited for which retrieval levers
    // were actually live (env override vs settings default) — no more silent config.
    tracing::info!(
        "retrieval tuning: tier_weight={} trust_weight={} temporal_fusion_weight={} \
         chunk_fusion_weight={} graph_chain_depth={} stale_demotion_weight={} \
         activation_weight={} abstention_min_overlap={}",
        retrieval_tuning.tier_weight,
        retrieval_tuning.trust_weight,
        retrieval_tuning.temporal_fusion_weight,
        retrieval_tuning.chunk_fusion_weight,
        retrieval_tuning.graph_chain_depth,
        retrieval_tuning.stale_demotion_weight,
        retrieval_tuning.activation_weight,
        retrieval_tuning.abstention_min_overlap,
    );
    crate::retrieval::set_retrieval_tuning(retrieval_tuning);
    let agent_keys = state.config.agent_keys.clone();
    let router = Router::new()
        .route("/session/start", post(session_start))
        .route("/session/end", post(session_end))
        .route("/event", post(record_event))
        .route("/compress", post(compress_session))
        .route("/context", get(get_context))
        .route("/context/evaluate", post(evaluate_context))
        .route("/skim", get(get_skim))
        .route("/status", get(get_status))
        .route("/retrieve_original", post(retrieve_original))
        .route("/remember", post(remember))
        .route("/assertions", post(assertion_request))
        .route("/diagnostics", post(diagnostic_request))
        .route("/profile", get(get_profile))
        .route("/refresh_profile", post(refresh_profile))
        .route("/corrections", get(list_corrections))
        .route("/graph", get(memory_graph))
        .route(
            "/graph/{id}",
            post(update_graph_edge).delete(delete_graph_edge),
        )
        .route("/feedback", post(record_feedback))
        .route("/reflect", post(run_reflection))
        .route("/dream", post(run_dream))
        .route("/synthesize", post(run_synthesis))
        .route("/code/relink", post(code_relink))
        .route("/snapshots", get(list_snapshots).post(create_snapshot))
        .route("/snapshots/{id}/restore", post(restore_snapshot))
        .route("/compliance/report", get(get_compliance_report))
        .route("/memory/{id}/lineage", get(get_memory_lineage))
        .route(
            "/memory/{id}/influence",
            get(get_memory_influence).put(put_memory_influence),
        )
        .route(
            "/memory/{id}/influence-events",
            get(get_memory_influence_events),
        )
        .route("/contradictions", post(create_contradiction))
        .route(
            "/contradictions/{id}",
            get(get_contradiction).put(update_contradiction),
        )
        .route(
            "/sync/events",
            get(export_sync_events).post(publish_sync_event),
        )
        // Web UI routes
        .route("/ui", get(web_ui))
        .route("/api/projects", get(api_list_projects))
        .route("/api/graph/window", get(api_graph_window))
        .route("/api/memories", get(api_list_memories))
        .route("/api/memories/{id}/evidence", get(api_memory_evidence))
        .route(
            "/api/memories/{id}/influence/simulate",
            post(api_simulate_memory_influence),
        )
        .route("/api/memories/{id}", delete(api_delete_memory))
        .route("/api/sessions", get(api_list_sessions))
        .with_state(Arc::new(state));

    // Per-agent access control: with agent keys configured, every request must
    // present a listed bearer token; the resolved identity is enforced against
    // its namespace allowlist (query param here, request bodies in handlers)
    // and made available to handlers for writer attribution.
    if agent_keys.is_empty() {
        router
    } else {
        let keys = Arc::new(agent_keys);
        router.route_layer(middleware::from_fn(move |request, next| {
            let keys = keys.clone();
            async move { require_agent_key(keys, request, next).await }
        }))
    }
}

/// Identity resolved from an agent API key, injected as a request extension.
#[derive(Clone, Debug)]
pub struct AgentIdentity {
    pub agent_id: String,
    /// Normalized namespace allowlist; empty = all namespaces.
    pub namespaces: Vec<String>,
    /// Administrative capabilities remain distinct from namespace access.
    pub capabilities: Vec<String>,
}

impl AgentIdentity {
    pub fn allows(&self, namespace: &str) -> bool {
        let namespace = crate::governance::normalize_namespace(namespace);
        self.namespaces.is_empty() || self.namespaces.contains(&namespace)
    }
}

async fn require_agent_key(
    keys: Arc<Vec<crate::config::AgentKeyConfig>>,
    mut request: Request,
    next: Next,
) -> Response {
    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let Some(key) = token.and_then(|t| keys.iter().find(|k| k.token == t)) else {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            "Missing or unknown agent key",
        )
            .into_response();
    };
    let identity = AgentIdentity {
        agent_id: key.agent_id.clone(),
        namespaces: key
            .namespaces
            .iter()
            .map(|n| crate::governance::normalize_namespace(n))
            .collect(),
        capabilities: key
            .capabilities
            .iter()
            .map(|capability| capability.trim().to_ascii_lowercase())
            .collect(),
    };
    // Generic guard for namespace-scoped GET endpoints (?namespace=...).
    // Handlers that take a namespace in the body enforce the same allowlist
    // themselves via the injected identity.
    if let Some(ns) = request
        .uri()
        .query()
        .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("namespace=")))
    {
        if !identity.allows(ns) {
            tracing::warn!(
                "agent {} denied namespace {} on {}",
                identity.agent_id,
                ns,
                request.uri().path()
            );
            return (
                StatusCode::FORBIDDEN,
                format!(
                    "agent '{}' may not access namespace '{ns}'",
                    identity.agent_id
                ),
            )
                .into_response();
        }
    }
    request.extensions_mut().insert(identity);
    next.run(request).await
}

// POST /session/start
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionStartRequest {
    pub project: String,
}

#[derive(Serialize)]
pub struct SessionStartResponse {
    pub session_id: String,
}

async fn session_start(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SessionStartRequest>,
) -> Result<Json<SessionStartResponse>, (StatusCode, String)> {
    let session_id = db::create_session(&state.db, &body.project)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    tracing::info!("Session started: {} project={}", session_id, body.project);
    Ok(Json(SessionStartResponse { session_id }))
}

// POST /session/end
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionEndRequest {
    pub session_id: String,
}

#[derive(Serialize)]
pub struct SessionEndResponse {
    pub ok: bool,
    pub memory_id: Option<i64>,
    pub skipped: bool,
    pub reason: Option<String>,
}

async fn session_end(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SessionEndRequest>,
) -> Result<Json<SessionEndResponse>, (StatusCode, String)> {
    db::end_session(&state.db, &body.session_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    // Check if there are any observations worth compressing
    let count = db::observation_count_for_session(&state.db, &body.session_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if count == 0 {
        tracing::info!(
            "Session {} ended with no observations, skipping compression",
            body.session_id
        );
        return Ok(Json(SessionEndResponse {
            ok: true,
            memory_id: None,
            skipped: true,
            reason: Some("No tool calls recorded".to_string()),
        }));
    }

    // Trigger compression
    let memory_id = run_compression(&state, &body.session_id).await;

    match memory_id {
        Ok(id) => Ok(Json(SessionEndResponse {
            ok: true,
            memory_id: Some(id),
            skipped: false,
            reason: None,
        })),
        Err(e) => {
            tracing::warn!("Compression failed for session {}: {}", body.session_id, e);
            Ok(Json(SessionEndResponse {
                ok: false,
                memory_id: None,
                skipped: true,
                reason: Some(format!("Compression failed: {}", e)),
            }))
        }
    }
}

// POST /event
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRequest {
    pub session_id: String,
    pub project: String,
    pub tool: String,
    pub input: Option<String>,
    pub output: Option<String>,
}

#[derive(Serialize)]
pub struct EventResponse {
    pub id: i64,
}

async fn record_event(
    State(state): State<Arc<AppState>>,
    Json(body): Json<EventRequest>,
) -> Result<Json<EventResponse>, (StatusCode, String)> {
    let id = db::insert_observation(
        &state.db,
        &body.session_id,
        &body.project,
        &body.tool,
        body.input.as_deref(),
        body.output.as_deref(),
        state.config.max_observation_bytes,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(EventResponse { id }))
}

// POST /retrieve_original  (CCR: pull back the verbatim original)
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetrieveOriginalRequest {
    pub observation_id: Option<i64>,
    pub memory_id: Option<i64>,
    pub hash: Option<String>,
    pub chunk_id: Option<String>,
    pub namespace: Option<String>,
    pub purpose: Option<crate::purpose::RecallPurpose>,
}

#[derive(Serialize)]
pub struct RetrieveOriginalResponse {
    pub hash: Option<String>,
    pub bytes: usize,
    pub original: String,
    pub chunk_id: Option<String>,
    pub memory_id: Option<i64>,
    pub source_start: Option<i64>,
    pub source_end: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub influence_decisions: Vec<crate::egress::InfluenceDecision>,
}

async fn retrieve_original(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Json(body): Json<RetrieveOriginalRequest>,
) -> Result<Json<RetrieveOriginalResponse>, (StatusCode, String)> {
    let namespace = crate::governance::normalize_namespace(
        body.namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    let ids = db::memory_ids_for_original_reference(
        &state.db,
        body.observation_id,
        body.memory_id,
        body.hash.as_deref(),
        body.chunk_id.as_deref(),
    )
    .await
    .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let memories = db::memories_by_ids_in_namespace(&state.db, &ids, &namespace)
        .await
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    if state.config.influence.enabled && memories.is_empty() {
        return Err((
            StatusCode::FORBIDDEN,
            "original_source_not_bound_to_authorized_memory".to_string(),
        ));
    }
    let project = memories
        .first()
        .map(|memory| memory.project.clone())
        .unwrap_or_else(|| "*".to_string());
    let channel = match &agent {
        Some(axum::Extension(identity)) => crate::egress::PurposeChannel::Remote {
            authenticated_agent: Some(identity.agent_id.clone()),
        },
        None => crate::egress::PurposeChannel::LocalOperator("ironmem:rest-local".into()),
    };
    let gate = crate::egress::gate_memories_with_query(
        &state.db,
        memories,
        &namespace,
        &project,
        body.purpose.as_ref(),
        channel,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: true,
            denial_diagnostics: agent.is_none(),
        },
        &state.config.influence,
        None,
    )
    .await
    .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;
    if state.config.influence.enabled
        && gate.authorized.is_empty()
        && gate.advisory.is_empty()
        && gate.source_required.is_empty()
    {
        return Err((StatusCode::FORBIDDEN, "memory_influence_denied".to_string()));
    }
    let expanded = crate::expansion::retrieve_original(
        &state.db,
        body.observation_id,
        body.memory_id,
        body.hash.as_deref(),
        body.chunk_id.as_deref(),
    )
    .await
    .map_err(|e| (StatusCode::NOT_FOUND, e.to_string()))?;

    crate::access::delivered_expansion(&state.db, &expanded, &gate).await;
    Ok(Json(RetrieveOriginalResponse {
        hash: expanded.hash,
        bytes: expanded.bytes,
        original: expanded.original,
        chunk_id: expanded.chunk_id,
        memory_id: expanded.memory_id,
        source_start: expanded.source_start,
        source_end: expanded.source_end,
        influence_decisions: gate.decisions,
    }))
}

// POST /remember  (Supermemory: store an explicit typed/scoped memory)
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RememberRequest {
    pub project: String,
    pub text: String,
    pub scope: Option<String>,
    pub kind: Option<String>,
    pub tags: Option<String>,
    pub namespace: Option<String>,
    pub source_type: Option<String>,
    pub trust_tier: Option<String>,
    pub writer_identity: Option<String>,
    pub classification: Option<String>,
    pub consent_state: Option<String>,
    pub residency: Option<String>,
    pub retention_policy_id: Option<String>,
    pub expires_at: Option<i64>,
    pub legal_hold: Option<bool>,
    pub source_ref: Option<String>,
}

#[derive(Serialize)]
pub struct RememberResponse {
    pub memory_id: i64,
    pub namespace: String,
    pub scope: String,
    pub kind: String,
}

async fn remember(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Json(body): Json<RememberRequest>,
) -> Result<Json<RememberResponse>, (StatusCode, String)> {
    if body.text.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "'text' must not be empty".to_string(),
        ));
    }
    // Agent-keyed callers: the body namespace must be on the agent's
    // allowlist, and the write is attributed to the agent — the caller cannot
    // spoof writer_identity when agent keys are enforced.
    let requested_namespace = body
        .namespace
        .as_deref()
        .unwrap_or(crate::governance::DEFAULT_NAMESPACE);
    let agent_writer = match &agent {
        Some(axum::Extension(identity)) => {
            if !identity.allows(requested_namespace) {
                return Err((
                    StatusCode::FORBIDDEN,
                    format!(
                        "agent '{}' may not write namespace '{requested_namespace}'",
                        identity.agent_id
                    ),
                ));
            }
            Some(format!("agent:{}", identity.agent_id))
        }
        None => None,
    };
    let scope = body.scope.as_deref().unwrap_or("project");
    let kind = body.kind.as_deref().unwrap_or("preference");
    let invalid = |e: anyhow::Error| (StatusCode::BAD_REQUEST, e.to_string());
    let governance = crate::governance::MemoryGovernance {
        namespace: crate::governance::normalize_namespace(requested_namespace),
        source_type: crate::governance::parse_source_type(
            body.source_type.as_deref().unwrap_or("user_input"),
        )
        .map_err(invalid)?,
        trust_tier: crate::governance::parse_trust_tier(
            body.trust_tier.as_deref().unwrap_or("high"),
        )
        .map_err(invalid)?,
        writer_identity: agent_writer.or_else(|| {
            body.writer_identity
                .as_deref()
                .map(str::to_string)
                .or_else(|| Some("ironmem:rest".to_string()))
        }),
        source_ref: body.source_ref.clone(),
        parent_memory_id: None,
        classification: crate::governance::parse_classification(
            body.classification.as_deref().unwrap_or("internal"),
        )
        .map_err(invalid)?,
        consent_state: body
            .consent_state
            .as_deref()
            .map(crate::governance::parse_consent_state)
            .transpose()
            .map_err(invalid)?
            .flatten(),
        residency: body.residency.clone(),
        retention_policy_id: body.retention_policy_id.clone(),
        expires_at: body.expires_at,
        legal_hold: body.legal_hold.unwrap_or(false),
    };
    governance.validate().map_err(invalid)?;
    crate::db::validate_memory_labels(scope, kind).map_err(invalid)?;
    let namespace = crate::governance::normalize_namespace(&governance.namespace);

    let memory_id = compress::remember_with_governance(
        &state.db,
        state.embedder.as_deref(),
        state.store.as_ref(),
        &body.project,
        scope,
        kind,
        &body.text,
        body.tags.as_deref(),
        governance,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(RememberResponse {
        memory_id,
        namespace,
        scope: db::clamp_scope(scope).to_string(),
        kind: db::clamp_kind(kind).to_string(),
    }))
}

// GET /profile  +  POST /refresh_profile  (Supermemory user profile)
#[derive(Serialize)]
pub struct ProfileResponse {
    pub profile: Option<db::Memory>,
}

async fn get_profile(
    State(state): State<Arc<AppState>>,
) -> Result<Json<ProfileResponse>, (StatusCode, String)> {
    let profile = db::get_profile_memory(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ProfileResponse { profile }))
}

#[derive(Serialize)]
pub struct RefreshProfileResponse {
    pub regenerated: bool,
    pub profile: Option<db::Memory>,
}

async fn refresh_profile(
    State(state): State<Arc<AppState>>,
) -> Result<Json<RefreshProfileResponse>, (StatusCode, String)> {
    let id = crate::profile::regenerate(
        &state.db,
        state.embedder.as_deref(),
        state.store.as_ref(),
        Some(&state.config),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let profile = db::get_profile_memory(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(RefreshProfileResponse {
        regenerated: id.is_some(),
        profile,
    }))
}

// Reject invalid request sizes before converting them to usize or passing
// them to SQL, where a negative LIMIT can mean an unbounded result set.
pub(crate) const MAX_REQUEST_ROWS: u64 = 10_000;

fn request_size<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: TryFrom<u64>,
{
    Option::<u64>::deserialize(deserializer)?
        .map(|value| {
            if !(1..=MAX_REQUEST_ROWS).contains(&value) {
                return Err(serde::de::Error::custom("request size must be 1..=10000"));
            }
            T::try_from(value).map_err(|_| serde::de::Error::custom("invalid request size"))
        })
        .transpose()
}

// GET /corrections?project=&limit=  (mined error_solution memories)
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CorrectionsQuery {
    pub project: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
}

#[derive(Serialize)]
pub struct CorrectionsResponse {
    pub corrections: Vec<db::Memory>,
}

async fn list_corrections(
    State(state): State<Arc<AppState>>,
    Query(params): Query<CorrectionsQuery>,
) -> Result<Json<CorrectionsResponse>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(10);
    let corrections = db::get_memories_by_kind(
        &state.db,
        params.project.as_deref(),
        "error_solution",
        limit,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(CorrectionsResponse { corrections }))
}

// GET /graph?entity=&project=&history=&at=&limit=  (temporal memory graph)
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphQuery {
    pub entity: String,
    pub project: Option<String>,
    pub history: Option<bool>,
    pub at: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<usize>,
}

#[derive(Serialize)]
pub struct GraphResponse {
    pub entity: String,
    pub project: Option<String>,
    pub include_superseded: bool,
    pub at: Option<String>,
    pub edges: Vec<db::MemoryEdge>,
}

async fn memory_graph(
    State(state): State<Arc<AppState>>,
    Query(params): Query<GraphQuery>,
) -> Result<Json<GraphResponse>, (StatusCode, String)> {
    if params.entity.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "'entity' must not be empty".to_string(),
        ));
    }
    let include_superseded = params.history.unwrap_or(false);
    if let Some(at) = &params.at {
        if !crate::provider::is_valid_memory_date(at) {
            return Err((
                StatusCode::BAD_REQUEST,
                "'at' must be a valid YYYY-MM-DD date".to_string(),
            ));
        }
    }
    let edges = db::memory_edges_for_entity_at(
        &state.db,
        params.project.as_deref(),
        &params.entity,
        include_superseded,
        params.at.as_deref(),
        params.limit.unwrap_or(20).max(1),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(GraphResponse {
        entity: params.entity,
        project: params.project,
        include_superseded,
        at: params.at,
        edges,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphEdgeUpdateRequest {
    pub source: String,
    pub relation: String,
    pub target: String,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
    pub confidence: Option<f64>,
}

async fn update_graph_edge(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
    Json(body): Json<GraphEdgeUpdateRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    for value in [body.valid_from.as_deref(), body.valid_until.as_deref()]
        .into_iter()
        .flatten()
    {
        if !crate::provider::is_valid_memory_date(value) {
            return Err((
                StatusCode::BAD_REQUEST,
                "valid_from/valid_until must be YYYY-MM-DD".to_string(),
            ));
        }
    }
    let updated = db::curate_memory_edge_update(
        &state.db,
        id,
        &body.source,
        &body.relation,
        &body.target,
        body.valid_from.as_deref(),
        body.valid_until.as_deref(),
        body.confidence.unwrap_or(1.0),
    )
    .await
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(serde_json::json!({ "updated": updated })))
}

async fn delete_graph_edge(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let deleted = db::curate_memory_edge_delete(&state.db, id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedbackRequest {
    pub memory_id: i64,
    pub project: String,
    pub signal: String,
    pub weight: Option<f64>,
    pub detail: Option<String>,
}

async fn record_feedback(
    State(state): State<Arc<AppState>>,
    Json(body): Json<FeedbackRequest>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if body.weight.is_some_and(|x| !(-2.0..=2.0).contains(&x)) {
        return Err((
            StatusCode::BAD_REQUEST,
            "weight must be between -2 and 2".into(),
        ));
    }
    let id = db::record_memory_feedback(
        &state.db,
        body.memory_id,
        &body.project,
        &body.signal,
        body.weight.unwrap_or(1.0),
        body.detail.as_deref(),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "id": id })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReflectionRequest {
    pub project: Option<String>,
    pub dry_run: Option<bool>,
    pub apply: Option<bool>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
    /// Synthesis only: cap on the number of entity-groups the LLM is run over
    /// (bounds cost). Ignored by /reflect and /dream.
    #[serde(default, deserialize_with = "request_size")]
    pub max_groups: Option<usize>,
}

async fn run_reflection(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ReflectionRequest>,
) -> Result<Json<crate::reflection::ReflectionReport>, (StatusCode, String)> {
    let report = crate::reflection::run(
        &state.db,
        state.embedder.as_deref(),
        state.store.as_ref(),
        body.project.as_deref(),
        body.dry_run.unwrap_or(true),
        body.apply.unwrap_or(false),
        body.limit.unwrap_or(200),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(report))
}

async fn run_dream(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ReflectionRequest>,
) -> Result<Json<crate::reflection::ReflectionReport>, (StatusCode, String)> {
    let report = crate::reflection::run(
        &state.db,
        state.embedder.as_deref(),
        state.store.as_ref(),
        body.project.as_deref(),
        body.dry_run.unwrap_or(true),
        body.apply.unwrap_or(false),
        body.limit.unwrap_or(200),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(report))
}

/// Track B transitive synthesis: derive new multi-hop facts from existing facts
/// (additive) and reinforce their sources (which feeds the #5 trust signal).
async fn run_synthesis(
    State(state): State<Arc<AppState>>,
    Json(body): Json<ReflectionRequest>,
) -> Result<Json<crate::reflection::SynthesisReport>, (StatusCode, String)> {
    let report = crate::reflection::synthesize(
        &state.db,
        state.embedder.as_deref(),
        state.store.as_ref(),
        &state.config,
        body.project.as_deref(),
        body.apply.unwrap_or(false),
        body.limit.unwrap_or(2000),
        body.max_groups.unwrap_or(400),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(report))
}

async fn code_relink() -> (StatusCode, &'static str) {
    // Filesystem maintenance is available only to the direct local CLI. A
    // loopback HTTP caller or agent namespace grant does not authorize paths.
    (
        StatusCode::FORBIDDEN,
        "Filesystem code relinking is CLI-only; run ironmem code-relink locally",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotCreateRequest {
    pub label: Option<String>,
    pub project: Option<String>,
}

async fn create_snapshot(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SnapshotCreateRequest>,
) -> Result<Json<db::BrainSnapshot>, (StatusCode, String)> {
    let snap = crate::snapshot::create(&state.db, body.label.as_deref(), body.project.as_deref())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(snap))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotListQuery {
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
}

async fn list_snapshots(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SnapshotListQuery>,
) -> Result<Json<Vec<db::BrainSnapshot>>, (StatusCode, String)> {
    let snaps = db::list_brain_snapshots(&state.db, params.limit.unwrap_or(20))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(snaps))
}

/// EU AI Act Art. 12/13 compliance report: hash-chain verification per
/// namespace, governance inventory, snapshot versions.
async fn get_compliance_report(
    State(state): State<Arc<AppState>>,
) -> Result<Json<crate::compliance::ComplianceReport>, (StatusCode, String)> {
    let report = crate::compliance::generate(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(report))
}

/// Memory→action lineage: governance provenance + ledger trail + every
/// injection of this memory into an agent context.
async fn get_memory_lineage(
    State(state): State<Arc<AppState>>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Result<Json<crate::compliance::MemoryLineage>, (StatusCode, String)> {
    let lineage = crate::compliance::memory_lineage(&state.db, id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(lineage))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfluencePolicyQuery {
    pub namespace: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutInfluencePolicyRequest {
    pub namespace: Option<String>,
    pub expected_version: u64,
    pub reason: String,
    pub request_id: Option<String>,
    pub state: Option<crate::influence::InfluenceState>,
    pub allowed_task_types: Option<Vec<String>>,
    pub denied_task_types: Option<Vec<String>>,
    pub maximum_action_risk: Option<crate::influence::ActionRisk>,
    pub requires_original_source: Option<bool>,
    pub requires_human_confirmation: Option<bool>,
    pub maximum_derivation_depth: Option<u32>,
    #[serde(default)]
    pub clear_maximum_derivation_depth: bool,
}

type InfluenceHttpError = (StatusCode, Json<serde_json::Value>);

fn rest_policy_principal(
    agent: Option<axum::Extension<AgentIdentity>>,
) -> crate::influence::PolicyPrincipal {
    match agent {
        Some(axum::Extension(identity)) => crate::influence::PolicyPrincipal::configured(
            format!("agent:{}", identity.agent_id),
            "authenticated_agent",
            identity.namespaces,
            identity.capabilities,
        ),
        None => crate::influence::PolicyPrincipal::local_operator("ironmem:rest-local"),
    }
}

async fn diagnostic_request(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Json(request): Json<crate::diagnostics::Request>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    crate::diagnostics::handle(
        &state.db,
        &state.config,
        &rest_policy_principal(agent),
        request,
    )
    .await
    .map(Json)
    .map_err(|error| {
        let status = if crate::influence::policy_error(&error).is_some() {
            StatusCode::FORBIDDEN
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, error.to_string())
    })
}

async fn assertion_request(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Json(request): Json<crate::assertions::Request>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    crate::assertions::handle(
        &state.db,
        &state.config,
        &rest_policy_principal(agent),
        request,
    )
    .await
    .map(Json)
    .map_err(|error| {
        let message = error.to_string();
        let status = if crate::influence::policy_error(&error).is_some() {
            StatusCode::FORBIDDEN
        } else if message.contains("version conflict") {
            StatusCode::CONFLICT
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, message)
    })
}

fn influence_http_error(error: anyhow::Error) -> InfluenceHttpError {
    if let Some(policy_error) = crate::influence::policy_error(&error) {
        let status = match policy_error {
            crate::influence::PolicyError::MemoryNotFound { .. }
            | crate::influence::PolicyError::ContradictionNotFound { .. } => StatusCode::NOT_FOUND,
            crate::influence::PolicyError::NamespaceDenied { .. }
            | crate::influence::PolicyError::CapabilityRequired { .. } => StatusCode::FORBIDDEN,
            crate::influence::PolicyError::VersionConflict { .. } => StatusCode::CONFLICT,
            crate::influence::PolicyError::InvalidPolicy(_)
            | crate::influence::PolicyError::NoChange => StatusCode::BAD_REQUEST,
        };
        return (
            status,
            Json(serde_json::json!({
                "error": {
                    "code": policy_error.code(),
                    "message": policy_error.to_string(),
                    "current_version": policy_error.current_version(),
                }
            })),
        );
    }
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(serde_json::json!({
            "error": {
                "code": "influence_policy_storage_error",
                "message": error.to_string(),
            }
        })),
    )
}

async fn get_memory_influence(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Path(id): Path<i64>,
    Query(query): Query<InfluencePolicyQuery>,
) -> Result<Json<crate::influence::MemoryInfluencePolicyRecord>, InfluenceHttpError> {
    let namespace = crate::governance::normalize_namespace(
        query
            .namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    crate::influence::get_memory_policy(&state.db, &rest_policy_principal(agent), id, &namespace)
        .await
        .map(Json)
        .map_err(influence_http_error)
}

async fn put_memory_influence(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Path(id): Path<i64>,
    Json(body): Json<PutInfluencePolicyRequest>,
) -> Result<Json<crate::influence::MemoryInfluencePolicyRecord>, InfluenceHttpError> {
    if body.clear_maximum_derivation_depth && body.maximum_derivation_depth.is_some() {
        return Err(influence_http_error(anyhow::Error::new(
            crate::influence::PolicyError::InvalidPolicy(
                "maximum_derivation_depth and clear_maximum_derivation_depth are mutually exclusive"
                    .to_string(),
            ),
        )));
    }
    let namespace = crate::governance::normalize_namespace(
        body.namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    let maximum_derivation_depth = if body.clear_maximum_derivation_depth {
        Some(None)
    } else {
        body.maximum_derivation_depth.map(Some)
    };
    let request = crate::influence::PolicyMutationRequest {
        expected_version: body.expected_version,
        patch: crate::influence::MemoryInfluencePolicyPatch {
            state: body.state,
            allowed_task_types: body.allowed_task_types,
            denied_task_types: body.denied_task_types,
            maximum_action_risk: body.maximum_action_risk,
            requires_original_source: body.requires_original_source,
            requires_human_confirmation: body.requires_human_confirmation,
            maximum_derivation_depth,
        },
        reason: body.reason,
        request_id: body
            .request_id
            .unwrap_or_else(|| format!("rest-policy-{}", uuid::Uuid::new_v4())),
    };
    crate::influence::update_memory_policy(
        &state.db,
        &rest_policy_principal(agent),
        id,
        &namespace,
        &request,
    )
    .await
    .map(Json)
    .map_err(influence_http_error)
}

async fn get_memory_influence_events(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    axum::extract::Path(id): axum::extract::Path<i64>,
    Query(query): Query<InfluencePolicyQuery>,
) -> Result<Json<Vec<db::InfluenceEventInfo>>, InfluenceHttpError> {
    let namespace = crate::governance::normalize_namespace(
        query
            .namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    crate::influence::get_memory_policy(&state.db, &rest_policy_principal(agent), id, &namespace)
        .await
        .map_err(influence_http_error)?;
    db::influence_events_for_memory(&state.db, id, 200)
        .await
        .map(Json)
        .map_err(influence_http_error)
}

async fn create_contradiction(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Json(body): Json<crate::contradiction::CreateContradictionRequest>,
) -> Result<Json<crate::contradiction::ContradictionSet>, InfluenceHttpError> {
    crate::contradiction::create(&state.db, &rest_policy_principal(agent), &body)
        .await
        .map(Json)
        .map_err(influence_http_error)
}

async fn get_contradiction(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Path(id): Path<String>,
    Query(query): Query<InfluencePolicyQuery>,
) -> Result<Json<crate::contradiction::ContradictionSet>, InfluenceHttpError> {
    let namespace = query
        .namespace
        .as_deref()
        .unwrap_or(crate::governance::DEFAULT_NAMESPACE);
    crate::contradiction::get(&state.db, &rest_policy_principal(agent), &id, namespace)
        .await
        .map(Json)
        .map_err(influence_http_error)
}

#[derive(Deserialize)]
struct UpdateContradictionBody {
    #[serde(default = "default_namespace")]
    namespace: String,
    #[serde(flatten)]
    update: crate::contradiction::UpdateContradictionRequest,
}

fn default_namespace() -> String {
    crate::governance::DEFAULT_NAMESPACE.to_string()
}

async fn update_contradiction(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Path(id): Path<String>,
    Json(body): Json<UpdateContradictionBody>,
) -> Result<Json<crate::contradiction::ContradictionSet>, InfluenceHttpError> {
    crate::contradiction::update(
        &state.db,
        &rest_policy_principal(agent),
        &id,
        &body.namespace,
        &body.update,
    )
    .await
    .map(Json)
    .map_err(influence_http_error)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RestoreSnapshotRequest {
    pub dry_run: Option<bool>,
}

async fn restore_snapshot(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
    Json(body): Json<RestoreSnapshotRequest>,
) -> Result<Json<crate::snapshot::RestoreReport>, (StatusCode, String)> {
    crate::checkpoint::ensure_native_restore(&state.config, body.dry_run.unwrap_or(true))
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let report = crate::snapshot::restore(&state.db, &id, body.dry_run.unwrap_or(true))
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(report))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncQuery {
    pub project: Option<String>,
    pub after_lamport: Option<i64>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
}

async fn export_sync_events(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SyncQuery>,
) -> Result<Json<Vec<db::SyncEvent>>, (StatusCode, String)> {
    if params.after_lamport.is_some_and(|clock| clock < 0) {
        return Err((
            StatusCode::BAD_REQUEST,
            "sync cursor must be nonnegative".into(),
        ));
    }
    let events = crate::sync::export_events(
        &state.db,
        params.project.as_deref(),
        params.after_lamport.unwrap_or(0),
        params.limit.unwrap_or(100),
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(events))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncPublishRequest {
    pub node_id: String,
    pub project: Option<String>,
    pub op_type: String,
    pub payload: serde_json::Value,
}

async fn publish_sync_event(
    State(state): State<Arc<AppState>>,
    Json(body): Json<SyncPublishRequest>,
) -> Result<Json<crate::sync::PublishResult>, (StatusCode, String)> {
    let payload = crate::sync::SyncPayload::from_body(&body.node_id, &body.op_type, body.payload)
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let result = crate::sync::publish(
        &state.db,
        &body.node_id,
        body.project.as_deref(),
        &body.op_type,
        &payload,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(result))
}

// POST /compress  (manual trigger)
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompressRequest {
    pub session_id: String,
}

#[derive(Serialize)]
pub struct CompressResponse {
    pub memory_id: i64,
}

async fn compress_session(
    State(state): State<Arc<AppState>>,
    Json(body): Json<CompressRequest>,
) -> Result<Json<CompressResponse>, (StatusCode, String)> {
    let memory_id = run_compression(&state, &body.session_id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(CompressResponse { memory_id }))
}

// GET /context?project=&limit=&query=
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextQuery {
    pub project: String,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
    pub query: Option<String>,
    pub namespace: Option<String>,
    /// Per-request override for LLM reranking ("1"/"true"/"yes"/"on"). Absent ⇒
    /// fall back to the server's `rerank.enabled` config default.
    #[serde(default, deserialize_with = "request_bool")]
    pub rerank: Option<bool>,
    /// Optional wide candidate pool for reranking experiments. Final output is
    /// still capped by `limit`; this only controls how many candidates the LLM
    /// may promote from.
    #[serde(default, deserialize_with = "request_size")]
    pub pool: Option<usize>,
}

fn request_bool<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<bool>, D::Error> {
    let raw = String::deserialize(deserializer)?;
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Ok(Some(true)),
        "0" | "false" | "no" | "off" => Ok(Some(false)),
        _ => Err(serde::de::Error::custom("invalid boolean")),
    }
}

#[derive(Serialize)]
pub struct ContextResponse {
    pub memories: Vec<db::Memory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advisory_memories: Vec<db::Memory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub influence_decisions: Vec<crate::egress::InfluenceDecision>,
    pub expansions: Vec<ContextExpansion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_chains: Vec<ContextEvidenceChain>,
    /// (W3.3) Event date per memory id (ISO-ish, from `event_time`), so the
    /// answerer reads the date as a field instead of inferring it from prose.
    /// Only memories that carry a date appear here.
    #[serde(default, skip_serializing_if = "std::collections::HashMap::is_empty")]
    pub event_times: std::collections::HashMap<i64, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvaluateContextRequest {
    pub project: String,
    pub query: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
    pub namespace: Option<String>,
    #[serde(default)]
    pub rerank: bool,
    #[serde(default, deserialize_with = "request_size")]
    pub pool: Option<usize>,
    pub purpose: crate::purpose::RecallPurpose,
}

#[derive(Serialize)]
pub struct SourceBackedMemory {
    pub memory: db::Memory,
    pub source: crate::expansion::ExpandedOriginal,
}

#[derive(Serialize)]
pub struct EvaluateContextResponse {
    #[serde(flatten)]
    pub context: ContextResponse,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_backed_memories: Vec<SourceBackedMemory>,
}

/// (W1.3) Lost-in-the-middle mitigation: re-order rank-sorted memories (best
/// first) into a U-shape — the strongest items at the FRONT and BACK, weakest in
/// the middle — since LLMs attend most to the ends of a context window. Pairs
/// with a near-duplicate filter so repeated facts don't crowd the salient ends.
fn u_shaped_order<T>(items: Vec<T>) -> Vec<T> {
    let mut front: Vec<T> = Vec::with_capacity(items.len());
    let mut back: std::collections::VecDeque<T> = std::collections::VecDeque::new();
    for (i, it) in items.into_iter().enumerate() {
        if i % 2 == 0 {
            front.push(it);
        } else {
            back.push_front(it);
        }
    }
    front.extend(back);
    front
}

/// Drop near-duplicate memories by a normalized summary key (lowercased,
/// whitespace-collapsed), keeping the highest-ranked occurrence.
fn dedup_by_summary(memories: Vec<db::Memory>) -> Vec<db::Memory> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(memories.len());
    for m in memories {
        let key: String = m.summary.split_whitespace().collect::<Vec<_>>().join(" ");
        if seen.insert(key.to_lowercase()) {
            out.push(m);
        }
    }
    out
}

#[derive(Serialize)]
pub struct ContextExpansion {
    pub memory_id: i64,
    pub chunks: Vec<db::MemoryChunk>,
}

#[derive(Serialize)]
pub struct ContextEvidenceChain {
    pub memory_id: i64,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chunks: Vec<db::MemoryChunk>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph_edges: Vec<db::MemoryEdge>,
}

async fn context_evidence_chains(
    db: &db::Database,
    memory_ids: &[i64],
    chunks: &std::collections::HashMap<i64, Vec<db::MemoryChunk>>,
) -> Result<Vec<ContextEvidenceChain>, anyhow::Error> {
    let graph_edges = db::memory_edges_for_memories(db, memory_ids).await?;
    let mut chains = Vec::with_capacity(memory_ids.len());
    for &memory_id in memory_ids {
        let meta = db::get_memory_meta_full(db, memory_id).await?;
        chains.push(ContextEvidenceChain {
            memory_id,
            kind: meta.kind,
            event_time: meta.event_time,
            source_ref: meta.source_ref,
            chunks: chunks.get(&memory_id).cloned().unwrap_or_default(),
            graph_edges: graph_edges.get(&memory_id).cloned().unwrap_or_default(),
        });
    }
    Ok(chains)
}

async fn retrieve_context_candidates(
    state: &AppState,
    project: &str,
    namespace: &str,
    query: Option<&str>,
    limit: i64,
    rerank_on: bool,
    pool: Option<usize>,
) -> Result<Vec<db::Memory>, (StatusCode, String)> {
    let ranked_query = query.is_some_and(|query| !query.is_empty());
    let memories = match query {
        Some(query) if !query.is_empty() => {
            if rerank_on && state.config.multi_hop_enabled() && retrieval::is_multi_hop_query(query)
            {
                retrieval::iterative_rerank_search_in_namespace(
                    &state.db,
                    state.embedder.as_deref(),
                    state.store.as_ref(),
                    &state.config,
                    namespace,
                    Some(project),
                    query,
                    limit as usize,
                    state.config.multi_hop.max_hops,
                    pool,
                )
                .await
                .unwrap_or_default()
            } else if rerank_on {
                retrieval::rerank_search_in_namespace_with_pool(
                    &state.db,
                    state.embedder.as_deref(),
                    state.store.as_ref(),
                    &state.config,
                    namespace,
                    Some(project),
                    query,
                    limit as usize,
                    pool,
                )
                .await
                .unwrap_or_default()
            } else {
                state
                    .hybrid_in_namespace(namespace, Some(project), query, limit)
                    .await
            }
        }
        _ => db::get_recent_memories_in_namespace(&state.db, namespace, project, limit)
            .await
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?,
    };
    Ok(if ranked_query {
        u_shaped_order(dedup_by_summary(memories))
    } else {
        memories
    })
}

async fn get_context(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Query(params): Query<ContextQuery>,
) -> Result<Json<ContextResponse>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(state.config.inject_limit as i64);
    let rerank_on = params.rerank.unwrap_or(state.config.rerank.enabled);
    let namespace = crate::governance::normalize_namespace(
        params
            .namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );

    let memories = retrieve_context_candidates(
        &state,
        &params.project,
        &namespace,
        params.query.as_deref(),
        limit,
        rerank_on,
        params.pool,
    )
    .await?;

    let channel = match &agent {
        Some(axum::Extension(identity)) => crate::egress::PurposeChannel::Remote {
            authenticated_agent: Some(identity.agent_id.clone()),
        },
        None => crate::egress::PurposeChannel::LocalOperator("ironmem:rest-local".to_string()),
    };
    let gate = crate::egress::gate_memories_with_query(
        &state.db,
        memories,
        &namespace,
        &params.project,
        None,
        channel,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: false,
            denial_diagnostics: agent.is_none(),
        },
        &state.config.influence,
        params.query.as_deref(),
    )
    .await
    .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;
    let delivered_ids = crate::access::gate_ids(&gate);
    let memories = gate.authorized;

    let memory_ids: Vec<i64> = memories.iter().map(|m| m.id).collect();
    let chunks = db::chunks_for_memories(&state.db, &memory_ids)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    // (W3.3) Surface event dates as fields so the answerer reads the date instead
    // of inferring it from prose. Best-effort: a fetch failure just omits dates.
    let event_times = db::event_times_for(&state.db, &memory_ids)
        .await
        .unwrap_or_default();
    let evidence_chains = context_evidence_chains(&state.db, &memory_ids, &chunks)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let expansions = memory_ids
        .iter()
        .copied()
        .map(|memory_id| ContextExpansion {
            memory_id,
            chunks: chunks.get(&memory_id).cloned().unwrap_or_default(),
        })
        .collect();

    crate::access::delivered(
        &state.db,
        crate::access::Delivery::Recall,
        &delivered_ids,
        None,
    )
    .await;
    Ok(Json(ContextResponse {
        memories,
        advisory_memories: gate.advisory,
        influence_decisions: gate.decisions,
        expansions,
        evidence_chains,
        event_times,
    }))
}

async fn evaluate_context(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Json(body): Json<EvaluateContextRequest>,
) -> Result<Json<EvaluateContextResponse>, (StatusCode, String)> {
    let namespace = crate::governance::normalize_namespace(
        body.namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    if let Some(axum::Extension(identity)) = &agent {
        if !identity.allows(&namespace) {
            return Err((StatusCode::FORBIDDEN, "namespace_denied".to_string()));
        }
    }
    let memories = retrieve_context_candidates(
        &state,
        &body.project,
        &namespace,
        body.query.as_deref(),
        body.limit.unwrap_or(state.config.inject_limit as i64),
        body.rerank,
        body.pool,
    )
    .await?;
    let channel = match &agent {
        Some(axum::Extension(identity)) => crate::egress::PurposeChannel::Remote {
            authenticated_agent: Some(identity.agent_id.clone()),
        },
        None => crate::egress::PurposeChannel::LocalOperator("ironmem:rest-local".into()),
    };
    let mut gate = crate::egress::gate_memories_with_query(
        &state.db,
        memories,
        &namespace,
        &body.project,
        Some(&body.purpose),
        channel,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: true,
            denial_diagnostics: agent.is_none(),
        },
        &state.config.influence,
        body.query.as_deref(),
    )
    .await
    .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;

    let mut source_backed_memories = Vec::new();
    let mut source_failures = Vec::new();
    for memory in gate.source_required.drain(..) {
        match crate::expansion::retrieve_original(&state.db, None, Some(memory.id), None, None)
            .await
        {
            Ok(source) => source_backed_memories.push(SourceBackedMemory { memory, source }),
            Err(_) => {
                gate.denied_memory_ids.push(memory.id);
                if let Some(decision) = gate
                    .decisions
                    .iter_mut()
                    .find(|decision| decision.memory_id == memory.id)
                {
                    let mut failure = decision.clone();
                    failure.decision_id = uuid::Uuid::new_v4().to_string();
                    failure.decision = crate::egress::InfluenceDecisionKind::Deny;
                    failure.reason_codes.push("source_unavailable".to_string());
                    source_failures.push(failure.clone());
                    *decision = failure;
                }
            }
        }
    }
    if !source_failures.is_empty() {
        let failure_ids = source_failures
            .iter()
            .map(|decision| decision.memory_id)
            .collect::<Vec<_>>();
        let contexts = db::influence_contexts_for(&state.db, &failure_ids, &namespace)
            .await
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
        db::record_influence_decisions(&state.db, &source_failures, &contexts, true, None)
            .await
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    }
    let memory_ids = gate
        .authorized
        .iter()
        .map(|memory| memory.id)
        .collect::<Vec<_>>();
    let chunks = db::chunks_for_memories(&state.db, &memory_ids)
        .await
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?;
    let context = ContextResponse {
        memories: gate.authorized,
        advisory_memories: gate.advisory,
        influence_decisions: gate.decisions,
        expansions: memory_ids
            .iter()
            .map(|memory_id| ContextExpansion {
                memory_id: *memory_id,
                chunks: chunks.get(memory_id).cloned().unwrap_or_default(),
            })
            .collect(),
        evidence_chains: context_evidence_chains(&state.db, &memory_ids, &chunks)
            .await
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?,
        event_times: db::event_times_for(&state.db, &memory_ids)
            .await
            .unwrap_or_default(),
    };
    let mut recalled_ids = crate::access::ids(&context.memories, &context.advisory_memories);
    recalled_ids.extend(source_backed_memories.iter().map(|m| m.memory.id));
    let expanded_ids = source_backed_memories
        .iter()
        .filter(|m| m.source.hash.is_some())
        .map(|m| m.memory.id)
        .collect::<Vec<_>>();
    let operation = format!("rest:evaluate:{}:{}", namespace, body.purpose.request_id);
    crate::access::delivered(
        &state.db,
        crate::access::Delivery::Recall,
        &recalled_ids,
        Some(&operation),
    )
    .await;
    crate::access::delivered(
        &state.db,
        crate::access::Delivery::Expansion,
        &expanded_ids,
        Some(&operation),
    )
    .await;
    Ok(Json(EvaluateContextResponse {
        context,
        source_backed_memories,
    }))
}

// GET /skim?project=&limit=&global=
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkimQuery {
    pub project: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
    #[serde(default, deserialize_with = "request_bool")]
    pub global: Option<bool>,
    pub namespace: Option<String>,
}

#[derive(Serialize)]
pub struct SkimResponse {
    pub chunks: Vec<db::MemoryChunk>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub advisory_chunks: Vec<db::MemoryChunk>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub influence_decisions: Vec<crate::egress::InfluenceDecision>,
}

async fn get_skim(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Query(params): Query<SkimQuery>,
) -> Result<Json<SkimResponse>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(state.config.inject_limit as i64 * 3);
    let project = if params.global.unwrap_or(false) {
        None
    } else {
        params.project.as_deref()
    };
    let namespace = crate::governance::normalize_namespace(
        params
            .namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    let chunks = db::recent_memory_chunks_in_namespace(&state.db, &namespace, project, limit)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let ids = chunks
        .iter()
        .map(|chunk| chunk.memory_id)
        .collect::<Vec<_>>();
    let memories = db::memories_by_ids_in_namespace(&state.db, &ids, &namespace)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let channel = match &agent {
        Some(axum::Extension(identity)) => crate::egress::PurposeChannel::Remote {
            authenticated_agent: Some(identity.agent_id.clone()),
        },
        None => crate::egress::PurposeChannel::LocalOperator("ironmem:rest-local".into()),
    };
    let gate = crate::egress::gate_memories(
        &state.db,
        memories,
        &namespace,
        project.unwrap_or("*"),
        None,
        channel,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: true,
            exact_source_expansion: false,
            denial_diagnostics: agent.is_none(),
        },
        &state.config.influence,
    )
    .await
    .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;
    let allowed = gate
        .authorized
        .iter()
        .map(|memory| memory.id)
        .collect::<std::collections::HashSet<_>>();
    let advisory = gate
        .advisory
        .iter()
        .map(|memory| memory.id)
        .collect::<std::collections::HashSet<_>>();
    let delivered_ids = chunks
        .iter()
        .filter(|c| allowed.contains(&c.memory_id) || advisory.contains(&c.memory_id))
        .map(|c| c.memory_id)
        .collect::<Vec<_>>();
    crate::access::delivered(
        &state.db,
        crate::access::Delivery::Recall,
        &delivered_ids,
        None,
    )
    .await;
    Ok(Json(SkimResponse {
        chunks: chunks
            .iter()
            .filter(|chunk| allowed.contains(&chunk.memory_id))
            .cloned()
            .collect(),
        advisory_chunks: chunks
            .iter()
            .filter(|chunk| advisory.contains(&chunk.memory_id))
            .cloned()
            .collect(),
        influence_decisions: gate.decisions,
    }))
}

// GET /status
#[derive(Serialize)]
pub struct StatusResponse {
    pub ok: bool,
    pub sessions: i64,
    pub memories: i64,
    pub observations: i64,
    pub memory_edges: i64,
    pub memory_chunks: i64,
    pub db_path: String,
    pub ccr: serde_json::Value,
    /// Per-governance-operation cost (paper RQ5): count / avg_us / max_us.
    pub governance_cost: serde_json::Value,
    pub access_telemetry: serde_json::Value,
    /// Rerank backend and cross-encoder readiness (Wave 4).
    pub rerank: serde_json::Value,
    /// Session graduation mode. `local` requires no provider credentials.
    pub compression: serde_json::Value,
    /// Receipt-backed local extraction yield and recovery state.
    pub extraction: crate::recovery::ExtractionStatus,
    pub influence: serde_json::Value,
}

async fn get_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<StatusResponse>, (StatusCode, String)> {
    let stats = db::get_stats(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let extraction = crate::recovery::status(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(StatusResponse {
        ok: true,
        sessions: stats.total_sessions,
        memories: stats.total_memories,
        observations: stats.total_observations,
        memory_edges: stats.total_memory_edges,
        memory_chunks: stats.total_memory_chunks,
        db_path: state.config.db_path.clone(),
        ccr: stats.ccr_json(),
        governance_cost: crate::metrics::snapshot(),
        access_telemetry: crate::access::status(),
        rerank: serde_json::json!({
            "backend": state.config.rerank.backend,
            "cross_encoder_ready": crate::reranker::is_ready(),
        }),
        compression: serde_json::json!({
            "mode": state.config.compression.mode,
            "cloud_required": false,
        }),
        extraction,
        influence: serde_json::json!({
            "enabled": state.config.influence.enabled,
            "mode": state.config.influence.mode,
            "require_purpose": state.config.influence.require_purpose,
            "require_trusted_attestation": state.config.influence.require_trusted_attestation,
            "contradiction_high_risk_mode": state.config.influence.contradiction_high_risk_mode,
            "contradictions": db::contradiction_status(&state.db).await.unwrap_or_else(|_| serde_json::json!({})),
            "events": db::influence_event_status(&state.db).await.unwrap_or_else(|_| serde_json::json!({})),
        }),
    }))
}

// Shared compression logic
async fn run_compression(state: &AppState, session_id: &str) -> anyhow::Result<i64> {
    compress::run(
        &state.db,
        state.embedder.as_deref(),
        state.store.as_ref(),
        &state.config,
        session_id,
    )
    .await
}

// ── Web UI ──────────────────────────────────────────────────────────

async fn web_ui() -> Html<&'static str> {
    Html(include_str!("web_ui.html"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GraphWindowQuery {
    pub project: Option<String>,
    pub query: Option<String>,
    pub history: Option<bool>,
    pub at: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<usize>,
}

#[derive(Debug)]
struct GraphWindowOptions {
    project: Option<String>,
    query: Option<String>,
    include_superseded: bool,
    at: Option<String>,
    limit: usize,
}

fn trimmed_filter(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned)
}

fn graph_window_options(
    query: &GraphWindowQuery,
) -> Result<GraphWindowOptions, (StatusCode, String)> {
    let at = trimmed_filter(&query.at);
    if let Some(value) = &at {
        if !crate::provider::is_valid_memory_date(value) {
            return Err((
                StatusCode::BAD_REQUEST,
                "'at' must be a valid YYYY-MM-DD date".to_string(),
            ));
        }
    }
    Ok(GraphWindowOptions {
        project: trimmed_filter(&query.project),
        query: trimmed_filter(&query.query),
        include_superseded: query.history.unwrap_or(false),
        at,
        limit: query.limit.unwrap_or(180).clamp(1, 500),
    })
}

#[derive(Serialize)]
pub struct GraphWindowResponse {
    pub edges: Vec<db::MemoryEdge>,
    pub node_count: usize,
    pub active_edge_count: usize,
    pub superseded_edge_count: usize,
    pub capped: bool,
}

async fn api_graph_window(
    State(state): State<Arc<AppState>>,
    Query(query): Query<GraphWindowQuery>,
) -> Result<Json<GraphWindowResponse>, (StatusCode, String)> {
    let options = graph_window_options(&query)?;
    let edges = db::memory_graph_window(
        &state.db,
        options.project.as_deref(),
        options.query.as_deref(),
        options.include_superseded,
        options.at.as_deref(),
        options.limit,
    )
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut nodes = std::collections::HashSet::new();
    for edge in &edges {
        nodes.insert(edge.source.trim().to_ascii_lowercase());
        nodes.insert(edge.target.trim().to_ascii_lowercase());
    }
    let active_edge_count = edges
        .iter()
        .filter(|edge| edge.superseded_by.is_none())
        .count();
    let superseded_edge_count = edges.len().saturating_sub(active_edge_count);
    let capped = edges.len() == options.limit;
    Ok(Json(GraphWindowResponse {
        edges,
        node_count: nodes.len(),
        active_edge_count,
        superseded_edge_count,
        capped,
    }))
}

#[derive(Serialize)]
pub struct EvidenceMetadata {
    pub importance: f64,
    pub scope: String,
    pub kind: String,
    pub event_time: Option<String>,
    pub namespace: String,
    pub source_type: String,
    pub trust_tier: String,
    pub writer_identity: Option<String>,
    pub source_ref: Option<String>,
    pub parent_memory_id: Option<i64>,
    pub classification: String,
    pub consent_state: Option<String>,
    pub residency: Option<String>,
    pub retention_policy_id: Option<String>,
    pub expires_at: Option<i64>,
    pub legal_hold: bool,
    pub evidence_root_id: Option<String>,
    pub derivation_depth: u32,
}

impl From<db::MemoryMetaInfo> for EvidenceMetadata {
    fn from(meta: db::MemoryMetaInfo) -> Self {
        Self {
            importance: meta.importance,
            scope: meta.scope,
            kind: meta.kind,
            event_time: meta.event_time,
            namespace: meta.namespace,
            source_type: meta.source_type,
            trust_tier: meta.trust_tier,
            writer_identity: meta.writer_identity,
            source_ref: meta.source_ref,
            parent_memory_id: meta.parent_memory_id,
            classification: meta.classification,
            consent_state: meta.consent_state,
            residency: meta.residency,
            retention_policy_id: meta.retention_policy_id,
            expires_at: meta.expires_at,
            legal_hold: meta.legal_hold,
            evidence_root_id: meta.evidence_root_id,
            derivation_depth: meta.derivation_depth,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceQuery {
    pub namespace: Option<String>,
}

#[derive(Serialize)]
pub struct MemoryEvidenceResponse {
    pub memory: db::Memory,
    pub metadata: EvidenceMetadata,
    pub chunks: Vec<db::MemoryChunk>,
    pub graph_edges: Vec<db::MemoryEdge>,
    pub influence_policy: Option<crate::influence::MemoryInfluencePolicyRecord>,
    pub contradiction_sets: Vec<crate::contradiction::ContradictionSet>,
    pub influence_events: Vec<db::InfluenceEventInfo>,
    pub independent_root_count: usize,
}

async fn api_memory_evidence(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Path(id): Path<i64>,
    Query(query): Query<EvidenceQuery>,
) -> Result<Json<MemoryEvidenceResponse>, (StatusCode, String)> {
    let namespace = crate::governance::normalize_namespace(
        query
            .namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );
    let memory = db::get_memory_by_id_in_namespace(&state.db, id, &namespace)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or_else(|| (StatusCode::NOT_FOUND, format!("memory {id} not found")))?;
    let channel = match &agent {
        Some(axum::Extension(identity)) => crate::egress::PurposeChannel::Remote {
            authenticated_agent: Some(identity.agent_id.clone()),
        },
        None => crate::egress::PurposeChannel::LocalOperator("ironmem:workbench-local".into()),
    };
    let project = memory.project.clone();
    let gate = crate::egress::gate_memories(
        &state.db,
        vec![memory],
        &namespace,
        &project,
        None,
        channel,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: false,
            exact_source_expansion: false,
            denial_diagnostics: agent.is_none(),
        },
        &state.config.influence,
    )
    .await
    .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;
    let memory = gate
        .authorized
        .into_iter()
        .next()
        .ok_or_else(|| (StatusCode::FORBIDDEN, "memory_influence_denied".to_string()))?;
    let metadata = EvidenceMetadata::from(
        db::get_memory_meta_full(&state.db, id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?,
    );
    let mut chunks = db::chunks_for_memories(&state.db, &[id])
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut graph_edges = db::memory_edges_for_memories(&state.db, &[id])
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let principal = rest_policy_principal(agent);
    let influence_policy =
        crate::influence::get_memory_policy(&state.db, &principal, id, &namespace)
            .await
            .ok();
    let contradiction_sets =
        crate::contradiction::list_for_memory(&state.db, &principal, id, &namespace)
            .await
            .unwrap_or_default();
    let influence_events = if influence_policy.is_some() {
        db::influence_events_for_memory(&state.db, id, 20)
            .await
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let independent_root_count = db::influence_contexts_for(&state.db, &[id], &namespace)
        .await
        .ok()
        .and_then(|contexts| contexts.get(&id).map(|context| context.evidence_root_count))
        .unwrap_or(0);
    Ok(Json(MemoryEvidenceResponse {
        memory,
        metadata,
        chunks: chunks.remove(&id).unwrap_or_default(),
        graph_edges: graph_edges.remove(&id).unwrap_or_default(),
        influence_policy,
        contradiction_sets,
        influence_events,
        independent_root_count,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InfluenceSimulationRequest {
    #[serde(default = "default_namespace")]
    pub namespace: String,
    pub task_type: String,
    pub intended_action: Option<String>,
    #[serde(default = "default_action_risk")]
    pub action_risk: crate::influence::ActionRisk,
    #[serde(default)]
    pub require_source_backing: bool,
    #[serde(default = "default_true_value")]
    pub reasoning_only_channel: bool,
    #[serde(default = "default_true_value")]
    pub exact_source_expansion: bool,
}

fn default_true_value() -> bool {
    true
}

fn default_action_risk() -> crate::influence::ActionRisk {
    crate::influence::ActionRisk::None
}

#[derive(Serialize)]
pub struct InfluenceSimulationResponse {
    pub simulation_only: bool,
    pub confirmation_minted: bool,
    pub decision: crate::egress::InfluenceDecision,
}

async fn api_simulate_memory_influence(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Path(id): Path<i64>,
    Json(body): Json<InfluenceSimulationRequest>,
) -> Result<Json<InfluenceSimulationResponse>, InfluenceHttpError> {
    let namespace = crate::governance::normalize_namespace(&body.namespace);
    let principal = rest_policy_principal(agent.clone());
    principal
        .authorize(crate::influence::POLICY_READ_CAPABILITY, &namespace)
        .map_err(|error| influence_http_error(anyhow::Error::new(error)))?;
    let memory = db::get_memory_by_id_in_namespace(&state.db, id, &namespace)
        .await
        .map_err(influence_http_error)?
        .ok_or_else(|| {
            influence_http_error(anyhow::Error::new(
                crate::influence::PolicyError::MemoryNotFound {
                    memory_id: id,
                    namespace: namespace.clone(),
                },
            ))
        })?;
    let wire = crate::purpose::RecallPurpose {
        request_id: format!("workbench-simulation-{}", uuid::Uuid::new_v4()),
        namespace: namespace.clone(),
        project: memory.project,
        task_type: body.task_type,
        intended_action: body.intended_action,
        action_risk: body.action_risk,
        require_source_backing: body.require_source_backing,
        purpose_attestation: None,
        confirmation_receipt: None,
    };
    let now = chrono::Utc::now().timestamp();
    let verified = match agent {
        Some(axum::Extension(identity)) => crate::purpose::PurposeVerifier::verify(
            &crate::purpose::AdvisoryPurposeVerifier,
            &wire,
            Some(&identity.agent_id),
            now,
        ),
        None => crate::purpose::local_operator_purpose(&wire, "ironmem:workbench-local", now)
            .map(|purpose| (purpose, None)),
    }
    .map_err(|error| influence_http_error(anyhow::Error::new(error)))?
    .0;
    let contexts = db::influence_contexts_for(&state.db, &[id], &namespace)
        .await
        .map_err(influence_http_error)?;
    let context = contexts.get(&id).ok_or_else(|| {
        influence_http_error(anyhow::anyhow!("memory policy context is unavailable"))
    })?;
    let decision = crate::egress::evaluate(
        context,
        &verified,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: body.reasoning_only_channel,
            exact_source_expansion: body.exact_source_expansion,
            denial_diagnostics: true,
        },
        false,
        &state.config.influence,
    );
    Ok(Json(InfluenceSimulationResponse {
        simulation_only: true,
        confirmation_minted: false,
        decision,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoriesQuery {
    pub project: Option<String>,
    pub query: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
    pub namespace: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectsQuery {
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
}

async fn api_list_projects(
    State(state): State<Arc<AppState>>,
    Query(params): Query<ProjectsQuery>,
) -> Result<Json<Vec<db::ProjectSummary>>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(100);
    let projects = db::list_projects(&state.db, limit)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(projects))
}

async fn api_list_memories(
    State(state): State<Arc<AppState>>,
    agent: Option<axum::Extension<AgentIdentity>>,
    Query(params): Query<MemoriesQuery>,
) -> Result<Json<Vec<db::Memory>>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(50);
    let namespace = crate::governance::normalize_namespace(
        params
            .namespace
            .as_deref()
            .unwrap_or(crate::governance::DEFAULT_NAMESPACE),
    );

    let memories = match (&params.project, &params.query) {
        (Some(project), Some(q)) => {
            state
                .hybrid_in_namespace(&namespace, Some(project), q, limit)
                .await
        }
        (Some(project), None) => {
            db::get_recent_memories_in_namespace(&state.db, &namespace, project, limit)
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        }
        (None, Some(q)) => state.hybrid_in_namespace(&namespace, None, q, limit).await,
        (None, None) => db::get_all_memories_in_namespace(&state.db, &namespace, limit)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?,
    };

    let project = params.project.as_deref().unwrap_or("*");
    let channel = match &agent {
        Some(axum::Extension(identity)) => crate::egress::PurposeChannel::Remote {
            authenticated_agent: Some(identity.agent_id.clone()),
        },
        None => crate::egress::PurposeChannel::LocalOperator("ironmem:workbench-local".into()),
    };
    let gate = crate::egress::gate_memories(
        &state.db,
        memories,
        &namespace,
        project,
        None,
        channel,
        crate::egress::ConsumerCapabilities {
            reasoning_only_channel: false,
            exact_source_expansion: false,
            denial_diagnostics: agent.is_none(),
        },
        &state.config.influence,
    )
    .await
    .map_err(|error| (StatusCode::FORBIDDEN, error.to_string()))?;
    Ok(Json(gate.authorized))
}

async fn api_delete_memory(
    State(state): State<Arc<AppState>>,
    Path(id): Path<i64>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let deleted =
        db::governed_delete_memory(&state.db, id, Some("ironmem:web-ui"), Some("api delete"))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    if deleted {
        if let Err(e) = vectorstore::purge_memory(&state.db, state.store.as_ref(), id).await {
            tracing::warn!("vector/meta cleanup failed for memory {id}: {e}");
        }
    }

    Ok(Json(serde_json::json!({ "deleted": deleted })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionsQuery {
    pub project: Option<String>,
    #[serde(default, deserialize_with = "request_size")]
    pub limit: Option<i64>,
}

async fn api_list_sessions(
    State(state): State<Arc<AppState>>,
    Query(params): Query<SessionsQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let limit = params.limit.unwrap_or(50);
    if let Some(project) = &params.project {
        let sessions = db::list_session_history(&state.db, project, limit)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(serde_json::json!(sessions)))
    } else {
        let sessions = db::list_sessions(&state.db, limit)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(serde_json::json!(sessions)))
    }
}

#[cfg(test)]
mod workbench_tests {
    mod input_matrix {
        include!("../tests/assurance/rest_inputs.rs");
    }
    use super::*;
    use crate::sqlx;
    use axum::body::{to_bytes, Body};
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;

    #[tokio::test]
    async fn code_relink_denies_http_without_changing_local_anchoring() {
        let dir = tempfile::tempdir().unwrap();
        let database = db::Database::new(dir.path().join("rest.db").to_str().unwrap())
            .await
            .unwrap();
        database.migrate().await.unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("lib.rs"), "fn tenant_secret() {}\n").unwrap();
        let project = project.to_str().unwrap();
        let session = db::create_session(&database, project).await.unwrap();
        db::insert_memory(&database, project, &session, "tenant_secret", None)
            .await
            .unwrap();
        let request = |project: &str, token: Option<&str>| {
            let mut builder = HttpRequest::builder()
                .method("POST")
                .uri("/code/relink")
                .header("content-type", "application/json");
            if let Some(token) = token {
                builder = builder.header("authorization", format!("Bearer {token}"));
            }
            builder
                .body(Body::from(
                    serde_json::json!({"project": project, "dry_run": false}).to_string(),
                ))
                .unwrap()
        };
        let mut config = Config::default();
        config.agent_keys = vec![crate::config::AgentKeyConfig {
            token: "test-agent-key".into(),
            agent_id: "tenant-agent".into(),
            namespaces: vec!["other-tenant".into()],
            capabilities: vec!["code:write".into()],
        }];
        let app = router(AppState {
            db: database.clone(),
            config,
            embedder: None,
            store: Arc::new(crate::vectorstore::BruteForceStore),
        });
        for target in [project, "/nonexistent/secret-project"] {
            let response = app
                .clone()
                .oneshot(request(target, Some("test-agent-key")))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
        assert!(db::code_anchors_for_project(&database, project)
            .await
            .unwrap()
            .is_empty());
        let local = router(AppState {
            db: database.clone(),
            config: Config::default(),
            embedder: None,
            store: Arc::new(crate::vectorstore::BruteForceStore),
        });
        let response = local.oneshot(request(project, None)).await.unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        assert!(db::code_anchors_for_project(&database, project)
            .await
            .unwrap()
            .is_empty());
        // The CLI invokes this path directly, without an HTTP request.
        let report = crate::code_anchor::anchor_project(&database, project, false)
            .await
            .unwrap();
        assert_eq!(report.anchors_created, 1);
        assert_eq!(
            db::code_anchors_for_project(&database, project)
                .await
                .unwrap()
                .len(),
            1
        );
        database.pool.close().await;
    }

    #[tokio::test]
    async fn diagnostics_rest_contract() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::Database::new(dir.path().join("rest.db").to_str().unwrap())
            .await
            .unwrap();
        db.migrate().await.unwrap();
        let session = db::create_session(&db, "diagnostic").await.unwrap();
        db::insert_memory(&db, "diagnostic", &session, "canary", None)
            .await
            .unwrap();
        let state = Arc::new(AppState {
            db,
            config: Config::default(),
            embedder: None,
            store: Arc::new(crate::vectorstore::BruteForceStore),
        });
        let request = || {
            serde_json::from_value(
                serde_json::json!({"namespace":"local","project":"diagnostic","query":"canary"}),
            )
            .unwrap()
        };
        let report = diagnostic_request(State(state.clone()), None, Json(request()))
            .await
            .unwrap();
        assert!(report.0["context"].is_null());
        let agent = AgentIdentity {
            agent_id: "test".into(),
            namespaces: vec!["other".into()],
            capabilities: vec!["diagnostics:read".into()],
        };
        assert_eq!(
            diagnostic_request(
                State(state.clone()),
                Some(axum::Extension(agent)),
                Json(request())
            )
            .await
            .unwrap_err()
            .0,
            StatusCode::FORBIDDEN
        );
        state.db.pool.close().await;
    }

    #[tokio::test]
    async fn assertions_rest_contract() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::Database::new(dir.path().join("rest.db").to_str().unwrap())
            .await
            .unwrap();
        db.migrate().await.unwrap();
        let session = db::create_session(&db, "synthetic").await.unwrap();
        let id = db::insert_memory(&db, "synthetic", &session, "Rust 1.80", None)
            .await
            .unwrap();
        let mut config = Config::default();
        config.assertions.enabled = true;
        let state = Arc::new(AppState {
            db,
            config,
            embedder: None,
            store: Arc::new(crate::vectorstore::BruteForceStore),
        });
        let scope = serde_json::json!({"namespace":"local","project":"synthetic","subject":"rust","predicate":"version"});
        let write = serde_json::json!({"op":"write","scope":scope,"expected_version":0,"memory_id":id,"value":"1.80","valid_from":0});
        let _ = assertion_request(
            State(state.clone()),
            None,
            Json(serde_json::from_value(write.clone()).unwrap()),
        )
        .await
        .unwrap();
        let conflict = assertion_request(
            State(state.clone()),
            None,
            Json(serde_json::from_value(write).unwrap()),
        )
        .await
        .unwrap_err();
        assert_eq!(conflict.0, StatusCode::CONFLICT);
        let result = assertion_request(
            State(state.clone()),
            None,
            Json(serde_json::from_value(serde_json::json!({"op":"query","scope":scope})).unwrap()),
        )
        .await
        .unwrap();
        assert_eq!(result.0["status"], "current");
        state.db.pool.close().await;
    }

    #[tokio::test]
    async fn access_rest_delivery_and_failure_counts() {
        let dir = tempfile::tempdir().unwrap();
        let db = db::Database::new(dir.path().join("rest.db").to_str().unwrap())
            .await
            .unwrap();
        db.migrate().await.unwrap();
        let session = db::create_session(&db, "/synthetic/rest").await.unwrap();
        let id = db::insert_memory(&db, "/synthetic/rest", &session, "rest synthetic", None)
            .await
            .unwrap();
        let blob = crate::ccr::store_blob(&db, b"synthetic original", None)
            .await
            .unwrap();
        db::set_memory_session_blob(&db, id, &blob.hash)
            .await
            .unwrap();
        let state = Arc::new(AppState {
            db,
            config: Config::default(),
            embedder: None,
            store: Arc::new(crate::vectorstore::BruteForceStore),
        });
        let args = ContextQuery {
            project: "/synthetic/rest".into(),
            query: None,
            limit: Some(10),
            namespace: None,
            rerank: None,
            pool: None,
        };
        let response = get_context(State(state.clone()), None, Query(args))
            .await
            .unwrap();
        assert_eq!(response.0.memories.len(), 1);
        let expanded = retrieve_original(
            State(state.clone()),
            None,
            Json(RetrieveOriginalRequest {
                observation_id: None,
                memory_id: Some(id),
                hash: None,
                chunk_id: None,
                namespace: None,
                purpose: None,
            }),
        )
        .await
        .unwrap();
        assert_eq!(expanded.0.original, "synthetic original");
        assert!(retrieve_original(
            State(state.clone()),
            None,
            Json(RetrieveOriginalRequest {
                observation_id: None,
                memory_id: Some(-9),
                hash: None,
                chunk_id: None,
                namespace: None,
                purpose: None
            })
        )
        .await
        .is_err());
        let stats = crate::access::stats(&state.db, &[id]).await.unwrap();
        assert_eq!(stats[&id].recall_count, 1);
        assert_eq!(stats[&id].expansion_count, 1);
        state.db.pool.close().await;
    }

    async fn response_json(response: Response) -> serde_json::Value {
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[test]
    fn graph_window_options_validate_dates_trim_filters_and_cap_limits() {
        let options = graph_window_options(&GraphWindowQuery {
            project: Some("  /tmp/ironmem  ".into()),
            query: Some("  Sol managed Atlas  ".into()),
            history: Some(true),
            at: Some("2026-07-09".into()),
            limit: Some(9_000),
        })
        .expect("valid workbench query");

        assert_eq!(options.project.as_deref(), Some("/tmp/ironmem"));
        assert_eq!(options.query.as_deref(), Some("Sol managed Atlas"));
        assert!(options.include_superseded);
        assert_eq!(options.at.as_deref(), Some("2026-07-09"));
        assert_eq!(options.limit, 500);

        let error = graph_window_options(&GraphWindowQuery {
            project: None,
            query: None,
            history: None,
            at: Some("July 9".into()),
            limit: None,
        })
        .expect_err("invalid dates must be rejected");
        assert_eq!(error.0, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn evidence_metadata_exposes_governance_without_internal_hashes() {
        let meta = db::MemoryMetaInfo {
            kind: "fact".into(),
            event_time: Some("2026-07-09".into()),
            source_ref: Some("session:abc".into()),
            trust_tier: "high".into(),
            classification: "internal".into(),
            legal_hold: true,
            record_hash: Some("must-not-leak".into()),
            ..db::MemoryMetaInfo::default()
        };

        let json = serde_json::to_value(EvidenceMetadata::from(meta)).unwrap();
        assert_eq!(json["kind"], "fact");
        assert_eq!(json["trust_tier"], "high");
        assert_eq!(json["legal_hold"], true);
        assert!(json.get("record_hash").is_none());
        assert!(json.get("tombstoned_at").is_none());
    }

    #[tokio::test]
    async fn influence_rest_requires_capability_and_reports_version_conflicts() {
        let path = std::env::temp_dir().join(format!(
            "ironmem-rest-influence-{}.db",
            uuid::Uuid::new_v4()
        ));
        let path_string = path.to_string_lossy().to_string();
        let database = db::Database::new(&path_string).await.unwrap();
        database.migrate().await.unwrap();
        let session = db::create_session(&database, "/tmp/rest-policy")
            .await
            .unwrap();
        let memory_id = db::insert_memory(
            &database,
            "/tmp/rest-policy",
            &session,
            "REST policy memory",
            None,
        )
        .await
        .unwrap();

        let mut config = Config::default();
        config.embedding.provider = "none".to_string();
        config.agent_keys = vec![
            crate::config::AgentKeyConfig {
                token: "read-token".to_string(),
                agent_id: "reader".to_string(),
                namespaces: vec!["local".to_string()],
                capabilities: vec![crate::influence::POLICY_READ_CAPABILITY.to_string()],
            },
            crate::config::AgentKeyConfig {
                token: "write-token".to_string(),
                agent_id: "policy-admin".to_string(),
                namespaces: vec!["local".to_string()],
                capabilities: vec![
                    crate::influence::POLICY_READ_CAPABILITY.to_string(),
                    crate::influence::POLICY_WRITE_CAPABILITY.to_string(),
                ],
            },
        ];
        let (embedder, store) = vectorstore::build_semantic(&database, &config).await;
        let app = router(AppState {
            db: database,
            config,
            embedder,
            store,
        });
        let body = serde_json::json!({
            "namespace": "local",
            "expected_version": 1,
            "reason": "restrict REST policy test",
            "request_id": "rest-policy-test",
            "state": "blocked"
        })
        .to_string();

        let denied = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method("PUT")
                    .uri(format!("/memory/{memory_id}/influence"))
                    .header("authorization", "Bearer read-token")
                    .header("content-type", "application/json")
                    .body(Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            response_json(denied).await["error"]["code"],
            "influence_policy_capability_required"
        );

        let updated = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method("PUT")
                    .uri(format!("/memory/{memory_id}/influence"))
                    .header("authorization", "Bearer write-token")
                    .header("content-type", "application/json")
                    .body(Body::from(body.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(updated.status(), StatusCode::OK);
        let updated = response_json(updated).await;
        assert_eq!(updated["policy"]["version"], 2);
        assert_eq!(updated["policy"]["state"], "blocked");
        assert_eq!(updated["updated_by"], "agent:policy-admin");

        let conflict = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .method("PUT")
                    .uri(format!("/memory/{memory_id}/influence"))
                    .header("authorization", "Bearer write-token")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(conflict.status(), StatusCode::CONFLICT);
        let conflict = response_json(conflict).await;
        assert_eq!(conflict["error"]["code"], "policy_version_conflict");
        assert_eq!(conflict["error"]["current_version"], 2);

        let read = app
            .oneshot(
                HttpRequest::builder()
                    .uri(format!("/memory/{memory_id}/influence?namespace=local"))
                    .header("authorization", "Bearer read-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(read.status(), StatusCode::OK);
        assert_eq!(response_json(read).await["policy"]["version"], 2);

        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn blocked_memory_never_crosses_rest_or_workbench_egress() {
        let path =
            std::env::temp_dir().join(format!("ironmem-rest-egress-{}.db", uuid::Uuid::new_v4()));
        let database = db::Database::new(path.to_str().unwrap()).await.unwrap();
        database.migrate().await.unwrap();
        let project = "/tmp/rest-egress";
        let session = db::create_session(&database, project).await.unwrap();
        let memory_id =
            db::insert_memory(&database, project, &session, "blocked-content-marker", None)
                .await
                .unwrap();
        crate::influence::update_memory_policy(
            &database,
            &crate::influence::PolicyPrincipal::local_operator("test"),
            memory_id,
            "local",
            &crate::influence::PolicyMutationRequest {
                expected_version: 1,
                patch: crate::influence::MemoryInfluencePolicyPatch {
                    state: Some(crate::influence::InfluenceState::Blocked),
                    ..Default::default()
                },
                reason: "egress test".into(),
                request_id: "egress-policy".into(),
            },
        )
        .await
        .unwrap();
        let config = crate::config::Config {
            db_path: path.to_string_lossy().to_string(),
            influence: crate::config::InfluenceConfig {
                enabled: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let (embedder, store) = vectorstore::build_semantic(&database, &config).await;
        let app = router(AppState {
            db: database,
            config,
            embedder,
            store,
        });

        for uri in [
            "/context?project=%2Ftmp%2Frest-egress",
            "/api/memories?project=%2Ftmp%2Frest-egress",
        ] {
            let response = app
                .clone()
                .oneshot(HttpRequest::builder().uri(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            assert!(!response_json(response)
                .await
                .to_string()
                .contains("blocked-content-marker"));
        }
        let evidence = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri(format!("/api/memories/{memory_id}/evidence"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(evidence.status(), StatusCode::FORBIDDEN);

        let evaluated = app
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri("/context/evaluate")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "project": project,
                            "purpose": {
                                "request_id": "rest-eval",
                                "namespace": "local",
                                "project": project,
                                "task_type": "answer",
                                "action_risk": "none",
                                "require_source_backing": false
                            }
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(evaluated.status(), StatusCode::OK);
        assert!(!response_json(evaluated)
            .await
            .to_string()
            .contains("blocked-content-marker"));
        let _ = std::fs::remove_file(path);
    }

    #[tokio::test]
    async fn workbench_exposes_evidence_controls_and_simulates_without_mutation() {
        let path = std::env::temp_dir().join(format!(
            "ironmem-workbench-simulation-{}.db",
            uuid::Uuid::new_v4()
        ));
        let database = db::Database::new(path.to_str().unwrap()).await.unwrap();
        database.migrate().await.unwrap();
        let project = "/tmp/workbench-simulation";
        let session = db::create_session(&database, project).await.unwrap();
        let first = db::insert_memory(&database, project, &session, "oauth", None)
            .await
            .unwrap();
        let second = db::insert_memory(&database, project, &session, "passkey", None)
            .await
            .unwrap();
        crate::contradiction::create(
            &database,
            &crate::influence::PolicyPrincipal::local_operator("test"),
            &crate::contradiction::CreateContradictionRequest {
                namespace: "local".into(),
                realm: "project".into(),
                project: Some(project.into()),
                claim_key: "project.auth.mode".into(),
                cardinality: crate::contradiction::ClaimCardinality::Single,
                members: vec![
                    crate::contradiction::ContradictionMember {
                        memory_id: first,
                        stance: crate::contradiction::MemberStance::Competing,
                    },
                    crate::contradiction::ContradictionMember {
                        memory_id: second,
                        stance: crate::contradiction::MemberStance::Competing,
                    },
                ],
                reason: "simulation test".into(),
            },
        )
        .await
        .unwrap();
        let config = Config {
            influence: crate::config::InfluenceConfig {
                enabled: true,
                contradiction_high_risk_mode:
                    crate::config::ContradictionHighRiskMode::RequireConfirmation,
                ..Default::default()
            },
            ..Default::default()
        };
        let (embedder, store) = vectorstore::build_semantic(&database, &config).await;
        let app = router(AppState {
            db: database.clone(),
            config,
            embedder,
            store,
        });
        let evidence = app
            .clone()
            .oneshot(
                HttpRequest::builder()
                    .uri(format!("/api/memories/{first}/evidence"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(evidence.status(), StatusCode::OK);
        let evidence = response_json(evidence).await;
        assert_eq!(evidence["contradiction_sets"].as_array().unwrap().len(), 1);
        assert_eq!(evidence["influence_policy"]["policy"]["version"], 1);
        assert_eq!(evidence["independent_root_count"], 1);

        let simulation = app
            .oneshot(
                HttpRequest::builder()
                    .method("POST")
                    .uri(format!("/api/memories/{first}/influence/simulate"))
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "task_type": "deploy",
                            "intended_action": "release",
                            "action_risk": "high"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(simulation.status(), StatusCode::OK);
        let simulation = response_json(simulation).await;
        assert_eq!(simulation["simulation_only"], true);
        assert_eq!(simulation["confirmation_minted"], false);
        assert_eq!(
            simulation["decision"]["decision"],
            "require_human_confirmation"
        );
        let receipts = sqlx::query("SELECT COUNT(*) AS count FROM memory_influence_events")
            .fetch_one(&database.pool)
            .await
            .unwrap();
        use sqlx::Row;
        assert_eq!(receipts.get::<i64, _>("count"), 1); // evidence view only; simulation is pure
        drop(database);
        let _ = std::fs::remove_file(path);
    }
}
