# SPEC-006: Desktop Host Shell, Capability Isolation & Svelte Renderer

- **Status:** Active
- **Version:** 1.0.0
- **Owner Crates / Packages:** `crates/tauri-plugin-aitools`, `src-tauri`, `packages/renderer-svelte`

## 1. Least-Privilege Tauri Capability Splitting

- **SPEC-006-R1 (`main-shell.json` Host Privileges):** `src-tauri/capabilities/main-shell.json` MUST scope full host window control, global hotkey binding, AI orchestration, and telemetry export strictly to `"windows": ["main", "dsh"]`.
- **SPEC-006-R2 (`plugin-sandbox.json` Webview Sandbox):** `src-tauri/capabilities/plugin-sandbox.json` MUST restrict `"webviews": ["plugin-*"]` strictly to `aitools:default`, `dialog`, `notification`, and `opener` permissions. Plugin webviews MUST NEVER receive filesystem write, shell spawn, or AI key access.

## 2. Custom Protocol Isolation & Wake Closure

- **SPEC-006-R3 (Path-Canonicalized Asset Serving):** `aitools-plugin://<plugin_id>/<asset_path>` MUST verify `UriSchemeContext::webview_label() == "plugin-<plugin_id>"` (`INV-SEC-01`) and canonicalize resolved paths under the plugin's root directory to reject `..` path traversal with HTTP `403`.
- **SPEC-006-R4 (Wake Hotkey Pre-Focus Channel):** On global hotkey trigger, `src-tauri` MUST synchronously capture `PreFocusContext` (`SPEC-001-R1`) before revealing `main`, and push context chips over `tauri::ipc::Channel` tagged with a fresh `wake-<seq>` `trace_id`.

- **SPEC-006-R4a (First wake delivery):** Only the `main` webview may register the wake channel. A wake before registration MUST retain only the latest undelivered payload and replay it once on registration. A send failure MUST detach the failed subscription and retain the latest payload for the next registration. Do not broadcast the captured context to other webviews. `main` MUST register ahead of optional theme, home and suggestion hydration; queued wake state takes precedence over startup hydration. Pre-focus snapshot ordering is unchanged. Traceability: [`spec_006_r4a_replays_only_latest_pending_wake`, `spec_006_r4a_failed_channel_is_detached`, and `spec_006_r4a_only_main_registers_before_hydration`](../../src-tauri/src/wake_channel.rs).

> **macOS native default entry (SPEC-016-R7, proposed 2026-11-23):** In feature-gated macOS bundles, the resident wake surface is the native owner. The Svelte renderer below runs on demand as `aitools-desktop --full-launcher` and keeps all of its existing capabilities and guards. Other platforms are unchanged.

## 3. Svelte 5 Dual-Mode Renderer & Embedded DSH

- **SPEC-006-R5 (Unified Dual-Mode & DSH Shell):** `packages/renderer-svelte` MUST route keystrokes to `aitools-core` hybrid search (< 5 ms), promote to `aitools-ai` Agent mode on `Tab` or `@` with removable context chips, and toggle the embedded DSH diagnostic drawer on `Cmd+Shift+D`.

## 4. Implementation & Verification Status (Updated 2026-11-18)

- **Status:** Implemented and Wave 3 verified across `crates/tauri-plugin-aitools`, `src-tauri`, and `packages/renderer-svelte`:
  - `SPEC-006-R1` & `SPEC-006-R2`: Least-privilege capability split in `src-tauri/capabilities/main-shell.json` (`allow-set-size`, `allow-start-dragging`, `aitools:default`) & `plugin-sandbox.json` (`aitools:guest-sandbox`, 7 guest commands) plus `ensure_host_webview` label checks — verified by `spec_006_r1_and_r2_capabilities_isolate_plugins` and `spec_016_r4_guest_sandbox_blocks_privileged_commands_and_enforces_labels` (`src-tauri/src/lib.rs`).
  - `SPEC-006-R3`: `handle_plugin_asset_request` with `validate_sync_caller` + `std::fs::canonicalize` — verified by `inv_sec_01_blocks_cross_plugin_and_path_traversal` (`crates/tauri-plugin-aitools/src/lib.rs`).
  - `SPEC-006-R4`: Global wake hotkey (`Alt+Space`) synchronously captures `PreFocusContext` and streams `WakePayload` via `tauri::ipc::Channel` (`register_wake_channel`), with tray menu and `Focused(false)` HITL/drag hide guard (`spec_016_r3_pre_focus_context_tray_and_focus_hide_guard`).
  - `SPEC-006-R5`: `packages/renderer-svelte` (`App.svelte`, `DshPanel.svelte`, `AToolsMark.svelte`, `stores/launcher.svelte.ts`, `lib/ipc.ts`) verified by `svelte-check` (0 errors, 0 warnings), `vite build`, and `spec_017_r1`–`spec_017_r4` (`src-tauri/src/lib.rs`).
- **Verified By Wave 3 (`@verifier`, 2026-11-18):** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`, `cargo test --workspace` (81/81 passed, 0 failed, 0 ignored), and `pnpm --filter @aitools/renderer-svelte check && build` all exited 0.

- **R4a implemented and source-tested (2026-11-19):** Three desktop tests verify last-payload-only replay, failure detachment and retry, denial of non-`main` registration, and early renderer registration. The former dual broadcast/channel path is gone. Workspace gate: 127 passed; strict Clippy and Svelte type checks passed. A native cold-start hotkey/compositor run is still required.
