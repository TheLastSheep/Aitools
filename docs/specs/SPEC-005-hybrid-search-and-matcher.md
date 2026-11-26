# SPEC-005: Hybrid Search, CJK Pinyin & Typed Command Matcher

- **Status:** Active
- **Version:** 1.0.0
- **Owner Crate:** `crates/aitools-core`

## 1. Zero-Allocation Deterministic Fast Path (`SPEC-007-R1`)

- **SPEC-005-R1 (Full Unicode CJK Pinyin + Zero-Alloc ASCII):** `FeatureSearchIndex` MUST precompute lowercase labels, 20,902+ CJK Pinyin initials (`to_pinyin_initials`), and full toneless Pinyin (`to_pinyin_full`) once at index build time so per-keystroke ASCII and Pinyin matching performs zero per-candidate heap allocations.
- **SPEC-005-R2 (Hybrid Fuzzy Scoring):** When exact, prefix, substring, or Pinyin matches do not exhaust candidates, `FeatureSearchIndex` MUST fall back to `nucleo-matcher` fuzzy ranking while ranking exact > prefix > regex > img > files > over > substring > pinyin > fuzzy.

- **SPEC-005-R2a (Literal command completion):** Provide a separate lookup that ranks exact, prefix, substring and Pinyin-initial/full matches on indexed literal commands and returns one original alias per eligible feature. Do not execute typed regex/over rules, match display labels, or invoke fuzzy fallback in this lookup. Break same-score alias ties by declaration order; keep normal hybrid search semantics unchanged. Traceability: `spec_005_r2a_literal_completion_uses_only_indexed_aliases` in `matcher/literal_alias.rs`.

## 2. ZTools Typed Command & Media Parity

- **SPEC-005-R3 (JS Regex Literal Parity):** Typed `regex` and `over.exclude` rules MUST parse `/pattern/flags` literals with ZTools context-specific flag rules (`g`, `i`, `m`, `u`, `y`), UTF-16 length counting, ASCII `\d`/`\D` normalization, and sticky `\A` anchoring, rejecting raw patterns without enclosing slashes.
- **SPEC-005-R4 (Typed Media & File Rule Parity):** Typed `files` rules MUST enforce inclusive `minLength`/`maxLength` counts, `fileType` (`"file"` | `"directory"`), case-insensitive `extensions`, and filename `match` literals/regexes within bounded work limits (`MAX_MEDIA_FILES = 1000`).

- **SPEC-005-R4a (JavaScript digits in file rules):** Within slash-delimited file-name regexes, `\d` matches only ASCII `0`–`9` and `\D` is its complement, including inside character classes and with `u`. Keep case-insensitive matching, fresh per-file flag behavior, count/type/extension constraints, literal fallback, and existing work budgets. Normalize at index construction, not per selected path. Trace: [`spec_005_r4a_ztools_file_regex_uses_ascii_digit_classes`](../../crates/aitools-core/tests/parity.rs).

## 3. Implementation & Verification Status (Updated 2026-11-20)

- **Status:** Implemented in `crates/aitools-core/src/matcher/` and verified:
  - `SPEC-005-R1`: `to_pinyin_initials`, `to_pinyin_full` — verified by `spec_005_r1_pinyin_initials_and_full_coverage` (`crates/aitools-core/src/matcher/mod.rs`).
  - `SPEC-005-R2`: `FeatureSearchIndex` hybrid scoring + `nucleo-matcher` fallback — verified by `spec_005_r2_hybrid_search_ranks_exact_prefix_pinyin_and_fuzzy` (`crates/aitools-core/src/matcher/index.rs`).
  - `SPEC-005-R2a`: Literal lookup verified by [`spec_005_r2a_literal_completion_uses_only_indexed_aliases`](../../crates/aitools-core/src/matcher/literal_alias.rs) (`bfw9di0nk`, `bekzf19gi`): exact precedes prefix, same-score alias order is retained, substring and Pinyin initials/full return original aliases, and typed rules, display-only and fuzzy hits stay out. This is matching evidence, not first-frame timing.
  - `SPEC-005-R3`: Typed text/regex contract parity — verified by `spec_005_r3_typed_regex_index_matches_color_hex` and `spec_005_r3_ztools_typed_text_contract_parity` (`crates/aitools-core/tests/parity.rs` against salvaged `launcher-typed-text-contract-cases.json`).
  - `SPEC-005-R4`: Typed media/file contract parity — verified by `spec_005_r4_ztools_media_contract_parity` (`crates/aitools-core/tests/parity.rs` against salvaged `launcher-media-contract-cases.json`).
  - `SPEC-005-R4a` (2026-11-20): Nine fixed expectations agreed with upstream `matchesFilesInput` at `9b15fb1`; the prior Rust matcher disagreed on six (including a mixed-selection false positive). After sharing the existing JavaScript digit normalizer, core parity **5/5** and the host ordered-file-action regression passed. No plugin code or signed bundle changed; this does not verify Finder input.
- **2026-11-20 source verification:** `cargo test --offline --workspace` **196/196**, preview binaries **30/30**, both strict Clippy configurations, formatting, and `git diff --check` passed. The signed default DMG hash is unchanged.
- **Measured Latency (`wake_latency` bench):** The 2026-11-20 run measured 1,200-feature text search at **600/1,219 µs** (P50/P99) and LMDB reads at **0/2 µs** (whole-microsecond resolution). The earlier text-search baseline was **383/1,798 µs**. Neither run exercises file rules or measures a compositor frame.
- **R4a packaged for local verification (2026-11-20):** The current release sources and freshly built renderer are in the separate ad-hoc-signed `native-preview-atb42alp`, **16,844,237 B**, SHA-256 `0c4430c8f1ae95fe370cd8b9b8aa71ec79dd529ba282bea7d3e8cafa22b4d28c`. Svelte check found no errors or warnings; release build, DMG integrity, strict staged/mounted signatures and executable hashes passed. Packaging does not verify a physical Finder drop and leaves the default DMG unchanged.
