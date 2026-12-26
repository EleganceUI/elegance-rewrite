//! The frame clock and the animation that layout uses for the current frame.

use crate::Animation;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static FRAME_TIME: Cell<f64> = const { Cell::new(0.0) };
    static LAYOUT_ANIMATION: RefCell<Option<Rc<Animation>>> = const { RefCell::new(None) };
    static REDUCED_MOTION: Cell<bool> = const { Cell::new(false) };
}

/// The time of the frame being built, in seconds. Everything animated in a frame samples this one
/// instant.
pub fn frame_time() -> f64 {
    FRAME_TIME.with(Cell::get)
}

/// Sets the time of the frame being built. The app calls it once per frame.
pub fn set_frame_time(seconds: f64) {
    FRAME_TIME.with(|time| time.set(seconds));
}

/// The animation that layout changes in this frame run with, if any.
pub fn layout_animation() -> Option<Rc<Animation>> {
    LAYOUT_ANIMATION.with(|animation| animation.borrow().clone())
}

/// Whether reduced motion is active for the current frame or scope.
pub fn reduced_motion_active() -> bool {
    REDUCED_MOTION.with(Cell::get)
}

/// Makes `animation` the layout animation until dropped, then restores the previous one.
pub struct LayoutAnimationScope {
    previous: Option<Rc<Animation>>,
}

impl LayoutAnimationScope {
    /// Sets the layout animation for the guard's lifetime.
    pub fn new(animation: Option<Rc<Animation>>) -> Self {
        Self {
            previous: LAYOUT_ANIMATION.with(|slot| slot.replace(animation)),
        }
    }
}

impl Drop for LayoutAnimationScope {
    fn drop(&mut self) {
        let previous = self.previous.take();
        let _ = LAYOUT_ANIMATION.try_with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Sets whether reduced motion is active for the guard's lifetime, then restores the previous value.
pub struct ReducedMotionScope {
    previous: bool,
}

impl ReducedMotionScope {
    /// Enters a scope with reduced motion set to `reduced`.
    pub fn new(reduced: bool) -> Self {
        Self {
            previous: REDUCED_MOTION.with(|slot| slot.replace(reduced)),
        }
    }
}

impl Drop for ReducedMotionScope {
    fn drop(&mut self) {
        let previous = self.previous;
        let _ = REDUCED_MOTION.try_with(|slot| slot.set(previous));
    }
}
