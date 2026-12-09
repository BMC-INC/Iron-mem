# Testing and analysis evidence

The [Assurance runs](https://github.com/BMC-INC/Iron-mem/actions/workflows/assurance.yml)
show the commit, event, logs and results. Check the result for the revision in
question. A scheduled job can be delayed or skipped. A push checks its tip,
which can include several commits.

## Scope and interpretation

The default Rust executable contains the CLI, MCP handlers, HTTP service and
workbench backend. The [workflow](../.github/workflows/assurance.yml) checks
formatting and runs all-target Clippy with warnings denied on every push, on
pull requests to main and daily at 08:53 UTC. It explicitly checks pointer
alignment, pointer-to-reference transmutes and undocumented unsafe blocks.
GitHub CodeQL separately checks common security defects. Review findings
before release and add regression cases for confirmed defects.

Coverage and AddressSanitizer run on pull requests to main, main pushes, daily
and by manual dispatch. For [test_most](https://www.bestpractices.dev/en/criteria/0?details=true#0.test_most)
we use a strict majority as the floor for measurable outcomes. The criterion
also concerns inputs and behavior.

* **Branches.** The job summary counts both outcomes of each LLVM-reported
  condition under src, merging identical source spans across instantiations.
  The [reporter](../scripts/coverage.py) removes test-only Rust items and
  the test-only e2e module. An empty report or at most 50% fails the job.
  The same majority gate applies to mapped function and closure entries,
  counted by the location of their first source region. Entries without
  source regions cannot be classified. These counts complement behavior tests.
  Download the raw JSON artifact for the LLVM totals, which include inline tests.
  Rust nightly branch instrumentation is experimental. It does not model every
  implicit error path or every match arm.
* **CLI.** The [parser inventory](../tests/assurance/cli_inputs.rs) walks
  every leaf, supplying declared arguments, rejecting unknown flags and checking
  invalid limits. It counts shared options per command and global config once.
  Parsing alone does not exercise a command's effects. The separate
  [process test](../tests/cli_lifecycle.rs) checks persistence, scoped search,
  graph queries, maintenance previews, lineage and deletion in a temporary store.
* **MCP.** The [dispatch matrix](../tests/assurance/mcp_inputs.rs) checks
  successful results against the live tool list. It requires more than half
  of tools and top-level argument slots. Repeated names on different tools
  count separately. The full schema snapshot alone earns no coverage credit.
* **HTTP.** The [router matrix](../tests/assurance/rest_inputs.rs) exercises
  66 of 114 top-level fields declared on 27 Request and Query structs in
  [server.rs](../src/server.rs). The counts are a manual inventory. Session
  start, event, remember and feedback contribute 27 fields. Memories, context,
  skim, graph, graph window, projects, sessions, corrections, snapshot list,
  sync export, evidence and influence contribute 35. Reflection and dream
  share four tested fields, counted once. Path parameters, headers, nested
  payloads and imported types are outside this count.
* **Behavior.** The suite also tests capture and compression, exact expansion,
  retrieval quality, authorization and denial, temporal assertions, graph
  history, retention, snapshot corruption, recovery and synchronization.
  The [platform workflow](../.github/workflows/rust.yml) runs PostgreSQL,
  SDK, installation, evaluation and recovery checks separately.

The Rust percentage excludes optional ONNX/GPU builds, native libraries,
browser JavaScript, gateway, SDKs and installer scripts. It is not a Silver
statement-coverage measurement. The input inventories measure supplied fields,
not all possible values or combinations.

## Reproduce

Use the pinned nightly, Python dependencies and cargo-llvm-cov version in
the workflow. Run from the repository root with DATABASE_URL unset.

```sh
cargo test --locked
cargo test --locked --bin ironmem -- input_ --nocapture
scripts/measure-coverage.sh
scripts/asan.sh
```

The [measurement script](../scripts/measure-coverage.sh) combines default
tests, the deterministic evaluation and [offline CLI workflows](../scripts/test_offline_workflows.py).
The latter use a disposable home, an isolated database and a private credentials
file on Linux or macOS. They exercise recovery after a governed wipe, archived
transcript backfill, graph edits, conflicting claims, policy version checks,
scheduler shutdown and anonymous MCP rejection. The synthetic LoCoMo inputs
check retrieval, checkpoint resumption and the full-context path in dry-run
mode. They do not measure model accuracy. The REST worker test uses a loopback
embedding fixture and checks retrieval across two namespaces without cloud keys.

A [loopback TLS test](../scripts/test_tls_rejection.py) generates a temporary
self-signed certificate for 127.0.0.1 using OpenSSL. It checks that the HTTPS
embedding client and PostgreSQL in verify-full mode abort the handshake before
application data is exchanged. Neither test contacts a hosted service.

Set IRONMEM_TEST_POSTGRES_URL only
for a disposable PostgreSQL database to include three additional tests, as
in CI. The [statement estimator](../scripts/statement_coverage.py) maps Rust
let declarations and expression statements to execution counts using LLVM
segments and UTF-8 byte positions. Unmapped statements count as misses.
Test-only items are excluded. Tail expressions without a statement node and
macro expansions are not expanded into independent statements. Counts are
an estimate and cannot establish coverage for the entire multilingual project.

On x86 macOS use upstream Clang matching Rust's LLVM major for CC and CXX
and set SDKROOT with xcrun. Apple Clang requires a different sanitizer runtime.
If the nightly exporter crashes, use the stable llvm-cov binary via LLVM_COV
and the nightly llvm-profdata via LLVM_PROFDATA as in CI.

The [sanitizer script](../scripts/asan.sh) instruments Rust target code and C
compilation and checks for ASan report references in each expected archive.
Prebuilt standard libraries and assembly are outside that guarantee. The
sqlite_vec_mutated_blobs_preserve_index test exercises automatic extension
registration on fresh connections. It varies six vector dimensions and six
invalid lengths per dimension, checks both insert and nearest-neighbor rejection,
then verifies the original row remains searchable. This is deterministic input
mutation with assertions. A passing run cannot exclude defects on untested paths.


## Gateway verification and dependency review

The gateway verifies signed access tokens using jsonwebtoken with AWS-LC.
The [gateway regression](../src/mcp_access.rs) exercises valid signed tokens,
malformed time fields, expired tokens and tokens that are not yet valid.
The sanitizer job also checks the AWS-LC crypto archive for instrumented C code.
The six-archive measurements below predate that dependency change.

When reviewing dependencies, check [Dependabot](https://github.com/BMC-INC/Iron-mem/security/dependabot)
and compare the registry packages in Cargo.lock, sdk/typescript/package-lock.json
and deploy/cloudflare-gateway/package-lock.json against the
[OSV batch API](https://google.github.io/osv.dev/post-v1-querybatch/).
Use the exact name, version and ecosystem for each package, including optional
and development packages. Review any bundled native components separately.
Confirm the affected version range, distinguish maintenance notices from
vulnerabilities, and verify the fix with a regression test where practical.
For the gateway, run `npm ci` and `npm run check` in deploy/cloudflare-gateway.
The Miniflare override can be removed when its own ws pin includes the fix
for [GHSA-37g9-w4hg-h9qr](https://github.com/advisories/GHSA-37g9-w4hg-h9qr).

## Local verification on December 9, 2026

The x86_64 macOS default-feature run used rustc nightly 913e4bea8,
cargo-llvm-cov 0.8.5 and the stable Rust 1.99 LLVM exporter. It passed 350
unit tests and two process tests. Three PostgreSQL tests passed separately
on an isolated PostgreSQL 16 cluster. A timing benchmark remained ignored.
The CLI parser exercised 59 leaf commands and 231 fields. MCP dispatched
15 of 27 tools with 68 of 110 fields. The REST matrix above passed.
A separate AddressSanitizer run with upstream Clang 22 passed all 350 active
unit tests including malformed vector insertions and searches. All six native
archive checks passed. The deterministic evaluation passed 72/72 cases. The Python reliability
suite passed 15/15 tests. Linux results are reported independently in CI.

### Default-feature Rust branch outcomes

| File | Hit | Total | Percent |
| --- | ---: | ---: | ---: |
| access.rs | 14 | 20 | 70.00% |
| access_mutations.rs | 6 | 6 | 100.00% |
| activity.rs | 12 | 20 | 60.00% |
| assertions.rs | 45 | 60 | 75.00% |
| auto_dream.rs | 0 | 6 | 0.00% |
| bench.rs | 18 | 76 | 23.68% |
| ccr/chunked.rs | 14 | 26 | 53.85% |
| ccr/detect.rs | 38 | 52 | 73.08% |
| ccr/dict.rs | 9 | 12 | 75.00% |
| ccr/mod.rs | 13 | 18 | 72.22% |
| checkpoint.rs | 80 | 128 | 62.50% |
| code_anchor.rs | 14 | 38 | 36.84% |
| compliance.rs | 23 | 34 | 67.65% |
| compress.rs | 102 | 182 | 56.04% |
| config.rs | 11 | 22 | 50.00% |
| context.rs | 14 | 22 | 63.64% |
| contradiction.rs | 16 | 30 | 53.33% |
| corrections.rs | 21 | 36 | 58.33% |
| db.rs | 227 | 346 | 65.61% |
| density.rs | 2 | 8 | 25.00% |
| diagnostics.rs | 23 | 36 | 63.89% |
| egress.rs | 67 | 92 | 72.83% |
| embedder.rs | 11 | 28 | 39.29% |
| embedding_codec.rs | 2 | 2 | 100.00% |
| eval.rs | 48 | 96 | 50.00% |
| expansion.rs | 10 | 16 | 62.50% |
| governance.rs | 11 | 14 | 78.57% |
| hooks.rs | 44 | 66 | 66.67% |
| influence.rs | 50 | 76 | 65.79% |
| local_extractor.rs | 36 | 54 | 66.67% |
| main.rs | 49 | 228 | 21.49% |
| mcp.rs | 61 | 90 | 67.78% |
| mcp_access.rs | 21 | 42 | 50.00% |
| metrics.rs | 12 | 14 | 85.71% |
| observer.rs | 13 | 24 | 54.17% |
| profile.rs | 8 | 12 | 66.67% |
| provider.rs | 83 | 144 | 57.64% |
| purpose.rs | 34 | 56 | 60.71% |
| recovery.rs | 18 | 38 | 47.37% |
| reflection.rs | 10 | 60 | 16.67% |
| retrieval.rs | 290 | 462 | 62.77% |
| server.rs | 36 | 92 | 39.13% |
| snapshot.rs | 6 | 10 | 60.00% |
| storage.rs | 6 | 30 | 20.00% |
| strutil.rs | 14 | 14 | 100.00% |
| sweep.rs | 12 | 42 | 28.57% |
| sync.rs | 1 | 2 | 50.00% |
| vectorstore.rs | 10 | 16 | 62.50% |
| working_set.rs | 25 | 36 | 69.44% |
| **Total** | 1690 | 3034 | **55.70%** |

Excludes test-only items and src/e2e.rs. Each condition contributes two outcomes.

Production function and closure entries: 1756/2444 (71.85%).

## Additional review evidence

The [six-month regression review](regression-review.md) links candidate fixes
to automated regression cases and explains the difference between counting
commits and counting bugs. For executable hardening, inspect the native binary
with `otool -hv target/release/ironmem` on macOS. The December 9 x86_64
optimized build for the first assurance change had the PIE flag, allowing
the loader to randomize the executable address. Other targets need independent
verification. The [security assurance case](security-assurance.md) explains
the enforcement boundaries and remaining risks.

### Checking registry packages and build stability

Run `python3 scripts/check-advisories.py` with Python 3.11 or newer and curl.
It sends registry names and versions to OSV. The job runs with the coverage
checks and reports informational advisories for chrono, number_prefix, paste
and pin-utils. Only those four exact version and advisory combinations are
recognized as reviewed maintenance notices. Any new match requires review.
On December 9 the dependency update yielded 575 distinct Cargo and npm
registry versions with those four maintenance notices. This inventory does
not cover system libraries, independent native code embedded upstream
without a registry entry or tools installed outside the lockfiles.

For a same-machine repeatability check on macOS or Linux, first populate
the Cargo cache with `cargo build --locked`. Run
`scripts/check-repeatability.sh` in a Git checkout with shasum available.
It performs two offline builds at the same path, removing only its own
temporary build directory between them, prints SHA-256 values and compares
every byte. The check uses the default feature set with incremental compilation
and debug information disabled. It does not compare packaged release archives,
different compilers or different operating systems.

On December 9, 2026 two clean x86_64 macOS builds with the same stable Rust
toolchain compared byte-for-byte equal. Both SHA-256 digests were
`da729ea4093c9ef7f14993da9562693289beac3965dc8d0708ec75c76a7525ec`.
This digest identifies the local comparison pair only. It is not a release
checksum. A separate optimized build passed binary staging, byte comparison,
version and removal checks. The updated local measurement with PostgreSQL
and the evaluation included gave 1,703/3,034 branch outcomes, 1,762/2,444
function and closure entries and an estimated 4,641/6,420 statements (72.29%).
The updated sanitizer run passed 351 unit tests and verified all seven native
archive families including AWS-LC.

### Offline workflow expansion, December 9, 2026

The expanded macOS run passed 354 active unit tests, three process integration
tests, three separate PostgreSQL cases and 72 deterministic evaluations.
It measured 2,183/3,564 branch outcomes (61.25%), 2,487/3,124 function and
closure entries (79.61%) and an estimated 5,243/6,479 statements (80.92%).
The denominator includes 90 unmapped statements as misses. These are
default-feature Rust results. Use the workflow log for the Linux measurement.
