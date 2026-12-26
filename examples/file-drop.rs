//! OS file drag-and-drop: `cargo run -p eleganceui-examples --example file-drop`.
//!
//! Demonstrates per-view drop zones with live `.on_drop(is_targeted: ..., files: ...)` targeting,
//! window-level drag state (`WindowRef::is_dragging_files`), app-wide fallback handling
//! (`App::on_drop_with`), and cross-platform file reading (`eleganceui::desktop::read_file`).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eleganceui::desktop::read_file;
use eleganceui::prelude::*;
use std::path::PathBuf;

fn summarize_files(target: &str, files: &[PathBuf], at: Point) -> String {
    let entries: Vec<String> = files
        .iter()
        .map(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");

            match read_file(path) {
                Ok(bytes) => format!("{name} ({} bytes)", bytes.len()),
                Err(_) => name.to_owned(),
            }
        })
        .collect();

    format!(
        "{target} received {} at ({:.0}, {:.0})",
        entries.join(", "),
        at.x,
        at.y
    )
}

#[component]
fn DropZone(title: String, accent: Color, status: State<String>) -> impl IntoView {
    let hovering = State::new(false);
    let label = title.clone();

    elg! {
        VStack(spacing: 6) {
            Text(title.clone()).font(.headline)
            Text(move || {
                if hovering.get() {
                    "Release to drop here".to_owned()
                } else {
                    "Drag files over this zone".to_owned()
                }
            })
            .foreground_style(.secondary)
        }
        .frame(max_width: f32::INFINITY, height: 140.0)
        .padding(16)
        .background(move || {
            if hovering.get() {
                accent.with_alpha(0.18)
            } else {
                Color::new(0.5, 0.5, 0.5, 0.08)
            }
        })
        .border(
            move || {
                if hovering.get() {
                    accent
                } else {
                    Color::new(0.5, 0.5, 0.5, 0.3)
                }
            },
            2.0,
        )
        .corner_radius(12)
        .on_drop(
            is_targeted: hovering,
            files: move |files, at| status.set(summarize_files(&label, files, at)),
        )
    }
}

#[component]
fn FileDropDemo(status: State<String>) -> impl IntoView {
    let window = Environment::<WindowKey>::new();
    let window_color = window.clone();

    elg! {
        VStack(spacing: 16) {
            Text("OS File Drag-and-Drop").font(.title2)
            Text(move || {
                if window.get().is_dragging_files() {
                    "Files entering window: drop on a zone or anywhere else for the app fallback"
                        .to_owned()
                } else {
                    "Drag files from your file manager onto either zone or the window background."
                        .to_owned()
                }
            })
            .foreground_style(move || {
                if window_color.get().is_dragging_files() {
                    Color::rgb(0.15, 0.45, 0.95)
                } else {
                    Color::new(0.45, 0.45, 0.48, 1.0)
                }
            })
            HStack(spacing: 16) {
                DropZone(
                    title: "Primary Zone".to_owned(),
                    accent: Color::rgb(0.2, 0.5, 0.95),
                    status: status,
                )
                DropZone(
                    title: "Secondary Zone".to_owned(),
                    accent: Color::rgb(0.15, 0.65, 0.45),
                    status: status,
                )
            }
            Text("{status}").font(.callout)
        }
        .padding(24)
    }
}

fn main() -> Result<std::process::ExitCode, Error> {
    let app = App::new();
    let status = State::new(String::from("No files dropped yet"));

    app.on_drop_with(move |o| {
        o.files(move |files, at| {
            status.set(summarize_files("App fallback", files, at));
        })
    });
    app.window(
        WindowDesc::new("File Drop").size(620, 320),
        FileDropDemo { status },
    );
    app.run()
}
