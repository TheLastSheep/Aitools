//! Real display metrics and uTools-compatible coordinate conversions (`SPEC-015-R6f`).
//!
//! Two coordinate spaces are used:
//!
//! * **DIP** — the space uTools plugins use: the origin is the top-left corner of the primary display,
//!   `y` grows downward, and one unit is one point.
//! * **Screen** — physical pixels of the same virtual desktop.
//!
//! [`DisplayInfo`](crate::display::DisplayInfo) values come from `NSScreen` on the main thread. Nothing
//! here returns a placeholder metric: when the metrics cannot be read the functions return an error
//! instead.
//!
//! The conversions below are pure and are defined **per display**: a screen coordinate is the display's own
//! DIP origin plus the offset from that origin scaled by that display's `scaleFactor`. The mapping is
//! invertible and stable; it is this host's definition, not a claim of Electron parity.

use crate::{NativeError, Result};

/// A point in DIP or screen space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f64,
    /// Vertical coordinate.
    pub y: f64,
}

/// A rectangle in DIP or screen space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub width: f64,
    /// Height.
    pub height: f64,
}

impl Rect {
    /// Whether `point` lies inside the rectangle, edges included.
    #[must_use]
    pub fn contains(&self, point: Point) -> bool {
        point.x >= self.x
            && point.x <= self.x + self.width
            && point.y >= self.y
            && point.y <= self.y + self.height
    }

    /// Area shared with `other`; `0.0` when the two rectangles do not overlap.
    #[must_use]
    pub fn intersection_area(&self, other: &Rect) -> f64 {
        let width = (self.x + self.width).min(other.x + other.width) - self.x.max(other.x);
        let height = (self.y + self.height).min(other.y + other.height) - self.y.max(other.y);
        if width <= 0.0 || height <= 0.0 {
            0.0
        } else {
            width * height
        }
    }

    /// Euclidean distance from `point` to the rectangle; `0.0` when the point is inside.
    #[must_use]
    pub fn distance_to(&self, point: Point) -> f64 {
        let dx = if point.x < self.x {
            self.x - point.x
        } else if point.x > self.x + self.width {
            point.x - (self.x + self.width)
        } else {
            0.0
        };
        let dy = if point.y < self.y {
            self.y - point.y
        } else if point.y > self.y + self.height {
            point.y - (self.y + self.height)
        } else {
            0.0
        };
        dx.hypot(dy)
    }

    /// The centre of the rectangle.
    #[must_use]
    pub fn center(&self) -> Point {
        Point {
            x: self.x + self.width / 2.0,
            y: self.y + self.height / 2.0,
        }
    }
}

/// One attached display, expressed in DIP space.
#[derive(Debug, Clone, PartialEq)]
pub struct DisplayInfo {
    /// `CGDirectDisplayID` of the screen.
    pub id: u32,
    /// Full display area in DIP.
    pub bounds: Rect,
    /// Usable area in DIP, excluding the menu bar and the Dock.
    pub work_area: Rect,
    /// Backing scale factor (`2.0` on a Retina display).
    pub scale_factor: f64,
    /// Always `0`: `NSScreen` does not expose a rotation angle.
    pub rotation: u32,
    /// Localized screen name.
    pub label: String,
}

/// The primary display: the one whose DIP bounds start at the origin.
///
/// Falls back to the first display when no display sits at the origin, which cannot happen for values
/// produced by [`list_displays`].
#[must_use]
pub fn primary_display(displays: &[DisplayInfo]) -> Option<&DisplayInfo> {
    displays
        .iter()
        .find(|display| display.bounds.x == 0.0 && display.bounds.y == 0.0)
        .or_else(|| displays.first())
}

/// The display containing `point`, or the display nearest to it when it lies outside every display.
#[must_use]
pub fn nearest_display(displays: &[DisplayInfo], point: Point) -> Option<&DisplayInfo> {
    let mut best: Option<(&DisplayInfo, f64)> = None;
    for display in displays {
        let distance = display.bounds.distance_to(point);
        let better = match best {
            None => true,
            Some((_, best_distance)) => distance < best_distance,
        };
        if better {
            best = Some((display, distance));
        }
    }
    best.map(|(display, _)| display)
}

/// The display overlapping `rect` the most, or the display nearest to the rectangle centre when the
/// rectangle overlaps none of them.
#[must_use]
pub fn matching_display(displays: &[DisplayInfo], rect: Rect) -> Option<&DisplayInfo> {
    let mut best: Option<(&DisplayInfo, f64)> = None;
    for display in displays {
        let area = display.bounds.intersection_area(&rect);
        let better = match best {
            None => true,
            Some((_, best_area)) => area > best_area,
        };
        if better {
            best = Some((display, area));
        }
    }
    match best {
        Some((display, area)) if area > 0.0 => Some(display),
        _ => nearest_display(displays, rect.center()),
    }
}

/// Converts a DIP point into physical pixels of `display`.
///
/// `display.scale_factor` must be positive, which [`list_displays`] guarantees.
#[must_use]
pub fn dip_to_screen_point(display: &DisplayInfo, point: Point) -> Point {
    Point {
        x: display.bounds.x + (point.x - display.bounds.x) * display.scale_factor,
        y: display.bounds.y + (point.y - display.bounds.y) * display.scale_factor,
    }
}

/// Converts a physical-pixel point of `display` into DIP.
///
/// `display.scale_factor` must be positive, which [`list_displays`] guarantees.
#[must_use]
pub fn screen_to_dip_point(display: &DisplayInfo, point: Point) -> Point {
    Point {
        x: display.bounds.x + (point.x - display.bounds.x) / display.scale_factor,
        y: display.bounds.y + (point.y - display.bounds.y) / display.scale_factor,
    }
}

/// Converts a DIP rectangle into physical pixels of `display`.
#[must_use]
pub fn dip_to_screen_rect(display: &DisplayInfo, rect: Rect) -> Rect {
    let origin = dip_to_screen_point(
        display,
        Point {
            x: rect.x,
            y: rect.y,
        },
    );
    Rect {
        x: origin.x,
        y: origin.y,
        width: rect.width * display.scale_factor,
        height: rect.height * display.scale_factor,
    }
}

/// Converts a physical-pixel rectangle of `display` into DIP.
#[must_use]
pub fn screen_to_dip_rect(display: &DisplayInfo, rect: Rect) -> Rect {
    let origin = screen_to_dip_point(
        display,
        Point {
            x: rect.x,
            y: rect.y,
        },
    );
    Rect {
        x: origin.x,
        y: origin.y,
        width: rect.width / display.scale_factor,
        height: rect.height / display.scale_factor,
    }
}

/// Converts an AppKit rectangle (origin at the bottom-left corner of the primary display, `y` up) into
/// DIP space (origin at the top-left corner of the primary display, `y` down).
#[must_use]
pub fn appkit_rect_to_dip(rect: Rect, primary_height: f64) -> Rect {
    Rect {
        x: rect.x,
        y: primary_height - (rect.y + rect.height),
        width: rect.width,
        height: rect.height,
    }
}

/// Converts an AppKit point (origin at the bottom-left corner of the primary display, `y` up) into DIP.
#[must_use]
pub fn appkit_point_to_dip(point: Point, primary_height: f64) -> Point {
    Point {
        x: point.x,
        y: primary_height - point.y,
    }
}

/// Reads every attached display from `NSScreen`.
///
/// # Errors
///
/// Returns [`NativeError::Window`] when called off the main thread (`NSScreen` is main-thread only), when
/// `NSScreen` reports no display, when a screen has no `CGDirectDisplayID`, or when a screen reports a
/// non-positive or non-finite backing scale factor.
#[cfg(target_os = "macos")]
pub fn list_displays() -> Result<Vec<DisplayInfo>> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let Some(mtm) = MainThreadMarker::new() else {
        return Err(NativeError::Window(
            "display metrics are main-thread only: NSScreen cannot be read off the main thread"
                .to_string(),
        ));
    };
    let screens = NSScreen::screens(mtm);
    if screens.is_empty() {
        return Err(NativeError::Window(
            "NSScreen reported no attached display".to_string(),
        ));
    }

    // AppKit documents the first screen as the one carrying the menu bar, i.e. the primary screen whose
    // frame origin is (0, 0) in AppKit coordinates.
    let primary_height = screens
        .iter()
        .next()
        .map(|screen| screen.frame().size.height)
        .ok_or_else(|| {
            NativeError::Window("NSScreen did not expose the primary screen frame".to_string())
        })?;

    let mut displays = Vec::with_capacity(screens.len());
    for screen in screens.iter() {
        let label = screen.localizedName().to_string();
        let id = screen.CGDirectDisplayID();
        if id == 0 {
            return Err(NativeError::Window(format!(
                "NSScreen '{label}' has no CGDirectDisplayID, so it cannot be identified"
            )));
        }
        let scale_factor = screen.backingScaleFactor();
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return Err(NativeError::Window(format!(
                "NSScreen '{label}' reported an unusable backing scale factor: {scale_factor}"
            )));
        }
        displays.push(DisplayInfo {
            id,
            bounds: appkit_rect_to_dip(to_rect(screen.frame()), primary_height),
            work_area: appkit_rect_to_dip(to_rect(screen.visibleFrame()), primary_height),
            scale_factor,
            rotation: 0,
            label,
        });
    }
    Ok(displays)
}

/// Reads the current cursor position in DIP space.
///
/// # Errors
///
/// Returns [`NativeError::Window`] when called off the main thread or when `NSScreen` reports no display
/// (the y flip needs the primary screen height).
#[cfg(target_os = "macos")]
pub fn cursor_screen_point() -> Result<Point> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSScreen};

    let Some(mtm) = MainThreadMarker::new() else {
        return Err(NativeError::Window(
            "the cursor position is main-thread only: NSEvent cannot be read off the main thread"
                .to_string(),
        ));
    };
    let screens = NSScreen::screens(mtm);
    let primary_height = screens
        .iter()
        .next()
        .map(|screen| screen.frame().size.height)
        .ok_or_else(|| {
            NativeError::Window(
                "NSScreen reported no attached display, so the cursor position cannot be converted"
                    .to_string(),
            )
        })?;
    let location = NSEvent::mouseLocation();
    Ok(appkit_point_to_dip(
        Point {
            x: location.x,
            y: location.y,
        },
        primary_height,
    ))
}

#[cfg(target_os = "macos")]
fn to_rect(rect: objc2_foundation::NSRect) -> Rect {
    Rect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
}

/// Reads every attached display.
///
/// # Errors
///
/// Always returns [`NativeError::Window`]: display metrics are only implemented on macOS.
#[cfg(not(target_os = "macos"))]
pub fn list_displays() -> Result<Vec<DisplayInfo>> {
    Err(NativeError::Window(
        "display metrics are only implemented on macOS".to_string(),
    ))
}

/// Reads the current cursor position in DIP space.
///
/// # Errors
///
/// Always returns [`NativeError::Window`]: display metrics are only implemented on macOS.
#[cfg(not(target_os = "macos"))]
pub fn cursor_screen_point() -> Result<Point> {
    Err(NativeError::Window(
        "the cursor position is only implemented on macOS".to_string(),
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        appkit_point_to_dip, appkit_rect_to_dip, dip_to_screen_point, dip_to_screen_rect,
        matching_display, nearest_display, primary_display, screen_to_dip_point,
        screen_to_dip_rect, DisplayInfo, Point, Rect,
    };

    fn display(id: u32, x: f64, y: f64, width: f64, height: f64, scale: f64) -> DisplayInfo {
        DisplayInfo {
            id,
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
            work_area: Rect {
                x,
                y: y + 25.0,
                width,
                height: height - 25.0,
            },
            scale_factor: scale,
            rotation: 0,
            label: format!("display-{id}"),
        }
    }

    fn fixture() -> Vec<DisplayInfo> {
        vec![
            display(1, 0.0, 0.0, 1728.0, 1117.0, 2.0),
            // A second, non-Retina display to the right of the primary one.
            display(2, 1728.0, 0.0, 1920.0, 1080.0, 1.0),
            // A display above the primary one, which is only reachable through a negative DIP y.
            display(3, 0.0, -1080.0, 1728.0, 1080.0, 2.0),
        ]
    }

    #[test]
    fn spec_015_r6f_display_selection_and_conversions_are_pure_and_invertible() {
        let displays = fixture();

        assert_eq!(primary_display(&displays).map(|d| d.id), Some(1));
        assert!(primary_display(&[]).is_none());

        // A point inside a display resolves to that display.
        assert_eq!(
            nearest_display(&displays, Point { x: 100.0, y: 100.0 }).map(|d| d.id),
            Some(1)
        );
        assert_eq!(
            nearest_display(
                &displays,
                Point {
                    x: 2000.0,
                    y: 500.0
                }
            )
            .map(|d| d.id),
            Some(2)
        );
        assert_eq!(
            nearest_display(
                &displays,
                Point {
                    x: 100.0,
                    y: -500.0
                }
            )
            .map(|d| d.id),
            Some(3)
        );
        // A point outside every display resolves to the nearest one.
        assert_eq!(
            nearest_display(
                &displays,
                Point {
                    x: 5000.0,
                    y: 500.0
                }
            )
            .map(|d| d.id),
            Some(2)
        );
        assert!(nearest_display(&[], Point { x: 0.0, y: 0.0 }).is_none());

        // The largest overlap wins, and a rectangle that overlaps nothing falls back to the nearest display.
        let straddling = Rect {
            x: 1600.0,
            y: 0.0,
            width: 400.0,
            height: 400.0,
        };
        assert_eq!(
            matching_display(&displays, straddling).map(|d| d.id),
            Some(2)
        );
        let primary_only = Rect {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 100.0,
        };
        assert_eq!(
            matching_display(&displays, primary_only).map(|d| d.id),
            Some(1)
        );
        let outside = Rect {
            x: 6000.0,
            y: 10.0,
            width: 100.0,
            height: 100.0,
        };
        assert_eq!(matching_display(&displays, outside).map(|d| d.id), Some(2));

        // Conversions scale about each display's own DIP origin and round-trip exactly.
        for candidate in &displays {
            for point in [
                Point { x: 0.0, y: 0.0 },
                Point {
                    x: 123.5,
                    y: 456.25,
                },
                Point {
                    x: candidate.bounds.x + candidate.bounds.width,
                    y: candidate.bounds.y + candidate.bounds.height,
                },
            ] {
                let physical = dip_to_screen_point(candidate, point);
                let back = screen_to_dip_point(candidate, physical);
                assert!(
                    (back.x - point.x).abs() < 1e-9 && (back.y - point.y).abs() < 1e-9,
                    "point round-trip failed for display {}: {point:?} -> {physical:?} -> {back:?}",
                    candidate.id
                );
            }

            let rect = Rect {
                x: candidate.bounds.x + 10.0,
                y: candidate.bounds.y + 20.0,
                width: 300.0,
                height: 200.0,
            };
            let physical_rect = dip_to_screen_rect(candidate, rect);
            let back_rect = screen_to_dip_rect(candidate, physical_rect);
            assert!((back_rect.x - rect.x).abs() < 1e-9);
            assert!((back_rect.y - rect.y).abs() < 1e-9);
            assert!((back_rect.width - rect.width).abs() < 1e-9);
            assert!((back_rect.height - rect.height).abs() < 1e-9);
        }

        // The primary display's own origin does not move, and a Retina display doubles the offset.
        let primary = &displays[0];
        assert_eq!(
            dip_to_screen_point(primary, Point { x: 0.0, y: 0.0 }),
            Point { x: 0.0, y: 0.0 }
        );
        assert_eq!(
            dip_to_screen_point(primary, Point { x: 100.0, y: 50.0 }),
            Point { x: 200.0, y: 100.0 }
        );
        // The non-Retina display scales about its own origin, not the global one.
        let secondary = &displays[1];
        assert_eq!(
            dip_to_screen_point(
                secondary,
                Point {
                    x: 1828.0,
                    y: 100.0
                }
            ),
            Point {
                x: 1828.0,
                y: 100.0
            }
        );

        // AppKit space is bottom-left/up; DIP space is top-left/down.
        let appkit = Rect {
            x: 0.0,
            y: 0.0,
            width: 1728.0,
            height: 1117.0,
        };
        assert_eq!(
            appkit_rect_to_dip(appkit, 1117.0),
            Rect {
                x: 0.0,
                y: 0.0,
                width: 1728.0,
                height: 1117.0
            }
        );
        let above = Rect {
            x: 0.0,
            y: 1117.0,
            width: 1728.0,
            height: 1080.0,
        };
        assert_eq!(
            appkit_rect_to_dip(above, 1117.0),
            Rect {
                x: 0.0,
                y: -1080.0,
                width: 1728.0,
                height: 1080.0
            }
        );
        assert_eq!(
            appkit_point_to_dip(Point { x: 10.0, y: 1100.0 }, 1117.0),
            Point { x: 10.0, y: 17.0 }
        );
    }
}
