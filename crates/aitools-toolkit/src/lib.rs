//! `aitools-toolkit` — pure, I/O-free tool logic shared by `aitools` desktop plugins and the
//! TBox mobile companion (`SPEC-018-R9`).
//!
//! Behavior mirrors the TBox TypeScript reference tools (`app/tools/text.ts`,
//! `app/tools/json-format.ts`, `app/tools/convert.ts`). Every error carries the user-facing
//! Chinese message of that reference. The crate has zero internal workspace dependencies
//! (`SPEC-000` §1) and performs no I/O.
#![forbid(unsafe_code)]

pub mod abi;
mod civil;
mod codec;
mod convert;
mod dispatch;
mod error;
mod js;
mod json;
mod rmb;
mod text;

pub use codec::{base64_decode, base64_encode, url_decode, url_encode};
pub use convert::{convert_length, epoch_to_utc, utc_to_epoch, LengthUnit, MAX_EPOCH_MS};
pub use dispatch::{codec, convert, run_tool, TOOL_NAMES};
pub use error::{Result, ToolError};
pub use json::{format_json, MAX_FORMATTED_JSON_UTF16};
pub use rmb::rmb_uppercase;
pub use text::{parse_text, TextMode, MAX_TEXT_INPUT_BYTES};
