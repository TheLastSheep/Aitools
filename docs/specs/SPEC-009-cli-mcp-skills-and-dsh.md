# SPEC-009: Official CLI, MCP Bridge, Skills Ecosystem & DSH Harness

- **Status:** Active
- **Progress:** [2026-12-08 stage summary](../progress/2026-12-08-00-stage-summary.md)
- **Version:** 1.1.0
- **Owner Crates:** `crates/aitools-cli`, `packages/dsh-ui`

## 1. Official Developer CLI (`aitools`)

- **SPEC-009-R1 (Scaffolding & Lifecycle Commands):** The `aitools` CLI binary MUST provide:
  - `aitools plugin init <name> --template <native-ui|rust-wasm|hybrid|legacy-compat>`
  - `aitools plugin dev`: Watches source files, hot-reloads the plugin inside a running `aitools` host over local IPC, and opens the DSH inspector.
  - `aitools plugin audit`: Validates `aitools.manifest.json`, checks declared permissions against static imports, verifies bundle size, and validates `SKILL.md` frontmatter.
  - `aitools plugin pack --sign <key_path>`: Produces a deterministic `.atp` (or `.ztp`) archive with an Ed25519 signature manifest.
  - `aitools logs export`: Exports chronological logs or diagnostic `.zip` bundles (`SPEC-010`).

- **SPEC-009-R1a (Legacy import-chain fidelity):** A packed `.atp`/`.ztp` archive MUST be treated as file bytes only, and the import path MUST NOT claim metadata parity. Three differences are recorded rather than hidden: (1) Unix executable bits do not survive pack/import and the imported file is non-executable; (2) empty directories are omitted from the archive and therefore do not exist after import; (3) a symlink is dereferenced at pack time and lands as a regular file carrying the target's bytes. This is an archive-format limitation, not a security guarantee: the host does not execute archived paths directly. Importing a plugin directory directly (without an archive) is a different path and keeps its stated behavior — it writes 0755 for files that held executable intent and 0644 otherwise, and it refuses symlinks inside the plugin root. Traceability: `spec_009_r1_atp_pack_does_not_preserve_exec_bits_empty_directories_or_links` (`crates/aitools-cli/src/lib.rs`). SPEC-012-R7b adds same-source real-CLI comparisons, not a new discovery or a packer redesign: `spec_012_r7b_cli_same_source_directory_and_atp_metadata` and `spec_012_r7b_cli_same_source_symlink_directory_refusal_and_atp_materialization` (`crates/aitools-cli/tests/legacy_import.rs`), including read-only source hash/mode checks, preserved directory-path empty directories, inert `ATTOOLS-SIGNATURE.json` and non-execution. Results and limits belong in the [2026-12-08 import-boundaries report](../progress/2026-12-08-02-import-boundaries.md).

## 2. Bidirectional Model Context Protocol (MCP)

- **SPEC-009-R2 (MCP Client Host):** `aitools` reads `<app_data_dir>/mcp_servers.json` and connects to external `stdio` or Streamable HTTP MCP servers, registering discovered tools into `aitools-ai::ToolRegistry` (`SPEC-007-R5`) with default `Tier2DestructiveOrExternal` HITL protection unless overridden by user policy.
- **SPEC-009-R3 (MCP Server Mode):** `aitools mcp serve --transport <stdio|http>` exposes installed `aitools` plugins, pre-focus context readers, and safe OS actions as standard MCP tools so external agents (Claude Code, Gemini CLI, Cursor) can drive `aitools`.

### SPEC-009-R3a — Truthful, fail-closed local execution (2026-12-08)

The current stdio adapter MUST NOT interpret caller-supplied `params.approved` as human authorization. Every registered tool call with a valid call envelope still passes through the host `PolicyGuard`; until a trusted approval channel exists, a request cannot grant itself Tier-1 or Tier-2 access. Even after policy permits a call, a registered tool without a real local executor MUST return `isError: true` (`unsupported_capability`), never an `Executed` placeholder.

The first executable stdio surface is deliberately limited to `text.json_format`, `text.base64_encode`, and `text.base64_decode`, reusing `aitools-toolkit` without file, clipboard, network or subprocess access. `tools/list` MUST advertise only those actually backed by these executors, not the desktop OS defaults or a Top-K subset masquerading as the catalog. Inputs require exactly one string field, `input`, bounded to 64 KiB UTF-8; output is bounded to 256 KiB UTF-8, with explicit failure rather than silent truncation. Successful results include both text content and `{ "output": string }` structured content; tool errors include text and a structured code. Unknown names, missing/non-string names, and non-object `arguments` return JSON-RPC invalid-params errors. The size budgets apply to input/output text, not to the serialized response frame or all transport allocations.

This slice retains the existing `2025-11-25` protocol advertisement. It does not claim MCP 2026 compatibility, hardened transport framing, progressive discovery, external server lifecycle management, desktop approval bridging, audit receipts or transactional undo. Traceability: `spec_009_r3a_caller_cannot_self_approve`, `spec_009_r3a_unimplemented_tools_never_report_success`, `spec_009_r3a_catalog_and_execution_match`, `spec_009_r3a_validates_arguments_and_limits`, and `spec_009_r3a_stdio_executes_real_offline_tools`.

## 3. Dual-Layer `SKILL.md` Integration

- **SPEC-009-R4 (Developer Skills):** Official skill packs under `skills/` document `aitools.manifest.json`, `wit/aitools-plugin.wit`, and uTools-to-`aitools` migration patterns for AI coding assistants.
- **SPEC-009-R5 (Runtime Plugin Skills):** When `aitools-ai` selects a plugin's tool during an agent session and the plugin bundle contains `SKILL.md`, the orchestrator MUST inject that `SKILL.md` body (capped at 4,000 tokens) into the system prompt for that turn.

## 4. Developer & Diagnostic Harness (DSH)

- **SPEC-009-R6 (Context & Fault Simulation):** DSH (`aitools harness` or `Cmd+Shift+D` in dev mode) MUST allow dispatching synthetic `onPluginEnter` contexts (mock text, file lists, bundle IDs), simulating OS permission denials, and inspecting live `aitools-sync://`, QuickJS, and Wasmtime call traces.
- **SPEC-009-R7 (Deterministic `.ztrace` Replay):** DSH MUST record interactive or agent sessions into `.ztrace` JSON files and support headless CI verification via `aitools harness replay <file.ztrace> --assert-no-anomalies`.

## 5. Implementation & Verification Status (Updated 2026-12-08)

- **SPEC-009-R3a source verified (2026-12-08):** After writing the contract, `cargo test --offline -p aitools-cli --test mcp_execution` ran against the unchanged runtime and failed all five tests: caller approval and unsupported tools falsely returned success, invalid arguments were ignored, the catalog returned unrelated Top-K entries, and the real CLI advertised four non-executable OS tools. After implementation, the same five passed. CLI + toolkit full tests (`--all-features`) passed **143/143**; strict CLI Clippy and CLI rustdoc passed; final workspace fmt, strict workspace Clippy and `git diff --check` also passed. The stdio test spawns the actual CLI, performs initialize/list/call, checks notification silence, exact Unicode Base64 and JSON output, and recovery after a tool-level error. Only the protocol handler transport is real; no external MCP client, desktop approval, malformed-JSON recovery or native system action is claimed. Independent read-only standards review found no blocking/should-fix in this scoped slice.
- **SPEC-009-R1a same-source regression (2026-12-08):** SPEC-012-R7b's two real-CLI directory/ATP comparisons passed **2/2 before and after** the R7a diagnostic-only runtime edit. They extend the existing library precedent with read-only source hash/mode invariants, directory rejection without a leftover target, original-link preservation and preload non-execution; no packer behavior changed. CLI full tests passed **130/130**, including that prior library test. See the [import-boundaries report](../progress/2026-12-08-02-import-boundaries.md). Real Ed25519 signing required by R1 is still unimplemented: the existing keyed SHA-256 label is not an authenticated signature.
- **Scope correction:** The earlier stdio evidence established listing and an approval-required branch, not actual tool execution. SPEC-009-R2/R3 remain partially implemented; the three pure tools do not imply installed-plugin, desktop-context, HTTP or external-server coverage.
- **Historical component evidence:**
  - `SPEC-009-R1`: `aitools plugin init`, `aitools plugin audit`, `aitools plugin pack --out <archive.atp> [--sign <key_path>]`, and `aitools logs export` — verified by `spec_009_r1_init_audit_and_deterministic_pack` (`crates/aitools-cli/src/lib.rs`). (`aitools plugin dev` file watcher & live IPC hot-reload pending desktop host.)
  - `SPEC-009-R1a`: `.atp` pack/import drops executable bits, omits empty directories and materializes symlinks as regular files — verified by `spec_009_r1_atp_pack_does_not_preserve_exec_bits_empty_directories_or_links` (`crates/aitools-cli/src/lib.rs`). Direct directory import keeps 0755/0644 intent and refuses internal symlinks.
  - `SPEC-009-R3`: `aitools mcp serve --transport stdio` (`handle_mcp_request`) — verified by `spec_009_r3_mcp_server_lists_and_enforces_hitl` (`crates/aitools-cli/src/lib.rs`). (Streamable HTTP transport & external `mcp_servers.json` client host `SPEC-009-R2` pending.)
  - `SPEC-009-R4`: Official skill packs added under `skills/` (`aitools-manifest`, `aitools-wit-plugin`, `utools-to-aitools-migration`).
  - `SPEC-009-R5`: `SkillDocument::parse` & 4,000-token cap — verified by `spec_009_r5_parses_skill_md_and_caps_at_4000_tokens` (`crates/aitools-ai/src/skills.rs`).
  - `SPEC-009-R7`: `replay_ztrace` (`aitools harness replay --assert-no-anomalies`) — verified by `spec_009_r7_ztrace_replay_catches_anomalies` (`crates/aitools-cli/src/lib.rs`). (`packages/dsh-ui` fault-simulation UI `SPEC-009-R6` pending.)
