//! AppKit chrome and controls for the unbundled visible-owner experiment.

use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, MainThreadMarker, MainThreadOnly,
};
use objc2_app_kit::{
    NSAccessibility, NSBackingStoreType, NSButton, NSColor, NSPanel, NSTextField,
    NSTextFieldDelegate, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask,
};
use objc2_foundation::{ns_string, NSString};

use crate::{panel_text_layers::rect, visible_owner_timing as timing};

#[path = "visible_field_draw.rs"]
mod draw;

pub(super) const ROWS: usize = 6;

#[derive(Clone, Copy)]
pub enum Chrome {
    Titled,
    Borderless,
    FrameControl,
    DeferredTiming,
}

impl Chrome {
    pub(super) fn observes_wake(self) -> bool {
        matches!(self, Self::FrameControl | Self::DeferredTiming)
    }

    fn observes_draw(self) -> bool {
        matches!(self, Self::DeferredTiming)
            || (matches!(self, Self::FrameControl)
                && std::env::var_os("AITOOLS_FIXTURE_DRAW_CLOCK").is_some_and(|v| v == "1"))
    }

    pub fn successor_mode(self) -> &'static str {
        match self {
            Self::Titled => "--visible-successor",
            Self::Borderless | Self::FrameControl | Self::DeferredTiming => {
                "--visible-borderless-successor"
            }
        }
    }
}

// SAFETY: The class changes only the AppKit key-eligibility predicate;
// all NSPanel initialization and main-thread requirements still apply.
define_class!(
    #[unsafe(super = NSPanel)]
    #[thread_kind = MainThreadOnly]
    struct KeyPanel;

    impl KeyPanel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            true
        }
    }
);

pub const NATIVE_PANEL_TITLE: &str = "aitools Native Wake Control";

pub fn borderless_key_panel(mtm: MainThreadMarker, defer: bool) -> Retained<NSPanel> {
    // SAFETY: This uses NSPanel's designated initializer on its allocated subclass
    // with a valid rect, style, backing type and ObjC BOOL value.
    let allocated = mtm.alloc::<KeyPanel>().set_ivars(());
    let key_panel: Retained<KeyPanel> = unsafe {
        msg_send![super(allocated), initWithContentRect: rect(0.0, 0.0, 560.0, 204.0),
                  styleMask: NSWindowStyleMask::Borderless,
                  backing: NSBackingStoreType::Buffered, defer: objc2::runtime::Bool::new(defer)]
    };
    key_panel.into_super()
}

#[repr(usize)]
pub enum Phase {
    Window,
    Field,
    Rows,
    Close,
    Content,
}

pub struct Controls {
    pub field: Retained<NSTextField>,
    pub rows: [Retained<NSTextField>; ROWS],
    pub close: Option<Retained<NSButton>>,
}

impl Controls {
    pub fn attach(
        mtm: MainThreadMarker,
        panel: &NSWindow,
        chrome: Chrome,
        window_delegate: &ProtocolObject<dyn NSWindowDelegate>,
        field_delegate: &ProtocolObject<dyn NSTextFieldDelegate>,
        make_close: impl FnOnce() -> Retained<NSButton>,
        mut mark: impl FnMut(Phase),
    ) -> Self {
        if let Chrome::Titled = chrome {
            panel.setStyleMask(NSWindowStyleMask::Titled | NSWindowStyleMask::Closable);
            panel.setContentSize(rect(0.0, 0.0, 560.0, 204.0).size);
        }
        panel.setTitle(&NSString::from_str(NATIVE_PANEL_TITLE));
        panel.setHidesOnDeactivate(false);
        panel.setDelegate(Some(window_delegate));
        mark(Phase::Window);

        let content = NSView::initWithFrame(mtm.alloc(), rect(0.0, 0.0, 560.0, 204.0));
        let field_width = match chrome {
            Chrome::Titled => 520.0,
            Chrome::Borderless | Chrome::FrameControl | Chrome::DeferredTiming => 430.0,
        };
        let field_frame = rect(20.0, 160.0, field_width, 28.0);
        let field = if chrome.observes_draw() {
            draw::create(mtm, field_frame)
        } else {
            NSTextField::initWithFrame(mtm.alloc(), field_frame)
        };
        field.setEditable(true);
        field.setPlaceholderString(Some(ns_string!("Search applications and commands")));
        // SAFETY: The caller owns the typed delegate for this weak reference.
        unsafe { field.setDelegate(Some(field_delegate)) };
        content.addSubview(&field);
        mark(Phase::Field);

        let rows = std::array::from_fn(|i| {
            let row = NSTextField::labelWithString(ns_string!(""), mtm);
            row.setFrame(rect(20.0, 130.0 - 21.0 * i as f64, 520.0, 19.0));
            content.addSubview(&row);
            row
        });
        mark(Phase::Rows);

        let close = if !matches!(chrome, Chrome::Titled) {
            let button = make_close();
            button.setFrame(rect(460.0, 157.0, 80.0, 34.0));
            content.addSubview(&button);
            Some(button)
        } else {
            None
        };
        mark(Phase::Close);
        panel.setContentView(Some(&content));
        mark(Phase::Content);
        Self { field, rows, close }
    }

    pub fn arm_draw(&self, accepted: Option<u64>) {
        if accepted.is_some() {
            draw::arm(&self.field, accepted);
        }
    }

    pub fn clear(&self) {
        self.field.setStringValue(ns_string!(""));
        self.clear_rows();
    }

    pub fn clear_rows(&self) {
        // Ordinary diagnostic panels never adopted indexed selection styling.
        if self.rows.iter().any(|row| row.drawsBackground()) {
            self.show_selection(None);
        }
        for row in &self.rows {
            row.setStringValue(ns_string!(""));
        }
    }

    pub fn show_selection(&self, selected: Option<usize>) {
        for (index, row) in self.rows.iter().enumerate() {
            let active = selected == Some(index);
            if active == row.drawsBackground() {
                continue;
            }
            row.setAccessibilitySelected(active);
            row.setDrawsBackground(active);
            if active {
                row.setBackgroundColor(Some(&NSColor::selectedContentBackgroundColor()));
                row.setTextColor(Some(&NSColor::alternateSelectedControlTextColor()));
            } else {
                row.setBackgroundColor(None);
                row.setTextColor(Some(&NSColor::labelColor()));
            }
        }
    }
}
