//! Multi-tab DevTools shell for the inspector window: top tab bar (`Pick`, `Inspector`,
//! `Performance`, `Accessibility`, status chip, `Refresh`), split `Inspector` tab with tree +
//! `Layout` / `Properties` sub-tabs, `Performance` telemetry tab, and `Accessibility` tab.

mod access;
mod layout;
mod perf;
mod properties;
mod tree;

use super::model::{DetailTab, InspectorTab, Model};
use elg_geometry::Alignment;
use elg_platform::Key;
use elg_ui::{
    AccessibilityExt, Button, ButtonExt, DecorationExt, EffectsExt, EventExt, Font, FontExt,
    HSplitView, HStack, If, Image, IntoProp, IntoView, KeyEvent, KeyKind, PlainButtonStyle, Prop,
    Rectangle, Separator, Shape, Spacer, Text, ThemeColor, VStack, View, ViewExt, Weight,
};
use std::rc::Rc;

/// The font of the inspector: compact, as it is a developer tool.
fn small() -> Font {
    Font::platform(12.0, Weight::Regular)
}

pub(crate) fn view(model: &Rc<Model>) -> View {
    let model = model.clone();

    // Defer building the view (and its `Computed` nodes) until `Mount` lowers it inside a `Scope`,
    // so closing the inspector window disposes them and releases `Rc<Model>`.
    View::component(move || build_view(&model))
}

fn build_view(model: &Rc<Model>) -> View {
    let header = top_bar(model);

    let inspector_body = {
        let m = model.clone();
        If::new(
            move || m.tab.get() == InspectorTab::Inspector,
            inspector_tab(model),
        )
    };
    let perf_body = {
        let m = model.clone();
        If::new(
            move || m.tab.get() == InspectorTab::Performance,
            perf::performance_tab(model),
        )
    };
    let access_body = {
        let m = model.clone();
        If::new(
            move || m.tab.get() == InspectorTab::Accessibility,
            access::accessibility_tab(model),
        )
    };

    let nav_keys = {
        let model = model.clone();
        move |event: &KeyEvent| -> bool {
            if event.kind != KeyKind::Down || model.tab.peek() != InspectorTab::Inspector {
                return false;
            }
            match event.key {
                Key::Up => {
                    model.move_selection(-1);
                    true
                }
                Key::Down => {
                    model.move_selection(1);
                    true
                }
                Key::Left => {
                    model.collapse_or_parent();
                    true
                }
                Key::Right => {
                    model.expand_or_child();
                    true
                }
                _ => false,
            }
        }
    };

    VStack::new()
        .spacing(8)
        .child(header)
        .child(Separator::horizontal())
        .child(inspector_body)
        .child(perf_body)
        .child(access_body)
        .into_view()
        .padding(10)
        .font(small())
        .on_key(nav_keys)
}

fn top_bar(model: &Rc<Model>) -> View {
    let pick = {
        let color_model = model.clone();
        let bg_model = model.clone();
        let label_model = model.clone();
        let act_model = model.clone();

        let accent: Prop<elg_paint::Color> = ThemeColor::Accent.into_prop();
        let primary: Prop<elg_paint::Color> = ThemeColor::Primary.into_prop();
        let icon_color: Prop<elg_paint::Color> = Prop::from_environment(move |env| {
            if color_model.picking.get() {
                accent.get(env)
            } else {
                primary.get(env)
            }
        });
        let bg = Shape::rounded_rectangle(5.0)
            .fill(ThemeColor::Accent)
            .opacity(move || if bg_model.picking.get() { 0.24 } else { 0.0 });
        let icon = Image::system("phosphor.crosshair")
            .into_view()
            .font(Font::platform(16.0, Weight::Regular))
            .foreground_style(icon_color)
            .padding_with(|p| p.horizontal(6).vertical(4))
            .background_view(bg);

        Button::new(icon, move || {
            act_model.set_picking(!act_model.picking.peek());
        })
        .button_style(PlainButtonStyle)
        .accessibility_label(move || {
            if label_model.picking.get() {
                "Picking…".to_owned()
            } else {
                "Pick".to_owned()
            }
        })
    };

    let refresh = {
        let model = model.clone();

        Button::new("Refresh", move || {
            model.refresh();
            if model.tab.peek() == InspectorTab::Accessibility {
                model.select_tab(InspectorTab::Accessibility);
            }
        })
    };

    let status = {
        let model = model.clone();
        Text::new(move || {
            let stats = model.stats.get();
            let fps = model.perf.with(|p| p.shown_fps);
            if fps > 0 {
                format!(
                    "{fps} fps · {:.2} ms · {} views · {} cmds",
                    stats.build_ms, stats.elements, stats.commands
                )
            } else {
                format!(
                    "{:.2} ms · {} views · {} cmds",
                    stats.build_ms, stats.elements, stats.commands
                )
            }
        })
        .font(Font::platform(11.0, Weight::Regular))
        .foreground_style(ThemeColor::Secondary)
        .line_limit(1)
    };

    HStack::new()
        .spacing(8)
        .child(pick)
        .child(tab_button(model, "Inspector", InspectorTab::Inspector))
        .child(tab_button(model, "Performance", InspectorTab::Performance))
        .child(tab_button(
            model,
            "Accessibility",
            InspectorTab::Accessibility,
        ))
        .child(Spacer::new())
        .child(
            Text::new(model.title.clone())
                .font(Font::platform(11.0, Weight::Semibold))
                .foreground_style(ThemeColor::Secondary)
                .line_limit(1),
        )
        .child(status)
        .child(refresh)
        .into_view()
}

fn tab_button(model: &Rc<Model>, label: &'static str, tab: InspectorTab) -> View {
    let bg = {
        let model = model.clone();
        Shape::rounded_rectangle(5.0)
            .fill(ThemeColor::Accent)
            .opacity(move || if model.tab.get() == tab { 0.24 } else { 0.0 })
    };
    let click = {
        let model = model.clone();
        move |_: &elg_ui::ClickEvent| model.select_tab(tab)
    };

    Text::new(label)
        .font(Font::platform(12.0, Weight::Medium))
        .into_view()
        .padding_with(|p| p.horizontal(10).vertical(4))
        .background_view(bg)
        .content_shape(Rectangle)
        .on_click(click)
}

fn inspector_tab(model: &Rc<Model>) -> View {
    HSplitView::new()
        .pane(tree::tree_pane(model))
        .pane(detail_pane(model))
        .into_view()
        .frame_with(|o| o.max_width(f32::INFINITY).max_height(f32::INFINITY))
}

fn detail_pane(model: &Rc<Model>) -> View {
    let subtabs = HStack::new()
        .spacing(4)
        .child(detail_subtab_button(model, "Layout", DetailTab::Layout))
        .child(detail_subtab_button(
            model,
            "Properties",
            DetailTab::Properties,
        ))
        .child(Spacer::new())
        .into_view()
        .padding_with(|p| p.horizontal(6).vertical(4));

    let layout_view = {
        let m = model.clone();
        If::new(
            move || m.detail_tab.get() == DetailTab::Layout,
            layout::layout_panel(model),
        )
    };
    let props_view = {
        let m = model.clone();
        If::new(
            move || m.detail_tab.get() == DetailTab::Properties,
            properties::properties_panel(model),
        )
    };

    VStack::new()
        .spacing(0)
        .child(subtabs)
        .child(Separator::horizontal())
        .child(layout_view)
        .child(props_view)
        .into_view()
        .background_in(ThemeColor::Surface, Shape::rounded_rectangle(8.0))
        .frame_with(|o| {
            o.min_width(220)
                .ideal_width(320)
                .max_width(480)
                .max_height(f32::INFINITY)
                .alignment(Alignment::TOP_LEADING)
        })
}

fn detail_subtab_button(model: &Rc<Model>, label: &'static str, tab: DetailTab) -> View {
    let bg = {
        let model = model.clone();
        Shape::rounded_rectangle(4.0)
            .fill(ThemeColor::Accent)
            .opacity(move || {
                if model.detail_tab.get() == tab {
                    0.22
                } else {
                    0.0
                }
            })
    };
    let click = {
        let model = model.clone();
        move |_: &elg_ui::ClickEvent| model.select_detail_tab(tab)
    };

    Text::new(label)
        .font(Font::platform(11.0, Weight::Medium))
        .into_view()
        .padding_with(|p| p.horizontal(8).vertical(3))
        .background_view(bg)
        .content_shape(Rectangle)
        .on_click(click)
}

#[cfg(test)]
mod tests {
    use super::*;
    use elg_geometry::{Point, ProposedSize, Size};
    use elg_reactive::flush_effects;
    use elg_ui::{
        AccessRole, EnvironmentValues, InspectedTree, Mount, TreeRef, build_accessibility_tree,
    };

    /// The texts and buttons that a screen reader reads in the window.
    fn labels(tree: &TreeRef, root: elg_ui::ElementId) -> Vec<String> {
        build_accessibility_tree(tree, root, "Inspector", Size::new(860.0, 560.0), None)
            .nodes
            .into_iter()
            .filter(|node| matches!(node.info.role, AccessRole::Label | AccessRole::Button))
            .map(|node| node.info.label)
            .collect()
    }

    fn lay_out(tree: &TreeRef, root: elg_ui::ElementId) {
        tree.place_settled(
            root,
            Point::default(),
            ProposedSize {
                width: Some(860.0),
                height: Some(560.0),
            },
        );
    }

    #[test]
    fn the_window_shows_the_rows_and_what_is_known_of_the_one_that_is_selected_and_folding_hides() {
        // The window that is inspected: a stack of two texts.
        let target = TreeRef::new();
        let shown = VStack::new()
            .child(Text::new("Hello"))
            .child(Text::new("World"))
            .into_view();
        let target_mount = Mount::new(&target, &shown, EnvironmentValues::new());

        lay_out(&target, target_mount.root());

        let model = Model::new("Notes", InspectedTree::new(&target, target_mount.root()));

        // The inspector window.
        let tool = TreeRef::new();
        let content = view(&model);
        let mount = Mount::new(&tool, &content, EnvironmentValues::new());

        lay_out(&tool, mount.root());

        let first = labels(&tool, mount.root());

        assert!(first.contains(&"Notes".to_owned()), "{first:?}");
        assert!(first.contains(&"Refresh".to_owned()), "{first:?}");
        assert!(first.contains(&"VStack".to_owned()), "{first:?}");
        assert!(first.contains(&"Hello".to_owned()), "{first:?}");
        assert!(first.contains(&"World".to_owned()), "{first:?}");
        assert!(
            first.contains(&"Select a view in the tree.".to_owned()),
            "{first:?}"
        );

        // Selecting a row tells of it in both Layout and Properties sub-tabs.
        let rows = model.rows.get();

        model.select(Some(rows[1].id));
        flush_effects();
        lay_out(&tool, mount.root());

        let selected = labels(&tool, mount.root());

        assert!(selected.contains(&"frame".to_owned()), "{selected:?}");
        assert!(selected.contains(&"children".to_owned()), "{selected:?}");
        assert!(
            !selected.contains(&"Select a view in the tree.".to_owned()),
            "{selected:?}"
        );

        // Switching to Performance and Accessibility tabs renders their panels cleanly.
        model.select_tab(InspectorTab::Performance);
        flush_effects();
        lay_out(&tool, mount.root());
        let perf_labels = labels(&tool, mount.root());
        assert!(
            perf_labels.contains(&"Frame Intervals".to_owned()),
            "{perf_labels:?}"
        );

        model.select_tab(InspectorTab::Accessibility);
        flush_effects();
        lay_out(&tool, mount.root());
        let access_labels = labels(&tool, mount.root());
        assert!(
            access_labels
                .iter()
                .any(|l| l.contains("accessibility nodes")),
            "{access_labels:?}"
        );

        // Switching back to Inspector and folding the stack hides what is inside it.
        model.select_tab(InspectorTab::Inspector);
        model.toggle(rows[0].id);
        flush_effects();
        lay_out(&tool, mount.root());

        let folded = labels(&tool, mount.root());

        assert!(!folded.contains(&"World".to_owned()), "{folded:?}");
        assert!(folded.contains(&"VStack".to_owned()), "{folded:?}");
    }

    #[test]
    fn the_mark_of_the_selected_row_is_as_high_as_the_row_and_as_wide_as_the_tree() {
        let target = TreeRef::new();
        let shown = VStack::new()
            .child(Text::new("Hello"))
            .child(Text::new("World"))
            .into_view();
        let target_mount = Mount::new(&target, &shown, EnvironmentValues::new());

        lay_out(&target, target_mount.root());

        let model = Model::new("Notes", InspectedTree::new(&target, target_mount.root()));
        let tool = TreeRef::new();
        let content = view(&model);
        let mount = Mount::new(&tool, &content, EnvironmentValues::new());

        lay_out(&tool, mount.root());

        let rows = model.rows.get();

        model.select(Some(rows[1].id));
        flush_effects();
        lay_out(&tool, mount.root());

        fn rects(commands: &[elg_render::display::Command], out: &mut Vec<elg_geometry::Rect>) {
            for command in commands {
                match command {
                    elg_render::display::Command::Rect(rect) => out.push(rect.rect),
                    elg_render::display::Command::Scroll(scroll) => rects(&scroll.children, out),
                    elg_render::display::Command::Clip(clip) => rects(&clip.children, out),
                    _ => {}
                }
            }
        }

        let mut found = Vec::new();

        rects(&tool.paint(mount.root(), 1.0).commands, &mut found);

        let marks: Vec<_> = found
            .into_iter()
            .filter(|rect| rect.width > 300.0 && rect.height < 100.0)
            .collect();

        assert!(
            marks.iter().any(|rect| rect.height >= 14.0),
            "no mark as high as a row: {marks:?}"
        );
    }

    #[test]
    fn every_row_is_there_again_after_the_window_was_made_small_and_large_quickly() {
        let target = TreeRef::new();
        let mut stack = VStack::new();

        for n in 0..40 {
            stack = stack.child(Text::new(format!("row {n}")));
        }

        let shown = stack.into_view();
        let target_mount = Mount::new(&target, &shown, EnvironmentValues::new());

        lay_out(&target, target_mount.root());

        let model = Model::new("Notes", InspectedTree::new(&target, target_mount.root()));
        let tool = TreeRef::new();
        let content = view(&model);
        let mount = Mount::new(&tool, &content, EnvironmentValues::new());

        let frame_at = |width: f32, height: f32| {
            flush_effects();

            let _ = elg_ui::build_frame(
                &tool,
                mount.root(),
                Size::new(width, height),
                1.0,
                elg_paint::Color::WHITE,
            );

            flush_effects();
        };

        frame_at(860.0, 560.0);

        let at_first = labels(&tool, mount.root()).len();

        for round in 0..60 {
            for step in 0..8 {
                let height = if step < 4 {
                    560.0 - step as f32 * 110.0
                } else {
                    120.0 + (step - 4) as f32 * 110.0
                };

                frame_at(860.0, height + (round % 5) as f32);
            }
        }

        frame_at(860.0, 560.0);

        let at_last = labels(&tool, mount.root()).len();

        assert_eq!(at_first, at_last, "rows went and did not come back");
    }

    #[test]
    fn at_any_size_the_rows_made_are_those_a_new_window_of_that_size_makes() {
        let target = TreeRef::new();
        let mut stack = VStack::new();

        for n in 0..30 {
            stack = stack.child(Text::new(format!("row {n}")));
        }

        let shown = stack.into_view();
        let target_mount = Mount::new(&target, &shown, EnvironmentValues::new());

        lay_out(&target, target_mount.root());

        let model = Model::new("Notes", InspectedTree::new(&target, target_mount.root()));
        let tool = TreeRef::new();
        let content = view(&model);
        let mount = Mount::new(&tool, &content, EnvironmentValues::new());

        let frame = |tree: &TreeRef, root: elg_ui::ElementId, height: f32| {
            flush_effects();

            let _ = elg_ui::build_frame(
                tree,
                root,
                Size::new(860.0, height),
                1.0,
                elg_paint::Color::WHITE,
            );

            flush_effects();
        };
        let rows_at = |height: f32| {
            let fresh_tree = TreeRef::new();
            let fresh_content = view(&model);
            let fresh = Mount::new(&fresh_tree, &fresh_content, EnvironmentValues::new());

            frame(&fresh_tree, fresh.root(), height);

            labels(&fresh_tree, fresh.root()).len()
        };

        let mut seed = 12345_u64;
        let mut worst = None;

        for step in 0..400 {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);

            let height = 140.0 + ((seed >> 33) % 560) as f32;

            frame(&tool, mount.root(), height);

            let made = labels(&tool, mount.root()).len();
            let expected = rows_at(height);

            if made < expected && worst.is_none() {
                worst = Some((step, height, made, expected));
            }
        }

        assert_eq!(
            worst, None,
            "(step, height, rows made, rows a new window makes): rows are missing"
        );
    }

    fn collect_scrolls(
        commands: &[elg_render::display::Command],
        out: &mut Vec<(elg_geometry::Rect, Point)>,
    ) {
        for command in commands {
            match command {
                elg_render::display::Command::Scroll(scroll) => {
                    out.push((scroll.viewport, scroll.offset));
                    collect_scrolls(&scroll.children, out);
                }
                elg_render::display::Command::Clip(clip) => collect_scrolls(&clip.children, out),
                _ => {}
            }
        }
    }

    fn deep_nested_view(depth: usize, leaf: &'static str) -> View {
        let mut current = Text::new(leaf).into_view();

        for level in 0..depth {
            current = if level % 2 == 0 {
                VStack::new().spacing(0).child(current).into_view()
            } else {
                HStack::new().spacing(0).child(current).into_view()
            };
        }

        current
    }

    fn env_with_fonts() -> EnvironmentValues {
        let mut env = EnvironmentValues::new();
        env.set::<elg_ui::FontsKey>(Some(elg_ui::Fonts::bundled(
            elg_text::FontLibrary::new(),
            None,
        )));

        env
    }

    #[test]
    fn deeply_nested_tree_rows_and_breadcrumbs_stay_single_line_and_scroll_horizontally() {
        let env = env_with_fonts();
        let target = TreeRef::new();
        let shown = deep_nested_view(26, "DeepLeafTarget");
        let target_mount = Mount::new(&target, &shown, env.clone());

        lay_out(&target, target_mount.root());

        let model = Model::new("Deep", InspectedTree::new(&target, target_mount.root()));
        let rows = model.rows.get();
        let leaf = rows
            .iter()
            .find(|row| row.info.detail == "DeepLeafTarget")
            .expect("deep leaf row exists");

        assert!(leaf.depth >= 25, "expected depth >= 25, got {}", leaf.depth);

        let tool = TreeRef::new();
        let content = view(&model);
        let mount = Mount::new(&tool, &content, env);
        let lay_out_at = |width: f32, height: f32| {
            tool.place_settled(
                mount.root(),
                Point::default(),
                ProposedSize {
                    width: Some(width),
                    height: Some(height),
                },
            );
        };

        lay_out_at(700.0, 520.0);

        // Select the deepest leaf so the breadcrumb trail spans all 27 ancestors.
        model.select(Some(leaf.id));
        flush_effects();
        lay_out_at(700.0, 520.0);

        // Every visible label in the inspector (tree rows, badges, dimensions, breadcrumbs) must
        // stay strictly single-line with no vertical wrapping.
        let access = build_accessibility_tree(
            &tool,
            mount.root(),
            "Inspector",
            Size::new(700.0, 520.0),
            None,
        );
        let wrapped: Vec<_> = access
            .nodes
            .iter()
            .filter(|node| node.info.role == AccessRole::Label && node.bounds.height >= 24.0)
            .map(|node| (node.info.label.clone(), node.bounds))
            .collect();

        assert!(
            wrapped.is_empty(),
            "labels wrapped vertically in deep tree / breadcrumbs: {wrapped:?}"
        );

        let mut scrolls = Vec::new();
        collect_scrolls(&tool.paint(mount.root(), 1.0).commands, &mut scrolls);

        // Tree list scroll view is tall; breadcrumb bar scroll view is compact and single-line.
        let breadcrumb_scroll = scrolls
            .iter()
            .copied()
            .find(|(viewport, _)| viewport.height < 40.0)
            .expect("breadcrumb bar should be a horizontal scroll view");

        assert!(
            breadcrumb_scroll.0.height >= 20.0 && breadcrumb_scroll.0.height <= 34.0,
            "breadcrumb bar height should stay single-line and bounded: {:?}",
            breadcrumb_scroll.0
        );
        assert!(
            model.breadcrumb_scroll.offset().x > 0.0,
            "breadcrumb bar should auto-scroll horizontally to show the trailing selected element"
        );
        assert!(
            (breadcrumb_scroll.1.x - model.breadcrumb_scroll.offset().x).abs() <= 1.0,
            "painted breadcrumb offset {:?} should match position {:?}",
            breadcrumb_scroll.1,
            model.breadcrumb_scroll.offset()
        );

        // The selected trailing crumb ("Text") must be drawn inside the breadcrumb viewport.
        let trailing_crumb = access
            .nodes
            .iter()
            .filter(|node| {
                node.info.role == AccessRole::Label
                    && node.info.label == "Text"
                    && node.bounds.y >= breadcrumb_scroll.0.y - 1.0
                    && node.bounds.max_y() <= breadcrumb_scroll.0.max_y() + 1.0
            })
            .max_by(|a, b| a.bounds.max_x().total_cmp(&b.bounds.max_x()))
            .expect("trailing selected crumb should exist in breadcrumb bar");

        assert!(
            trailing_crumb.bounds.x >= breadcrumb_scroll.0.x - 1.0
                && trailing_crumb.bounds.max_x() <= breadcrumb_scroll.0.max_x() + 1.0,
            "trailing crumb {:?} should be visible inside breadcrumb viewport {:?}",
            trailing_crumb.bounds,
            breadcrumb_scroll.0
        );

        // The tree list itself scrolls horizontally to reveal deeply indented rows.
        model
            .scroll
            .scroll_to_offset(Point::new(f32::INFINITY, 0.0), false);
        lay_out_at(700.0, 520.0);

        assert!(
            model.scroll.offset().x > 0.0,
            "deeply nested tree list should scroll horizontally, got {:?}",
            model.scroll.offset()
        );

        // Selecting the root shrinks the breadcrumb trail back so its scroll offset resets to 0.
        model.select(Some(rows[0].id));
        flush_effects();
        lay_out_at(700.0, 520.0);

        assert_eq!(model.breadcrumb_scroll.offset().x, 0.0);
    }

    #[test]
    fn shallow_tree_rows_fill_viewport_width_without_horizontal_scroll_and_follow_resizes() {
        let env = env_with_fonts();
        let target = TreeRef::new();
        let shown = VStack::new()
            .child(Text::new("Hello"))
            .child(Text::new("World"))
            .into_view();
        let target_mount = Mount::new(&target, &shown, env.clone());

        lay_out(&target, target_mount.root());

        let model = Model::new("Shallow", InspectedTree::new(&target, target_mount.root()));
        let rows = model.rows.get();
        let tool = TreeRef::new();
        let content = view(&model);
        let mount = Mount::new(&tool, &content, env);

        let lay_out_at = |width: f32| {
            tool.place_settled(
                mount.root(),
                Point::default(),
                ProposedSize {
                    width: Some(width),
                    height: Some(560.0),
                },
            );
        };

        model.select(Some(rows[1].id));
        flush_effects();
        lay_out_at(860.0);

        // Shallow tree fits in the pane so horizontal scrolling stays at 0.
        model
            .scroll
            .scroll_to_offset(Point::new(f32::INFINITY, 0.0), false);
        lay_out_at(860.0);
        assert_eq!(model.scroll.offset().x, 0.0);

        // Widening the inspector stretches the row highlight with the pane without introducing
        // horizontal overflow.
        let widest_mark = |tree: &TreeRef| -> f32 {
            fn collect(
                commands: &[elg_render::display::Command],
                out: &mut Vec<elg_geometry::Rect>,
            ) {
                for command in commands {
                    match command {
                        elg_render::display::Command::Rect(rect) => out.push(rect.rect),
                        elg_render::display::Command::Scroll(scroll) => {
                            collect(&scroll.children, out)
                        }
                        elg_render::display::Command::Clip(clip) => collect(&clip.children, out),
                        _ => {}
                    }
                }
            }

            let mut rects = Vec::new();
            collect(&tree.paint(mount.root(), 1.0).commands, &mut rects);
            rects
                .into_iter()
                .filter(|r| r.height >= 14.0 && r.height < 40.0)
                .map(|r| r.width)
                .fold(0.0_f32, f32::max)
        };

        let at_860 = widest_mark(&tool);
        lay_out_at(1120.0);
        let at_1120 = widest_mark(&tool);

        assert!(
            at_1120 > at_860 + 100.0,
            "row mark should expand with the viewport on resize ({at_860} -> {at_1120})"
        );
        assert_eq!(model.scroll.offset().x, 0.0);
    }
}
