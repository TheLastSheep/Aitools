# SPEC-003: Unified Plugin Manifests & ZTools/uTools Compatibility

- **Status:** Active
- **Version:** 1.0.0
- **Owner Crate:** `crates/aitools-core`

## 1. Legacy v1 (`plugin.json`) & Native v2 (`aitools.manifest.json`) Parsing

- **SPEC-003-R1 (Real-World ZTools/uTools Manifest Quirks):** Parsing `plugin.json` MUST faithfully handle legacy ecosystem quirks without failing:
  - Lenient booleans on `mainPush`, `mainHide`, and `pluginSetting.single` (accepting booleans, integers, and strings including community typos such as `"ture"` while rejecting `"false"`, `"0"`, `"no"`).
  - Polymorphic `match` fields on `window` and `files` rules (accepting either string literals or JSON objects serialized compactly).
  - Length field aliases (`minLength` alias for `length`, and stringified integers for `length` / `maxLength`).
  - `regex` alias fallback when `match` is omitted on typed `regex` commands (`match` takes precedence if present).
- **SPEC-003-R2 (Manifest v2 Schema & Validation):** `aitools.manifest.json` MUST validate `id`, `name`, `version`, `runtime` (`native-ui` | `rust-wasm` | `hybrid`), `permissions`, `ai_tools`, and optional `skill_file` (default `"SKILL.md"`), matching `SPEC-008-R4`.
- **SPEC-003-R3 (Deterministic Runtime Tier Classification):** Given a plugin directory, `classify_plugin_dir` MUST deterministically classify it as `LegacyCompat` (`plugin.json`), `NativeUi` (`aitools.manifest.json` with `native-ui`), `RustWasm` (`aitools.manifest.json` with `rust-wasm`), or `Hybrid`, and inspect whether `"preload"` is present (`SPEC-008-R2`).
- **SPEC-003-R4 (Delivery Targets & Mobile Entry):** `aitools.manifest.json` MAY declare `targets` (array of `"desktop"` | `"mobile"`) and `mobile_entry` (string). Rules (`SPEC-018-R3`):
  - Omitted `targets` MUST default to `["desktop"]`; existing v2 manifests stay valid and desktop-only.
  - A declared `targets` MUST be non-empty and MUST NOT contain duplicates; unknown target strings MUST fail parsing.
  - If `targets` contains `"mobile"`, `mobile_entry` MUST be present and MUST name a host-compiled mobile tool id matching `app.tbox.<slug>` (`<slug>` = `[a-z0-9]` segments joined by single `-`, at most 64 bytes). It MUST NOT be a path, URL, script, or Wasm reference: the mobile host never downloads or executes plugin code (Apple App Review 2.5.2 / 4.7.2), and never loads `main` or `wasm_entry`.
  - `mobile_entry` without `"mobile"` in `targets` MUST be rejected (dangling entry).
  - Legacy v1 `plugin.json` plugins and third-party dynamic Wasm/JS plugins are desktop-only by definition; v1 files are never rewritten to add `targets` (`INV-ZTOOLS-IMMUTABLE`, `SPEC-015`).
  - Format validation does not prove that the mobile host ships the referenced tool; the cross-repo id check belongs to the TBox catalog build (`SPEC-018-R7`).

## 2. Implementation & Verification Status (Updated 2026-11-23)

- **Status:** Implemented in `crates/aitools-core/src/models.rs` and verified:
  - `SPEC-003-R1`: Salvaged v1 `PluginManifest`, `CmdTyped` (`CmdTypedWire`), and lenient deserializers — verified by `spec_003_r1_ztools_manifest_quirks_parse_cleanly` (`crates/aitools-core/tests/parity.rs`).
  - `SPEC-003-R2` & `SPEC-003-R3`: `ManifestV2::validate` and `classify_plugin_dir` exercised by `crates/aitools-cli` (`spec_009_r1_init_audit_and_deterministic_pack`) and `crates/aitools-js-bridge` (`spec_008_r2_skips_quickjs_without_preload`).
  - `SPEC-003-R4`: implemented in `crates/aitools-core/src/targets.rs` (`PluginTarget`, `validate_targets`, `validate_mobile_tool_id`), wired into `ManifestV2` (`targets`, `mobile_entry`) and `ManifestV2::validate`. **Verified (fixture, 2026-11-23):** `spec_003_r4_omitted_targets_default_to_desktop_only`, `spec_003_r4_mobile_target_requires_valid_host_tool_id`, `spec_003_r4_rejects_empty_duplicate_unknown_and_dangling`, `spec_003_r4_builtin_manifests_follow_spec_018_grading` (`crates/aitools-core/tests/targets.rs`, 4/4 pass). Built-in v2 manifests annotated per `SPEC-018-R3`; `aitools plugin audit` exits 0 for all 8 `plugins/builtin/*`. Gates on the working tree: `cargo fmt --all --check` 0, `cargo clippy --workspace --all-targets -- -D warnings` 0, `cargo test --workspace` all pass, `cargo doc -p aitools-core` with `-D warnings` 0. Workspace-wide `cargo doc` fails on a pre-existing broken intra-doc link in in-progress `crates/tauri-plugin-aitools/src/session.rs:440` (`PluginSessionManager::new`), unrelated to R4. `wake_latency` bench not re-run (no wake-path change). **Not accepted:** the cross-repo check that `mobile_entry` ids exist in the TBox catalog is `SPEC-018-R7` (not implemented); `app.tbox.clipboard-history` and `app.tbox.translation` are not yet in the TBox catalog.
