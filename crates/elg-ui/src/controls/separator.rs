//! The separator: a thin line between groups, along either axis.

use crate::environment::EnvironmentValues;
use crate::environment::prop::Number;
use crate::environment::prop::{IntoProp, Prop};
use crate::graphics::shapes::Shape;
use crate::layout::modifiers::{FlexibleFrameOptions, ViewExt};
use crate::styles::theme::ThemeColor;
use crate::tree::ElementId;
use crate::view::update::{update_only_child, watch_owned_children};
use crate::view::{IntoView, LowerContext, View, ViewNode};
use elg_geometry::{Axis, EdgeInsets};
use elg_paint::{Color, ShapeStyle};
use std::cell::RefCell;
use std::rc::Rc;

/// A thin line between groups: a horizontal one is as wide as it is offered, as in a vertical stack
/// or a menu, and a vertical one is as tall as it is offered, as in a horizontal stack. Its colour is
/// the outline of the theme, and its thickness and its inset are the tokens `classic.size.separator.*`
/// and `classic.inset.separator`, unless given.
#[derive(Clone)]
pub struct Separator {
    axis: Axis,
    color: Option<Prop<Color>>,
    thickness: Option<f32>,
    inset: Option<f32>,
}

#[crate::dot_helpers]
impl Separator {
    pub fn horizontal() -> Self {
        Self::along(Axis::Horizontal)
    }

    pub fn vertical() -> Self {
        Self::along(Axis::Vertical)
    }

    fn along(axis: Axis) -> Self {
        Self {
            axis,
            color: None,
            thickness: None,
            inset: None,
        }
    }

    /// The colour of the line, instead of the outline of the theme.
    pub fn color(mut self, color: impl IntoProp<Color>) -> Self {
        self.color = Some(color.into_prop());

        self
    }

    /// The thickness of the line, in points.
    pub fn thickness(mut self, thickness: impl Number) -> Self {
        let thickness = thickness.to_f32();
        self.thickness = Some(thickness);

        self
    }

    /// Left clear at both ends of the line.
    pub fn inset(mut self, inset: impl Number) -> Self {
        let inset = inset.to_f32();
        self.inset = Some(inset);

        self
    }
}

impl IntoView for Separator {
    fn into_view(self) -> View {
        View::new(self)
    }
}

impl Separator {
    fn body(&self) -> View {
        let thickness = self
            .thickness
            .unwrap_or_else(|| {
                crate::controls::control::length_here("classic.size.separator.thickness")
            })
            .max(0.0);
        let inset = self
            .inset
            .unwrap_or_else(|| crate::controls::control::length_here("classic.inset.separator"));
        let color = self
            .color
            .clone()
            .unwrap_or_else(|| ThemeColor::Outline.into_prop());
        let line = Shape::rectangle()
            .fill(Prop::from_environment(
                move |environment: &EnvironmentValues| ShapeStyle::Color(color.get(environment)),
            ))
            .into_view();

        match self.axis {
            Axis::Horizontal => line
                .frame_flexible(
                    FlexibleFrameOptions::default()
                        .max_width(f32::INFINITY)
                        .min_height(thickness)
                        .max_height(thickness),
                )
                .padding_insets(EdgeInsets {
                    leading: inset,
                    trailing: inset,
                    ..EdgeInsets::default()
                }),
            Axis::Vertical => line
                .frame_flexible(
                    FlexibleFrameOptions::default()
                        .min_width(thickness)
                        .max_width(thickness)
                        .max_height(f32::INFINITY),
                )
                .padding_insets(EdgeInsets {
                    top: inset,
                    bottom: inset,
                    ..EdgeInsets::default()
                }),
        }
    }
}

impl ViewNode for Separator {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn lower(&self, context: &LowerContext) -> ElementId {
        let body = self.body();
        let child = body.lower_owned(context);
        let id = crate::accessibility::wrap_element(
            context,
            child,
            crate::accessibility::AccessibilitySpec {
                role: Some(crate::accessibility::AccessRole::Separator),
                ..Default::default()
            },
        );

        watch_owned_children(context, id);
        context
            .tree()
            .keep_binding(id, "separator_body", Rc::new(RefCell::new(body)));

        id
    }

    fn update(
        &self,
        old: &dyn ViewNode,
        id: ElementId,
        _depth: usize,
        context: &LowerContext,
    ) -> bool {
        let Some(old) = old.as_any().and_then(|old| old.downcast_ref::<Separator>()) else {
            return false;
        };

        if self.axis != old.axis {
            return false;
        }

        let Some(stored) = context
            .tree()
            .binding(id, "separator_body")
            .and_then(|entry| entry.downcast::<RefCell<View>>().ok())
        else {
            return false;
        };

        let next = self.body();
        let prev = stored.replace(next.clone());

        update_only_child(&next, &prev, id, context)
    }
}
