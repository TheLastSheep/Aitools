//! PID-bound Accessibility reads, batching attributes on the same remote object.

use std::{
    ffi::c_void,
    ptr,
    time::{Duration, Instant},
};

use core_foundation::{
    array::{CFArray, CFArrayRef},
    base::{CFType, CFTypeID, TCFType},
    string::{CFString, CFStringRef},
};

use crate::live_context::ActiveWindowSnapshot;

#[path = "macos_wake_selection.rs"]
mod wake_selection;
pub(crate) use wake_selection::read_selected_text;

const SNAPSHOT_BUDGET: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
pub(super) enum SnapshotPurpose {
    LauncherWake,
    DirectQuery,
}

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXUIElementGetTypeID() -> CFTypeID;
    fn AXUIElementCreateApplication(pid: i32) -> *const c_void;
    fn AXUIElementSetMessagingTimeout(element: *const c_void, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: *const c_void,
        attribute: CFStringRef,
        value: *mut *const c_void,
    ) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(
        element: *const c_void,
        attributes: CFArrayRef,
        options: u32,
        values: *mut CFArrayRef,
    ) -> i32;
}

// Only constructed from AXUIElementCreateApplication or after a CF type check.
struct AxElement(CFType);

impl AxElement {
    fn application(pid: i32) -> Option<Self> {
        // SAFETY: positive NSWorkspace PID, no borrowed pointers. A non-null result owns +1.
        let raw = unsafe { AXUIElementCreateApplication(pid) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: AXUIElementRef is a CF object returned under the Create rule.
        Some(Self(unsafe { CFType::wrap_under_create_rule(raw) }))
    }

    fn from_value(value: CFType) -> Option<Self> {
        // SAFETY: type ID getter takes no arguments.
        (value.type_of() == unsafe { AXUIElementGetTypeID() }).then_some(Self(value))
    }

    fn copy(&self, name: &str) -> Option<CFType> {
        let attribute = CFString::new(name);
        let mut raw = ptr::null();
        // SAFETY: self owns a valid AXUIElementRef, attribute is live during the call,
        // and the out parameter points to writable storage for one CFTypeRef.
        let status = unsafe {
            AXUIElementCopyAttributeValue(
                self.0.as_CFTypeRef(),
                attribute.as_concrete_TypeRef(),
                &mut raw,
            )
        };
        if status != 0 || raw.is_null() {
            return None;
        }
        // SAFETY: the successful Copy call returned a retained non-null CF object.
        Some(unsafe { CFType::wrap_under_create_rule(raw) })
    }

    fn copy_batch(&self, names: [&str; 2]) -> Option<[CFType; 2]> {
        let attributes = CFArray::from_CFTypes(&names.map(CFString::new));
        let mut raw = ptr::null();
        // SAFETY: self and the CFArray of two CFStrings remain live during the call,
        // and raw is writable storage for one CFArrayRef. Option 0 retains both slots.
        let status = unsafe {
            AXUIElementCopyMultipleAttributeValues(
                self.0.as_CFTypeRef(),
                attributes.as_concrete_TypeRef(),
                0,
                &mut raw,
            )
        };
        if status != 0 || raw.is_null() {
            return None;
        }
        // SAFETY: the successful Copy call returned a retained array of CF objects.
        let values = unsafe { CFArray::<CFType>::wrap_under_create_rule(raw) };
        decode_pair(&values)
    }
}

fn decode_pair(values: &CFArray<CFType>) -> Option<[CFType; 2]> {
    if values.len() != 2 {
        return None;
    }
    // Retain the positional values before the array is dropped. Validation is
    // field-specific: CFNull and AX error values are neither strings nor elements.
    Some([values.get(0)?.as_CFType(), values.get(1)?.as_CFType()])
}

trait Attributes: Sized {
    type Value;

    fn configure_timeout(&self, remaining: Duration) -> bool;
    fn copy_one(&self, name: &str) -> Option<Self::Value>;
    fn copy_batch(&self, names: [&str; 2]) -> Option<[Self::Value; 2]>;
    fn into_element(value: Self::Value) -> Option<Self>;
    fn into_string(value: Self::Value) -> Option<String>;

    fn pair(&self, names: [&str; 2], permit: &impl Fn(&Self) -> bool) -> [Option<Self::Value>; 2] {
        if !permit(self) {
            return [None, None];
        }
        match self.copy_batch(names) {
            Some(values) => values.map(Some),
            None => names.map(|name| {
                if permit(self) {
                    self.copy_one(name)
                } else {
                    None
                }
            }),
        }
    }
}

impl Attributes for AxElement {
    type Value = CFType;

    fn configure_timeout(&self, remaining: Duration) -> bool {
        // SAFETY: the value is a positive duration and self owns a live AXUIElementRef.
        // This changes only this AX object, never the process-wide timeout.
        let status = unsafe {
            AXUIElementSetMessagingTimeout(self.0.as_CFTypeRef(), remaining.as_secs_f32())
        };
        status == 0
    }

    fn copy_one(&self, name: &str) -> Option<Self::Value> {
        self.copy(name)
    }

    fn copy_batch(&self, names: [&str; 2]) -> Option<[Self::Value; 2]> {
        AxElement::copy_batch(self, names)
    }

    fn into_element(value: Self::Value) -> Option<Self> {
        Self::from_value(value)
    }

    fn into_string(value: Self::Value) -> Option<String> {
        let value = value.downcast_into::<CFString>()?.to_string();
        (!value.is_empty()).then_some(value)
    }
}

fn read_permit<A: Attributes>(
    purpose: SnapshotPurpose,
    remaining: impl Fn() -> Option<Duration>,
) -> impl Fn(&A) -> bool {
    move |object| match purpose {
        SnapshotPurpose::DirectQuery => true,
        SnapshotPurpose::LauncherWake => remaining()
            .filter(|duration| !duration.is_zero())
            .is_some_and(|duration| object.configure_timeout(duration)),
    }
}

fn enrich<A: Attributes>(
    app: &A,
    snapshot: &mut ActiveWindowSnapshot,
    permit: impl Fn(&A) -> bool,
) {
    let [focused, window] = app.pair(["AXFocusedUIElement", "AXFocusedWindow"], &permit);
    if let Some(focused) = focused.and_then(A::into_element).filter(&permit) {
        snapshot.selected_text = focused.copy_one("AXSelectedText").and_then(A::into_string);
    }
    if let Some(window) = window.and_then(A::into_element) {
        let [title, document] = window.pair(["AXTitle", "AXDocument"], &permit);
        snapshot.window_title = title.and_then(A::into_string);
        snapshot.active_path = document
            .and_then(A::into_string)
            .map(|path| path.strip_prefix("file://").unwrap_or(&path).to_owned());
    }
}

pub(super) fn enrich_snapshot(
    pid: i32,
    snapshot: &mut ActiveWindowSnapshot,
    purpose: SnapshotPurpose,
) {
    // SAFETY: pure, non-prompting permission query with no arguments.
    if pid > 0 && unsafe { AXIsProcessTrusted() } {
        let deadline = Instant::now() + SNAPSHOT_BUDGET;
        if let Some(app) = AxElement::application(pid) {
            enrich(
                &app,
                snapshot,
                read_permit(purpose, || deadline.checked_duration_since(Instant::now())),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use core_foundation::boolean::CFBoolean;

    use super::*;

    type Reads = Rc<RefCell<Vec<(&'static str, Vec<String>)>>>;
    type Timeouts = Rc<RefCell<Vec<(&'static str, Duration)>>>;

    struct Fake {
        kind: &'static str,
        reads: Reads,
        reject_window_batch: bool,
        timeouts: Timeouts,
        reject_timeout: bool,
    }

    enum Value {
        Element(Fake),
        Text(&'static str),
        Unavailable,
    }

    impl Fake {
        fn value(&self, name: &str) -> Value {
            match (self.kind, name) {
                ("app", "AXFocusedUIElement" | "AXFocusedWindow") => Value::Element(Self {
                    kind: if name == "AXFocusedWindow" {
                        "window"
                    } else {
                        "editor"
                    },
                    reads: self.reads.clone(),
                    reject_window_batch: self.reject_window_batch,
                    timeouts: self.timeouts.clone(),
                    reject_timeout: self.reject_timeout,
                }),
                ("editor", "AXSelectedText") => Value::Text("selection"),
                ("window", "AXTitle") if self.reject_window_batch => Value::Unavailable,
                ("window", "AXTitle") => Value::Text("document title"),
                ("window", "AXDocument") => Value::Text("file:///tmp/test.txt"),
                _ => panic!("unexpected AX attribute {name} on {}", self.kind),
            }
        }

        fn record(&self, names: &[&str]) {
            self.reads
                .borrow_mut()
                .push((self.kind, names.iter().map(|s| (*s).to_owned()).collect()));
        }
    }

    impl Attributes for Fake {
        type Value = Value;

        fn configure_timeout(&self, remaining: Duration) -> bool {
            self.timeouts.borrow_mut().push((self.kind, remaining));
            !self.reject_timeout
        }

        fn copy_one(&self, name: &str) -> Option<Value> {
            self.record(&[name]);
            Some(self.value(name))
        }

        fn copy_batch(&self, names: [&str; 2]) -> Option<[Value; 2]> {
            self.record(&names);
            if self.kind == "window" && self.reject_window_batch {
                return None;
            }
            Some(names.map(|name| self.value(name)))
        }

        fn into_element(value: Value) -> Option<Self> {
            if let Value::Element(element) = value {
                Some(element)
            } else {
                None
            }
        }

        fn into_string(value: Value) -> Option<String> {
            if let Value::Text(text) = value {
                Some(text.into())
            } else {
                None
            }
        }
    }

    #[test]
    fn spec_016_r3b_batches_same_object_without_losing_context() {
        let app = Fake {
            kind: "app",
            reads: Reads::default(),
            reject_window_batch: false,
            timeouts: Timeouts::default(),
            reject_timeout: false,
        };
        let mut result = ActiveWindowSnapshot {
            bundle_id: Some("dev.test.app".into()),
            ..Default::default()
        };
        enrich(
            &app,
            &mut result,
            read_permit(SnapshotPurpose::LauncherWake, || Some(SNAPSHOT_BUDGET)),
        );
        assert_eq!(result.bundle_id.as_deref(), Some("dev.test.app"));
        assert_eq!(result.selected_text.as_deref(), Some("selection"));
        assert_eq!(result.window_title.as_deref(), Some("document title"));
        assert_eq!(result.active_path.as_deref(), Some("/tmp/test.txt"));
        assert_eq!(
            app.reads.borrow().as_slice(),
            [
                (
                    "app",
                    vec![
                        "AXFocusedUIElement".to_owned(),
                        "AXFocusedWindow".to_owned()
                    ]
                ),
                ("editor", vec!["AXSelectedText".to_owned()]),
                (
                    "window",
                    vec!["AXTitle".to_owned(), "AXDocument".to_owned()]
                ),
            ]
        );
    }

    #[test]
    fn spec_016_r3b_partial_and_rejected_batches_preserve_slot_semantics() {
        let values = CFArray::from_CFTypes(&[
            CFBoolean::false_value().into_CFType(),
            CFString::new("document").into_CFType(),
        ]);
        let [title, document] = decode_pair(&values).unwrap();
        assert_eq!(AxElement::into_string(title), None);
        assert_eq!(
            AxElement::into_string(document).as_deref(),
            Some("document")
        );
        assert!(decode_pair(&CFArray::from_CFTypes(&[
            CFBoolean::false_value().into_CFType()
        ]))
        .is_none());

        let app = Fake {
            kind: "app",
            reads: Reads::default(),
            reject_window_batch: true,
            timeouts: Timeouts::default(),
            reject_timeout: false,
        };
        let mut result = ActiveWindowSnapshot::default();
        enrich(
            &app,
            &mut result,
            read_permit(SnapshotPurpose::LauncherWake, || Some(SNAPSHOT_BUDGET)),
        );
        assert_eq!(result.window_title, None);
        assert_eq!(result.active_path.as_deref(), Some("/tmp/test.txt"));
        assert_eq!(
            app.reads.borrow()[3..],
            [
                ("window", vec!["AXTitle".to_owned()]),
                ("window", vec!["AXDocument".to_owned()]),
            ]
        );
    }

    #[test]
    fn spec_016_r3c_ax_fallback_stops_at_the_shared_deadline() {
        let app = Fake {
            kind: "app",
            reads: Reads::default(),
            reject_window_batch: true,
            timeouts: Timeouts::default(),
            reject_timeout: false,
        };
        let steps = Cell::new(0);
        let remaining = [50, 35, 18, 5, 0];
        let mut result = ActiveWindowSnapshot {
            app_name: Some("original".into()),
            ..Default::default()
        };
        enrich(
            &app,
            &mut result,
            read_permit(SnapshotPurpose::LauncherWake, || {
                let i = steps.get();
                steps.set(i + 1);
                remaining.get(i).copied().map(Duration::from_millis)
            }),
        );
        assert_eq!(result.app_name.as_deref(), Some("original"));
        assert_eq!(result.selected_text.as_deref(), Some("selection"));
        assert_eq!(result.window_title, None);
        assert_eq!(result.active_path, None);
        assert_eq!(app.reads.borrow().len(), 4);
        assert_eq!(app.reads.borrow().last().unwrap().1, ["AXTitle"]);
        assert_eq!(
            app.timeouts.borrow().as_slice(),
            &[
                ("app", Duration::from_millis(50)),
                ("editor", Duration::from_millis(35)),
                ("window", Duration::from_millis(18)),
                ("window", Duration::from_millis(5)),
            ]
        );
    }

    #[test]
    fn spec_016_r3c_ax_never_dispatches_without_a_positive_configured_timeout() {
        let app = Fake {
            kind: "app",
            reads: Reads::default(),
            reject_window_batch: false,
            timeouts: Timeouts::default(),
            reject_timeout: true,
        };
        let mut result = ActiveWindowSnapshot::default();
        enrich(
            &app,
            &mut result,
            read_permit(SnapshotPurpose::LauncherWake, || Some(Duration::ZERO)),
        );
        assert!(app.timeouts.borrow().is_empty());
        assert!(app.reads.borrow().is_empty());
        enrich(
            &app,
            &mut result,
            read_permit(SnapshotPurpose::LauncherWake, || Some(SNAPSHOT_BUDGET)),
        );
        assert_eq!(
            app.timeouts.borrow().as_slice(),
            &[("app", SNAPSHOT_BUDGET)]
        );
        assert!(app.reads.borrow().is_empty());
    }

    #[test]
    fn spec_016_r3c_direct_queries_keep_the_previous_timeout_policy() {
        let app = Fake {
            kind: "app",
            reads: Reads::default(),
            reject_window_batch: false,
            timeouts: Timeouts::default(),
            reject_timeout: true,
        };
        let mut result = ActiveWindowSnapshot::default();
        enrich(
            &app,
            &mut result,
            read_permit(SnapshotPurpose::DirectQuery, || None),
        );
        assert!(app.timeouts.borrow().is_empty());
        assert_eq!(result.selected_text.as_deref(), Some("selection"));
        assert_eq!(result.active_path.as_deref(), Some("/tmp/test.txt"));
    }
}
