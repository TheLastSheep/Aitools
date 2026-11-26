//! Selection-only Accessibility projection, without window or document metadata.

use std::time::Instant;

use core_foundation::string::CFString;

use super::{AXIsProcessTrusted, Attributes, AxElement, SNAPSHOT_BUDGET};
use crate::wake_selection::WakeSelectionError;

pub(crate) fn read_selected_text(
    pid: i32,
    max_bytes: usize,
) -> Result<Option<String>, WakeSelectionError> {
    // SAFETY: Non-prompting query with no arguments; never modifies OS permissions.
    if !unsafe { AXIsProcessTrusted() } {
        return Err(WakeSelectionError::NotTrusted);
    }
    let deadline = Instant::now() + SNAPSHOT_BUDGET;
    let bounded = |element: &AxElement| {
        deadline
            .checked_duration_since(Instant::now())
            .is_some_and(|remaining| !remaining.is_zero() && element.configure_timeout(remaining))
    };
    let app = AxElement::application(pid)
        .filter(&bounded)
        .ok_or(WakeSelectionError::Application)?;
    let focused = app
        .copy("AXFocusedUIElement")
        .and_then(AxElement::from_value)
        .filter(&bounded)
        .ok_or(WakeSelectionError::FocusedElement)?;
    let text = focused
        .copy("AXSelectedText")
        .and_then(|value| value.downcast_into::<CFString>());
    // Avoid materializing oversized strings: UTF-8 byte length is at least the UTF-16 unit count.
    Ok(text
        .filter(|text| usize::try_from(text.char_len()).is_ok_and(|size| size <= max_bytes))
        .map(|text| text.to_string()))
}
