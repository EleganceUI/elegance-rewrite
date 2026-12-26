//! System reduced motion, dynamic text scale, and safe-area insets flow from `elg-platform`
//! through `elg-app` into `ViewContent`'s `EnvironmentValues` and update live on platform events.

mod common;

use common::*;
use elg_app::{Built, FrameRequest, ViewContent, WindowContent, WindowDesc};
use elg_geometry::SafeAreaInsets;
use elg_ui::{
    Component, DynamicTypeScaleKey, EffectsExt, Environment, IntoView, Rectangle, ReducedMotionKey,
    SafeAreaInsetsKey, ShapeExt, ThemeColor, ViewExt,
};
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    reduced_motion: bool,
    text_scale: f32,
    safe_area: SafeAreaInsets,
}

struct EnvProbe {
    recorded: Rc<RefCell<Vec<Snapshot>>>,
}

impl Component for EnvProbe {
    fn body(&self) -> impl IntoView {
        let reduced = Environment::<ReducedMotionKey>::new();
        let scale = Environment::<DynamicTypeScaleKey>::new();
        let safe = Environment::<SafeAreaInsetsKey>::new();
        let recorded = self.recorded.clone();

        Rectangle
            .fill(ThemeColor::Background)
            .into_view()
            .frame(10.0, 10.0)
            .opacity(move || {
                recorded.borrow_mut().push(Snapshot {
                    reduced_motion: reduced.get(),
                    text_scale: scale.get(),
                    safe_area: safe.get(),
                });

                1.0
            })
    }
}

struct Spy {
    inner: ViewContent,
    requests: Rc<RefCell<Vec<Snapshot>>>,
    on_build: Box<dyn FnMut(usize)>,
}

impl WindowContent for Spy {
    fn build(&mut self, request: &FrameRequest) -> Built {
        let built = self.inner.build(request);

        self.requests.borrow_mut().push(Snapshot {
            reduced_motion: request.reduced_motion,
            text_scale: request.text_scale,
            safe_area: request.safe_area_insets,
        });

        let count = self.requests.borrow().len();
        (self.on_build)(count);

        built
    }

    fn changed(&mut self) -> bool {
        self.inner.changed()
    }
}

#[test]
fn reduced_motion_text_scale_and_safe_area_flow_from_platform_to_environment_and_update_live() {
    if !have_gpu() {
        return;
    }

    let _one = one_at_a_time();
    let mut h = Harness::new();
    let handle = h.app.handle();
    let control = h.control.clone();
    let log = h.control.clone();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let env_snapshots = Rc::new(RefCell::new(Vec::new()));

    let initial_safe = SafeAreaInsets::new(44.0, 0.0, 34.0, 0.0);
    let updated_safe = SafeAreaInsets::new(59.0, 12.0, 21.0, 12.0);

    h.control.initial_reduced_motion.set(true);
    h.control.initial_text_scale.set(1.5);
    h.control.initial_safe_area_insets.set(initial_safe);

    h.app.window(
        WindowDesc::new("a11y").size(80, 60),
        Spy {
            inner: ViewContent::new(
                EnvProbe {
                    recorded: env_snapshots.clone(),
                }
                .into_view(),
            ),
            requests: requests.clone(),
            on_build: Box::new(move |number| {
                let window = log.created.borrow()[0].0;

                match number {
                    1 => {
                        control.set_reduced_motion(window, false);
                        control.set_text_scale(window, 1.25);
                        control.set_safe_area_insets(window, updated_safe);
                    }
                    _ => handle.quit(),
                }
            }),
        },
    );

    h.run().expect("run finishes cleanly");

    let requests = requests.borrow();
    assert!(requests.len() >= 2);
    assert_eq!(
        requests[0],
        Snapshot {
            reduced_motion: true,
            text_scale: 1.5,
            safe_area: initial_safe,
        }
    );
    assert_eq!(
        requests[1],
        Snapshot {
            reduced_motion: false,
            text_scale: 1.25,
            safe_area: updated_safe,
        }
    );

    let env_snapshots = env_snapshots.borrow();
    assert!(
        env_snapshots.contains(&Snapshot {
            reduced_motion: true,
            text_scale: 1.5,
            safe_area: initial_safe,
        }),
        "environment should see initial platform values: {env_snapshots:?}"
    );
    assert_eq!(
        env_snapshots.last().unwrap(),
        &Snapshot {
            reduced_motion: false,
            text_scale: 1.25,
            safe_area: updated_safe,
        }
    );
}
