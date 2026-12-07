# SPEC-028 — Opt-In Error Telemetry for Agent-Assisted Repair

- **Status:** implemented 2026-12-07; upload remains opt-in and no service is bundled.
- **Related:** `SPEC-010` (chronological logs), `SPEC-014` (doctor / diagnostic export), `SPEC-016-R4a/R4b` (structured host errors), `SPEC-019`–`SPEC-027` (capability decisions).
- **Scope:** host-side error answers from `aitools-sync://`, the preload bridge and the CLI export path. This is not a general analytics system and does not replace `SPEC-010`.

## 1. Normative Clauses

### SPEC-028-R1 (Default off, explicit opt-in)

- Error telemetry MUST be disabled by default. No spool directory, file, worker thread or network call exists until an operator explicitly opts in.
- The only built-in opt-in is the environment variable `AITOOLS_ERROR_TELEMETRY=1`. Any other value, including unset, leaves the subsystem off.
- `AITOOLS_ERROR_TELEMETRY_DIR` MAY override the default spool directory (`<app_data>/error-reports` in the desktop runtime). An invalid or unwritable directory MUST fail closed: the host continues without telemetry and MUST NOT fail the user request.
- Enabling telemetry MUST NOT change any plugin-visible answer. It observes the already-produced error, never the payload content.

### SPEC-028-R2 (Event schema and fingerprint)

Every accepted event MUST persist these fields:

| Field | Meaning |
| --- | --- |
| `schema` | `aitools.error.v1` |
| `ts` | UTC RFC 3339 with microseconds |
| `app_version` | Host application version at the failure |
| `commit` | Build commit from `AITOOLS_BUILD_COMMIT` / `GIT_COMMIT`, or `unknown` |
| `os`, `arch` | `std::env::consts` values |
| `name` | Machine-readable error name, e.g. `capability_unavailable` |
| `status` | HTTP-style status code (`403`, `404`, `501`, …) |
| `spec` | SPEC pointer carried by the host answer |
| `reason` | Machine-readable denial/unavailability reason |
| `member` | Calling sync op or shim member |
| `stack` | Redacted stack lines; empty when capture is disabled |
| `is_stub` | `true` when the answer is a structured unimplemented-capability stub (`501` or `capability_unavailable`) |
| `plugin_id_hash` | First 16 hex characters of SHA-256 over the raw plugin id; the raw id MUST NOT appear |
| `surface` | Safe caller label (`sync-protocol`, `host-bridge`, `cli`) |
| `payload_bytes` | Payload size only; no payload keys or values |
| `fingerprint` | First 16 hex characters of SHA-256 over name, status, spec, reason, member and plugin hash |

- The fingerprint MUST be stable across launches and app versions for the same error identity. Stack lines MUST NOT participate, so a changed call path does not create a new group.
- Aggregation by fingerprint happens at export, not by discarding events. A group MUST carry `count`, `first_seen`, `last_seen`, `app_versions`, one sample stack and deduplicated contexts.

### SPEC-028-R3 (Strict redaction)

The spool MUST NOT contain:

- file paths (user home, project, plugin, cache or temp paths);
- user names, host names or machine identifiers;
- clipboard contents, selected text or notification bodies;
- plugin source, payload keys/values or arbitrary telemetry fields supplied by a plugin.

The stack is captured with `std::backtrace::Backtrace`, then each line is sanitized: URLs, e-mail addresses, Windows and POSIX paths are replaced with `<url>`, `<email>` and `<path>`; the process user name and host name are replaced with `<redacted>`; each line is capped at 512 characters and the stack at 20 lines. The `ErrorReport` API accepts only `payload_bytes`; it has no payload, clipboard or source field, so those values cannot enter through this path.

Repository-relative file paths and symbol names MAY appear in the **export hints** (`spec_reference`), because they describe the codebase, not the user's machine.

### SPEC-028-R4 (Local-first spool, bounded and offline)

- The local JSONL spool is the primary store and MUST work with no server. Files are named `errors-<YYYYMMDD>.jsonl`.
- Defaults: 2 MiB per daily file, 20 MiB total, 14-day retention, 60 records per minute globally and 5 per fingerprint per minute. A full daily file drops later records instead of growing without bound.
- Retention pruning MUST never delete the current day's file. Pruning or write failure MUST be logged locally and MUST NOT fail the originating request.
- Disk writes happen on a dedicated worker with a bounded queue (256). A full queue or rate limit increments a dropped counter and returns immediately.
- `ErrorTelemetry::flush()` is bounded to two seconds, so shutdown or tests cannot hang on a stuck disk.

### SPEC-028-R5 (Pluggable upload sink, no default service)

- `ErrorSink` is the only upload extension point. The default is **no sink**: `flush_to_sink` returns `0` and leaves the spool untouched.
- A sink receives already-redacted events. A failed delivery MUST leave every local byte in place for an offline retry; a successful batch advances a per-file byte cursor in `sink-cursor.json`, preventing duplicates without deleting the offline copy.
- The host MUST NOT ship a default endpoint, API key or background uploader. Operators may inject a sink programmatically; the CLI never uploads.

### SPEC-028-R6 (Agent-consumable export)

`aitools doctor --export-errors --since 24h` MUST produce a JSON package with schema `aitools.error-export.v1`:

- window (`since`, `until`) and totals (`total_events`, `total_groups`, `skipped_lines`);
- groups sorted by count, then last occurrence;
- per group: `fingerprint`, `count`, first/last timestamps, app versions, error identity, `member`, `is_stub`, plugin hash, sample stack, contexts and `spec_reference`;
- `spec_reference` contains the SPEC document, likely affected repository files and symbols, and a next-step sentence that names the affected member.

`--out <path>` writes the package; without it the JSON is printed to stdout. `--errors-dir` defaults to `<log-dir>/../error-reports`, matching the desktop layout. Supported windows are `<n>m`, `<n>h` and `<n>d`; zero, negative, unitless or malformed values MUST be rejected.

### SPEC-028-R7 (Non-blocking and fail-open for the request path)

- Recording MUST never block, panic or turn a successful plugin operation into a failure.
- A malformed spool line is skipped at export and counted in `skipped_lines`; it MUST NOT abort the whole export.
- A missing spool directory is an empty export, not an error. A read/write failure is reported to the CLI caller, and on the host side only logged.

### SPEC-028-R8 (Integration and traceability)

- `PluginSessionManager::exec_sync_op_with_caller` is the single observation point. Every `SyncOpError` returned by the dispatcher is recorded once with the raw plugin id hashed inside the telemetry module.
- Permission failures, unknown ops, capability `501` stubs and ordinary host errors use the same event schema. `ErrorReport` never receives the payload value.
- The desktop runtime calls `init_from_env` with `<app_data>/error-reports`; without `AITOOLS_ERROR_TELEMETRY=1` this returns `None` and no directory is created.
- Traceability:
  - `spec_028_r1_disabled_config_creates_no_spool_and_accepts_nothing`
  - `spec_028_r2_event_has_required_fields_and_stable_redacted_fingerprint`
  - `spec_028_r3_redaction_removes_paths_users_hosts_urls_and_email`
  - `spec_028_r4_rate_limit_and_size_cap_keep_the_spool_bounded`
  - `spec_028_r4_daily_file_size_cap_drops_overflow_instead_of_growing`
  - `spec_028_r5_sink_is_optional_and_failure_keeps_the_offline_spool`
  - `spec_028_r6_export_groups_by_fingerprint_with_repair_hints`
  - `spec_028_r6_parse_since_accepts_minutes_hours_days_and_rejects_garbage`
  - `spec_028_r6_doctor_export_errors_emits_agent_package`
  - `spec_028_r8_sync_errors_record_member_spec_and_hashed_plugin`

## 2. Deliberate Non-Goals

- No automatic repair, code modification or issue filing. The export only gives an agent evidence and pointers.
- No remote collection, crashpad, session replay, screen capture, clipboard capture or plugin source upload.
- No per-user identifiers or install IDs. The only stable pseudonym is the hashed plugin id.
- No UI toggle yet. Enabling requires an environment variable; a settings toggle must add the same explicit consent before it lands.
- No unbounded retry or background uploader. Sinks are caller-driven.

## 3. Verification

- Fixture tests use temporary directories only; no real profile, plugin directory or user data is read or written.
- The full gate results are recorded in the implementation status below after the workspace run.

### Implementation & Verification Status (2026-12-07)

Implemented in `crates/aitools-telemetry/src/errors.rs`; integrated at `PluginSessionManager::exec_sync_op_with_caller` and `src-tauri/src/desktop_runtime.rs`; exported through `aitools doctor --export-errors`. `crates/aitools-telemetry/build.rs` records `AITOOLS_BUILD_COMMIT` from `git rev-parse --short=12 HEAD` (or `unknown` when no repository is present).

- `cargo test -p aitools-telemetry --lib`: **18 passed / 0 failed** (11 existing `SPEC-010`/`SPEC-014` tests plus 7 new `SPEC-028` unit tests, including one strict daily-file size cap test).
- New CLI command: `aitools doctor --export-errors [--since 24h] [--errors-dir <dir>] [--out <path>]`; `--export-errors` without `--out` prints the package.
- Full workspace gate after this change: `cargo test --workspace --no-fail-fast` **449 passed / 2 failed / 0 ignored** across 55 result blocks. The two failures are the same pre-existing `HEAD` failures: `spec_016_r7_tray_quit_signals_only_the_verified_owner` and `spec_015_r2_pure_rust_quickjs_node_compat_runs_real_ztools_without_node`. Before this change the same gate was **439 passed / 2 failed**.
- `cargo clippy --workspace --all-targets -- -D warnings`, `cargo fmt --all --check` and `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` all exit 0. Renderer `svelte-check` 0 errors/0 warnings, `vite build` exit 0, Node tests **47/47**, `@aitools/sdk` type-check exit 0.
- Fixture tests use temporary directories; no real profile, installed plugin directory, clipboard or user file is read or written.
- The host worker and spool are disabled unless `AITOOLS_ERROR_TELEMETRY=1`. No upload endpoint exists in the repository.
