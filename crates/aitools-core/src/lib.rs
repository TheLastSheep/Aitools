//! `aitools-core` — Core manifest models, LMDB storage (`heed`), and zero-alloc hybrid search.
//!
//! Strictly adheres to `SPEC-000`: depends only on `aitools-telemetry` within the workspace.
//!
//! The LMDB `storage` module is behind the default-on `storage` feature; building with
//! `default-features = false` yields the heed-free matcher + manifest subset shared with
//! the TBox mobile companion (`SPEC-018-R4`).

pub mod error;
pub mod matcher;
pub mod models;
#[cfg(feature = "storage")]
pub mod storage;
pub mod targets;

pub use error::{AitoolsError, Result};
pub use matcher::{
    search_all, search_all_checked, to_pinyin_full, to_pinyin_initials, FeatureMeta,
    FeatureSearchIndex, LiteralAliasHit, MatchResult, MediaFile, MAX_MEDIA_FILES,
    MAX_MEDIA_PATH_BYTES, MAX_MEDIA_PATH_TOTAL_BYTES, MAX_MEDIA_RULE_NAME_BYTES,
    MAX_MEDIA_RULE_NAME_WORK, MAX_TYPED_TEXT_REGEX_WORK,
};
pub use models::*;
#[cfg(feature = "storage")]
pub use storage::{
    validate_sync_caller, AttachmentRecord, MacroStep, PluginDataQuery, PluginDataRemove,
    PluginDataWriteResult, SessionScratchpad, StorageEngine, WorkflowMacro, MAX_DOCUMENT_BYTES,
    MAX_KEYS_SELECTOR, MAX_QUERY_DOCUMENTS, MAX_RESPONSE_BYTES,
};
pub use targets::{
    default_targets, validate_mobile_tool_id, validate_targets, PluginTarget,
    MAX_MOBILE_TOOL_SLUG_BYTES, MOBILE_TOOL_ID_PREFIX,
};
