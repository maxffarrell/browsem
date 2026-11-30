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
        pub fn sync(&mut self, _: &Window, _: f32, _: Option<Plate>) -> bool {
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
        rc::Retained,
        runtime::{AnyObject, Bool},
    };
    use objc2_foundation::NSRect;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    unsafe extern "C" {
        fn browsem_glass_create() -> *mut AnyObject;
        fn browsem_glass_update(
            view: *const AnyObject,
            thickness: f64,
            x: f64,
            y: f64,
            width: f64,
            height: f64,
        );
    }

    #[derive(Default)]
    pub struct Glass {
        host: Option<Retained<AnyObject>>,
        layout: Option<(f32, Option<Plate>, NSRect)>,
    }

    impl Glass {
        pub fn sync(&mut self, window: &Window, thickness: f32, panel: Option<Plate>) -> bool {
            let Ok(handle) = HasWindowHandle::window_handle(window) else {
                return false;
            };
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return false;
            };
            // GPUI renders on the main thread. The hosting view only draws material;
            // GPUI retains the interactive layer and browser focus.
            unsafe {
                let view = handle.ns_view.as_ptr().cast::<AnyObject>();
                let parent: *mut AnyObject = msg_send![view, superview];
                if parent.is_null() {
                    return false;
                }
                let frame: NSRect = msg_send![view, frame];
                if self.layout == Some((thickness, panel, frame)) {
                    return true;
                }
                if self.host.is_none() {
                    let Some(host) = Retained::from_raw(browsem_glass_create()) else {
                        return false;
                    };
                    let _: () = msg_send![parent, addSubview: &*host, positioned: -1isize, relativeTo: view];
                    self.host = Some(host);
                }
                let host = self.host.as_ref().unwrap();
                let _: () = msg_send![host, setFrame: frame];
                let panel = panel.unwrap_or(Plate {
                    x: 0.0,
                    y: 0.0,
                    width: 0.0,
                    height: 0.0,
                    radius: 0.0,
                });
                browsem_glass_update(
                    Retained::as_ptr(host),
                    thickness.into(),
                    panel.x.into(),
                    panel.y.into(),
                    panel.width.into(),
                    panel.height.into(),
                );
                self.layout = Some((thickness, (panel.width > 0.0).then_some(panel), frame));
            }
            true
        }
    }

    impl Drop for Glass {
        fn drop(&mut self) {
            if let Some(host) = &self.host {
                unsafe {
                    let _: () = msg_send![host, removeFromSuperview];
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
