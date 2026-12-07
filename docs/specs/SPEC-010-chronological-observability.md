# SPEC-010: Chronological & Continuous Log Management

- **Status:** Active
- **Version:** 1.0.0
- **Owner Crate:** `crates/aitools-telemetry`

## 1. Strict Chronological Ordering & Schema

- **SPEC-010-R1 (Monotonic Sequence + Microsecond Timestamp):** Every log record emitted by Rust crates, Tauri IPC handlers, QuickJS workers, Wasm plugins, or bridged Webview consoles MUST receive:
  - `seq`: Process-wide strictly increasing `u64` (`AtomicU64`) assigned at emission time.
  - `ts`: UTC RFC 3339 timestamp with microsecond precision (`YYYY-MM-DDTHH:MM:SS.ffffffZ`).
  - `level`: `TRACE` | `DEBUG` | `INFO` | `WARN` | `ERROR` | `FATAL`.
  - `trace_id`: Inherited from active `tracing` span (e.g., `wake-<ulid>` or `agent-<ulid>`).
  - `source`: Rust module path or webview label (`main`, `plugin-<id>`).
  - `plugin_id`: Optional plugin identifier.
  - `duration_us` & `perf_anomaly`: Set automatically when a measured span closes and exceeds `SPEC-000` P99 budgets.

- **SPEC-010-R1a (Wake phase diagnostics):** When TRACE is explicitly enabled for `aitools_native::live_context`, persist `wake_frontmost_lookup`, `wake_ax_snapshot`, and `wake_clipboard_text` close records at `DEBUG` with correlation fields and elapsed duration even though these individual phases have no separate latency budget. They MUST NOT be reported as budget anomalies or include captured context. Traceability: [`spec_010_r1a_records_unbudgeted_wake_phases_without_content`](../../crates/aitools-native/src/live_context.rs).

## 2. Continuous Persistence, Rotation & Crash Safety

- **SPEC-010-R2 (Continuous JSONL Append):** Records MUST stream asynchronously to `<app_data_dir>/logs/aitools-YYYY-MM-DD.jsonl` in JSON Lines format without blocking UI or hotkey threads.
- **SPEC-010-R2a (Nonblocking wake span persistence):** Closing `pre_focus_capture`, `wake_to_paint`, or an opt-in R1a wake phase MUST enqueue the already correlated and scrubbed record without taking either the file-writer lock or the log-ring lock on the hotkey thread. A single worker with a bounded queue persists those records; overload does not block the producer and records the dropped count separately. Explicit flush, export, and desktop shutdown MUST drain previously accepted wake records. Panic flush uses the bounded wait in R4. Ordinary events keep their existing immediate-visibility behavior; this clause does not claim that all of R2 is implemented. Traceability: `spec_010_r2a_wake_close_does_not_wait_for_the_writer`, `spec_010_r2a_wake_queue_overflow_is_counted_and_flush_drains` in [`wake_write_tests.rs`](../../crates/aitools-telemetry/src/wake_write_tests.rs).
- **SPEC-010-R3 (Rolling Retention):** Active log files MUST rotate immediately upon reaching **20 MB**. Background cleanup MUST prune rotated files older than **7 days** or whenever total log directory size exceeds **150 MB** (deleting oldest files first).
- **SPEC-010-R4 (Panic Hook Flush):** `aitools-telemetry` MUST install a `std::panic::set_hook` wrapper. With a healthy writer it MUST wait for the worker to persist earlier accepted wake records and a scrubbed `FATAL` entry (including panic payload and location), then flush before calling the previous hook. If the worker is unavailable, the panic originates in the worker, or the writer cannot finish within a one-second wait budget, the previous hook MUST still run; persistence is best effort in that case. Traceability: [`spec_010_r4_panic_hook_drains_or_defers_to_previous_hook`](../../crates/aitools-telemetry/src/wake_write_tests.rs).

## 3. Secret Redaction & Chronological Export

- **SPEC-010-R5 (Mandatory Secret Scrubbing):** Before persisting to disk or exporting, the redactor MUST mask API keys (`sk-*`, `AIza*`, `ghp_*`, `xoxb-*`), HTTP `Bearer` tokens, and URL userinfo (`https://user:pass@host`) with `[REDACTED]`. When `redact_clipboard` is enabled (default `true`), clipboard text fields are replaced with `<redacted:len=N>`.
- **SPEC-010-R6 (Chronological Timeline & Diagnostic Zip Export):** `aitools-telemetry` MUST support exporting a user-selected time range or `trace_id` into:
  1. `timeline.log`: Human-readable single-file chronological stream sorted ascending by `seq`.
  2. `aitools-diag-<timestamp>.zip`: Archive containing `events.jsonl`, `timeline.log`, and `summary.json` (record counts, error counts, and latency anomaly summary).

## 4. Implementation & Verification Status (Updated 2026-11-19)

- **Status:** Implemented in `crates/aitools-telemetry/src/lib.rs` (fixed `E0716` borrow lifetime in `ChronologicalJsonlLayer::on_close`):
  - `SPEC-010-R1`: Verified by `spec_010_r1_strictly_increasing_seq_order`.
  - `SPEC-010-R5`: Verified by `spec_010_r5_redacts_secrets_and_clipboard`.
  - `SPEC-010-R6`: Verified by `spec_010_r6_exports_chronological_timeline_and_zip_bundle`.
  - `SPEC-010-R3` / `SPEC-010-R4`: Implemented (`RollingJsonlWriter`, 20 MB rotation / 7-day / 150 MB retention, `install_panic_hook`). R2 remains partial: ordinary event writes are synchronous; R2a covers wake span close.

- **R1a implemented and tested (2026-11-19):** The synthetic regression in `aitools-native` first failed on missing `wake_clipboard_text`, then passed with opt-in TRACE spans stored at DEBUG with correlated duration and empty fields. These records are diagnostic and have no separate anomaly budget.

- **R2a source regression (2026-11-19):** With the JSONL writer held, the original subscriber failed with `wake close waited for the disk writer lock`. After introducing the 128-slot wake queue, `cargo test --offline -p aitools-telemetry` passed **9/9** (including 129 accepted records and an exact count of 7 dropped records), and `cargo test --offline -p aitools-native --lib spec_010_r1a` passed **1/1**. This is lock isolation and flush evidence, not a signed-package latency benchmark or acceptance.

- **R4 subprocess regression (2026-11-19):** The original hook did not reach its previous hook when invoked while holding the writer lock; the parent terminated the test child at five seconds. With the bounded drain, a healthy child persisted all 32 accepted wakes and a scrubbed `FATAL` entry before the previous hook terminated it without unwinding; a writer-locked child also reached its previous hook. The telemetry suite passed **10/10** (1.06 s). This tests the installed hook in a child, not abort behavior in the signed app.

- The first parallel workspace run exposed a stale assumption in the R1a test: it read the nonblocking ring before the wake writer had processed the phase. R1a now asserts flushed JSONL through `query_records`; it does not force a drain on the wake thread.

- **R1a test-filter isolation (2026-12-02; verified, independent review pending):** A workspace run with inherited `RUST_LOG=warn` failed with `missing span wake_clipboard_text`. The exact test reproduced this both alone and in a serial native-package run; removing `RUST_LOG` or explicitly enabling its TRACE target passed. `TelemetryConfig.default_filter` is a fallback, so production correctly honors the environment filter. The regression now runs its unchanged span/content assertions in an exact-filtered child of the same test binary with child-only `RUST_LOG=info,aitools_native::live_context=trace`, a dedicated recursion marker, a 10-second execution bound, a 64-KiB captured-output check and an explicit one-test-passed assertion. The parent does not mutate shared environment or install a subscriber for other tests. Exact runs under warn/unset/trace each passed **1/1**; native-package runs under warn and unset with default/serial execution, plus explicit TRACE with default execution, each passed **32/32**. This fixes a test precondition, not runtime TRACE opt-in behavior, persistence semantics or latency budgets. The five `sandbox_extension_consume` warnings appeared in both red and green package runs and remain unattributed. `cargo clippy -p aitools-native --all-targets -- -D warnings`, native format and diff checks passed. Local red/green matrices and logs: `/tmp/aitools-telemetry-diagnosis/`.

- **Workspace gate (2026-11-19):** `cargo test --offline --workspace` **159/159** (23 result targets); feature-enabled `cargo clippy --offline --workspace --all-targets --features aitools-desktop/transient-host-experiment -- -D warnings`, `cargo fmt --all --check`, and `git diff --check` passed. Signed-package results are recorded separately.
