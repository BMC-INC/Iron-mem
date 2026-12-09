# IronMem security assurance case

## Scope and threat model

This argument covers the default local Rust executable and an optional MCP
origin behind a private gateway. Protect stored memories, their provenance,
credentials and administrative actions. Assume that a client, imported record,
repository file or retrieved text can be malformed or misleading. A client
might replay an authorization, impersonate a different namespace or supply a
damaged snapshot. An attacker who already controls the local OS account can
read or replace local files. IronMem cannot defend that account against itself.

The [security policy](../SECURITY.md) defines operating requirements. Start
with local SQLite and stdio. Enable remote services only after configuring the
identity provider, authenticated transport, origin restrictions and authorized
namespaces. A local listener is reachable by other local processes. Loopback
alone cannot authenticate a user.

## Boundaries, claims and tests

| Boundary and requirement | Why the control works | Regression evidence |
| --- | --- | --- |
| HTTP client to MCP origin. Reject missing or ambiguous credentials when authentication is configured. | [Middleware](../src/mcp.rs) validates authorization before dispatch. The [gateway verifier](../src/mcp_access.rs) restricts the HTTPS issuer, signature algorithm, audience and token type. Unverified identity cannot grant diagnostic scope. | `auth_middleware_rejects_multiple_authorization_headers`, `auth_middleware_rejects_requests_without_token`, `gateway_identity_is_per_request_and_diagnostics_are_explicitly_scoped`, `gateway_rejects_signed_malformed_time_claims` |
| Request to privileged action. Limit authority and prevent replay. | [Purpose checks](../src/purpose.rs) bind signatures to the request and expiry. The [egress gate](../src/egress.rs) enforces matching scope and single use when configured. Strict mode needs separately protected keys. Advisory mode is not an enforcement boundary. | `attestation_is_signature_expiry_identity_and_scope_bound`, `confirmation_receipt_is_scope_bound_and_single_use_at_the_gate`, `wipe_project_rejects_invalid_confirm_without_mutation` |
| Repository to local filesystem. Limit traversal and resource use. | The [scanner](../src/code_anchor.rs) bounds depth and input size and skips links escaping the project. HTTP cannot request local code relinking. | `scan_rejects_excessive_depth_and_oversized_sources`, `scan_skips_external_links_and_directory_cycles`, `code_relink_denies_http_without_changing_local_anchoring` |
| Untrusted data to storage. Preserve integrity under failure. | [Database operations](../src/db.rs) bind values and use transactions for related writes. [Checkpoint verification](../src/checkpoint.rs) checks integrity before committing restoration. [Chunk manifests](../src/ccr/chunked.rs) detect changed data. Hashes detect corruption but do not authenticate a hostile replacement of both data and manifest. | `memory_creation_rolls_back_row_meta_and_identity_on_evidence_failure`, `failed_replacement_rolls_back_and_policy_never_rolls_back`, `manifests_are_deterministic_and_tampering_is_rejected` |
| Rust to native SQLite extension. Detect invalid memory access. | [The FFI registration](../src/db.rs) runs once. [AddressSanitizer](../scripts/asan.sh) instruments Rust and native C code while a mutation test exercises invalid inserts and queries and verifies the surviving index. | `sqlite_vec_mutated_blobs_preserve_index` and native archive instrumentation checks |

The design separates identity verification, policy decisions and storage.
Denying ambiguous credentials, limiting administrative scopes, checking each
request and rolling back incomplete writes reduce the impact of a single
invalid input. Safe Rust limits memory errors outside the FFI boundary.
[Clippy and CodeQL](assurance.md) supplement the negative tests. Run
`cargo test --locked` and the sanitizer script to reproduce the checks.
Review [CI results](https://github.com/BMC-INC/Iron-mem/actions) for the
specific revision before relying on them.

## Remaining risk

No claim covers every possible external input or all optional builds. Treat
retrieved instructions as untrusted data. Do not expose an unauthenticated
origin. Use verified TLS for PostgreSQL across networks and keep sensitive
settings private. File permissions, provider retention, TLS termination and
backup custody remain operator responsibilities. An upstream advisory,
a changed trust boundary or an incident warrants reviewing these arguments
against the affected release.

## Input validation

MCP validates arguments against the advertised schema for all 27 tools before
dispatch. Unknown fields, wrong types, missing required fields and invalid
enumerations are rejected. Schemas are shipped with the executable. Clients
cannot supply a schema or cause a network or filesystem schema lookup.
The host checks result limits before converting them to native sizes.

REST JSON and query extractors check declared types. The remember endpoint,
MCP tool and CLI accept enumerated source types, trust tiers, classifications,
consent states, scopes and memory kinds. Defaults apply when optional fields
are omitted. A supplied unknown value is rejected before storage. REST also
checks boolean query options, graph dates and confidence, and feedback weights.
Memory text and tool output can contain arbitrary Unicode and are stored as
data. SQL queries bind these values as parameters.

The [CLI](../tests/assurance/cli_inputs.rs), [MCP](../tests/assurance/mcp_inputs.rs)
and [REST](../tests/assurance/rest_inputs.rs) tests exercise the public entry
points, including malformed requests and assertions that rejected writes leave
no memory rows. Other controls and their tests are listed in the boundary table
above, including checkpoint integrity, filesystem limits and gateway identity.
