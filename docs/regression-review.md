# Regression review, June 9 to December 9, 2026

Reviewed 97 non-merge commits through [502abe5](https://github.com/BMC-INC/Iron-mem/commit/502abe59babcd71354bca1f1455570e9a0cb3b5a).
The review includes subjects matching fix, security or harden and the
additional global ranking correction. Each link shows the actual change.
Credit requires an added automated case or new assertion for the corrected
behavior. An existing test passing unchanged earns no credit. Dependency,
build and tooling changes are retained even where a regression is difficult
to simulate.

**20 of 32 candidate changes** include relevant regression checks.
A change can bundle multiple bugs or address the same bug as another change.
This is a commit-level screen, not a precise percentage of individual bugs.
The separate OpenSSF issue-response window does not enter this calculation.

| Revision | Candidate change | Added regression evidence |
| --- | --- | --- |
| [ce7d956](https://github.com/BMC-INC/Iron-mem/commit/ce7d956d7b820ca083da3ad9ffc685390b362b62) | fix(hooks): isolate concurrent Codex chat recordings | Independent concurrent chat summaries in test_codex_hooks.py |
| [0af9e79](https://github.com/BMC-INC/Iron-mem/commit/0af9e79f8a9564cb661e58f3f819e6412d53dec2) | fix: revoke generated context from background workers and decode message inputs | Managed context revocation, cleanup retry and authored message extraction |
| [ec1f636](https://github.com/BMC-INC/Iron-mem/commit/ec1f636d74250370d59ad0b3d3c1dc80fc03ece7) | Release IronMem 0.4.2 security and readiness updates (#57) | Malformed, oversized and extended status responses |
| [a8d40a9](https://github.com/BMC-INC/Iron-mem/commit/a8d40a9984af222a8e9775fe08517e42fdaeb79a) | fix(retrieval): prefer literal topic evidence over unrelated neighbors | Literal topic match beats unrelated semantic neighbors |
| [5e501be](https://github.com/BMC-INC/Iron-mem/commit/5e501bec1c097c20aab4fd381ba91ba847be52d9) | fix(mcp): verify Cloudflare Access identity at the origin | Per-request gateway identity and namespace-scoped diagnostics |
| [3cc8824](https://github.com/BMC-INC/Iron-mem/commit/3cc8824043e047c2d4641213d7d9c7d057736587) | fix(retrieval): rank durable memories ahead of tool activity | Tool activity excluded from facts and ranked below durable decisions |
| [2aeaf35](https://github.com/BMC-INC/Iron-mem/commit/2aeaf3537076d38a7d2e921039c8d93486a982de) | fix(gateway): forward MCP discovery headers | MCP discovery headers survive gateway forwarding |
| [5cbb567](https://github.com/BMC-INC/Iron-mem/commit/5cbb5676aa7565e6e893df51e564313a9986ee83) | Release 0.4.1 with MCP integration checks and security fixes (#56) | Scanner traversal and limits, ambiguous authorization, secret redaction and remote relinking |
| [8ed1b27](https://github.com/BMC-INC/Iron-mem/commit/8ed1b27a2e9cd3c97cc1805534306124e6aa18b9) | fix: verify actual helper delegation in slug-reuse fixture (#54) | Slug helper must actually be called and its result used |
| [8e96a56](https://github.com/BMC-INC/Iron-mem/commit/8e96a5618d95c6036f1d6590943d0eb78b3559fd) | fix: apply Rustls security patch release | No credit |
| [426bbe4](https://github.com/BMC-INC/Iron-mem/commit/426bbe4435462c1cd1efc8ef70a187e67c819932) | fix: distrust compromised emSign certificate chains | No credit |
| [56c39ce](https://github.com/BMC-INC/Iron-mem/commit/56c39ce4fccc7cbba2ffb603de6cb648048a3e41) | Harden IronMem marketplace preparation and fix review findings (#51) | Literal installer paths, explicit provider fallback, SSE bind and wipe confirmation |
| [0ad62ce](https://github.com/BMC-INC/Iron-mem/commit/0ad62cecef45b23419e655ad673634fba4574f92) | Rank global search by relevance; cap recall summary size (#50) | Global search ranks relevant results before recent ones |
| [5219e4c](https://github.com/BMC-INC/Iron-mem/commit/5219e4c8b2ccbf1af8af64177ac9d4e573407bdf) | Harden context, add verified CCR deduplication and atomic incremental snapshots (#46) | Stored content cannot terminate its container or forge a heading |
| [11ac9b5](https://github.com/BMC-INC/Iron-mem/commit/11ac9b56b6d536940d2f1eee7522a0072418f5e5) | fix: stop offline compression pasting transcripts into every session (#45) | Large local summaries remain bounded and retain their expansion pointer |
| [f0578db](https://github.com/BMC-INC/Iron-mem/commit/f0578dbcfc602de1590977bb40dfd428918f52d8) | fix(ci): satisfy Rust 1.98 chunk lint | No credit |
| [23d2cfb](https://github.com/BMC-INC/Iron-mem/commit/23d2cfb21191ff3ad9a487beba32344c60bcd4cc) | fix(sdk): avoid polynomial URL normalization | Trailing slash normalization preserves interior paths |
| [c2c30ae](https://github.com/BMC-INC/Iron-mem/commit/c2c30ae46589a231e05b100c79356c016fb03442) | harden offline recovery canary | No credit |
| [ba84478](https://github.com/BMC-INC/Iron-mem/commit/ba844782ccadf3e47f20154ad148dd243fb4a267) | fix: extract offline facts and procedures | Extract explicit markers and deduplicate offline facts |
| [b80f84d](https://github.com/BMC-INC/Iron-mem/commit/b80f84d9f05dd5b080db561784b1007135268e9d) | fix: extract explicit graph relations locally | New assertions for explicit relation source, target and type |
| [9146b71](https://github.com/BMC-INC/Iron-mem/commit/9146b71bc51b97da8dcd5421632fc6d5ebe03a3d) | fix: restore local-first memory and benchmark integrity | Offline compression without credentials and judge rejection of capacity errors |
| [84a5875](https://github.com/BMC-INC/Iron-mem/commit/84a587510a667ea65ea92ee66018b96556546157) | fix(bench): pass Google environment to launchd | No credit |
| [ae6874d](https://github.com/BMC-INC/Iron-mem/commit/ae6874d75d33b14cae996233e43f80ff7ff0abd0) | fix(bench): detach LongMemEval with launchd | No credit |
| [9b64ed0](https://github.com/BMC-INC/Iron-mem/commit/9b64ed0e8fcf9d236641f42b63797ad354fbdb07) | fix(bench): record detached run exit status | No credit |
| [8f24fea](https://github.com/BMC-INC/Iron-mem/commit/8f24feac6325daaa50d399891b3d042dc4b241cd) | fix(bench): checkpoint LongMemEval progress | Interrupted benchmark resumes and incompatible checkpoint identity fails |
| [17c3eca](https://github.com/BMC-INC/Iron-mem/commit/17c3ecadfc57352631e42dca9006fa541eb032cf) | fix: serialize governance ledger appends | Concurrent ledger appends remain linear |
| [a097de3](https://github.com/BMC-INC/Iron-mem/commit/a097de32f4c2a1c0c6af483fe594b8afe872b3d8) | fix(compliance): don't synthesize default governance meta for purged memories in lineage | No credit |
| [59443fa](https://github.com/BMC-INC/Iron-mem/commit/59443fa062ee3141acb5940a9ba981d70113ed78) | fix: gate OnceLock import behind local-onnx feature (#17) | No credit |
| [2812764](https://github.com/BMC-INC/Iron-mem/commit/2812764b89035a16d3242ad26dfe68753035ce27) | fix: avoid Windows MCP startup stack overflow | No credit |
| [40ab575](https://github.com/BMC-INC/Iron-mem/commit/40ab57560c70f77796691c88caccf914c76000f3) | fix: make MCP stdio test Windows-safe | No credit |
| [fe949a7](https://github.com/BMC-INC/Iron-mem/commit/fe949a76ade68b95c8bc8b9bcab2d36b0213431d) | fix: gate graph fusion for temporal lookups | Temporal questions suppress graph-only hits |
| [1f6ac30](https://github.com/BMC-INC/Iron-mem/commit/1f6ac309d1f62ffa164c0149d30aad83385ffcc8) | fix: use current Anthropic model alias | No credit |
