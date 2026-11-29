#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plate {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::Plate;
    use gpui_kit::Window;

    #[derive(Default)]
    pub struct Glass;

    impl Glass {
        pub fn sync(&mut self, _: &Window, _: [Plate; 3]) -> bool {
            false
        }
    }

    pub fn detent() {}

    pub fn reduce_motion() -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Plate;
    use gpui_kit::Window;
    use objc2::{
        class, msg_send,
        rc::{Allocated, Retained},
        runtime::{AnyClass, AnyObject, Bool},
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[derive(Default)]
    pub struct Glass {
        plates: Vec<Retained<AnyObject>>,
        layout: Option<([Plate; 3], f64)>,
    }

    impl Glass {
        pub fn sync(&mut self, window: &Window, shape: [Plate; 3]) -> bool {
            let Some(glass_class) = AnyClass::get(c"NSGlassEffectView") else {
                return false;
            };
            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return false;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return false;
            };
            // GPUI calls render on AppKit's main thread. The handle is its live NSView.
            unsafe {
                let view = handle.ns_view.as_ptr().cast::<AnyObject>();
                let parent: *mut AnyObject = msg_send![view, superview];
                if parent.is_null() {
                    return false;
                }
                let bounds: NSRect = msg_send![parent, bounds];
                let height = bounds.size.height;
                if self.layout == Some((shape, height)) {
                    return true;
                }
                let flipped: Bool = msg_send![parent, isFlipped];
                for (index, plate) in shape.iter().enumerate() {
                    let y = if flipped.as_bool() {
                        f64::from(plate.y)
                    } else {
                        height - f64::from(plate.y + plate.height)
                    };
                    let frame = NSRect::new(
                        NSPoint::new(f64::from(plate.x), y),
                        NSSize::new(f64::from(plate.width), f64::from(plate.height)),
                    );
                    if let Some(glass) = self.plates.get(index) {
                        let _: () = msg_send![glass, setFrame: frame];
                    } else {
                        let glass: Allocated<AnyObject> = msg_send![glass_class, alloc];
                        let glass: Retained<AnyObject> = msg_send![glass, initWithFrame: frame];
                        let content: Allocated<AnyObject> = msg_send![class!(NSView), alloc];
                        let content: Retained<AnyObject> = msg_send![content, initWithFrame: NSRect::new(NSPoint::ZERO, frame.size)];
                        let _: () = msg_send![&content, setAutoresizingMask: 18usize];
                        let _: () = msg_send![&glass, setContentView: &*content];
                        let _: () = msg_send![&glass, setCornerRadius: f64::from(plate.radius)];
                        let tint: *mut AnyObject = msg_send![class!(NSColor), colorWithSRGBRed: 0.13f64, green: 0.15f64, blue: 0.16f64, alpha: 0.72f64];
                        let _: () = msg_send![&glass, setTintColor: tint];
                        let _: () = msg_send![parent, addSubview: &*glass, positioned: -1isize, relativeTo: view];
                        self.plates.push(glass);
                    }
                }
                self.layout = Some((shape, height));
            }
            true
        }
    }

    impl Drop for Glass {
        fn drop(&mut self) {
            for glass in &self.plates {
                unsafe {
                    let _: () = msg_send![glass, removeFromSuperview];
                }
            }
        }
    }

    pub fn detent() {
        unsafe {
            let performer: *mut AnyObject =
                msg_send![class!(NSHapticFeedbackManager), defaultPerformer];
            // NSHapticFeedbackPatternAlignment, NSHapticFeedbackPerformanceTimeNow.
            let _: () =
                msg_send![performer, performFeedbackPattern: 1isize, performanceTime: 1usize];
        }
    }

    pub fn reduce_motion() -> bool {
        unsafe {
            let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
            let value: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
            value.as_bool()
        }
    }
}

pub use imp::{Glass, detent, reduce_motion};
