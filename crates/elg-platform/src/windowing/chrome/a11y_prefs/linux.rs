//! Linux accessibility preference probes via `org.freedesktop.portal.Settings`:
//! - `org.gnome.desktop.interface` `enable-animations` (with GTK environment / settings.ini
//!   fallback when the portal is unavailable).
//! - `org.gnome.desktop.interface` `text-scaling-factor`.

use crate::probe::a11y::{clamp_system_text_scale, parse_gtk_enable_animations};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

const DESTINATION: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INTERFACE: &str = "org.freedesktop.portal.Settings";
const GNOME_NAMESPACE: &str = "org.gnome.desktop.interface";
const ENABLE_ANIMATIONS_KEY: &str = "enable-animations";
const TEXT_SCALING_KEY: &str = "text-scaling-factor";

const WAIT_FOR_FIRST: Duration = Duration::from_millis(150);

static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

pub(super) fn follow() {
    if WATCHER_STARTED.swap(true, Ordering::AcqRel) {
        return;
    }

    // Seed reduced motion from GTK fallback immediately so environments without a portal still
    // pick up the user's preference before the first frame.
    if let Some(enabled) = gtk_enable_animations_fallback() {
        let _ = super::set_reduced_motion(!enabled);
    }

    let (answered, first) = sync_channel::<()>(1);
    let timed_out = Arc::new(AtomicBool::new(false));
    let timed_out_bg = timed_out.clone();

    let started = std::thread::Builder::new()
        .name("Elegance accessibility prefs".to_owned())
        .spawn(move || {
            let Some(proxy) = settings_proxy() else {
                let _ = answered.send(());

                return;
            };
            let signals = proxy.receive_signal("SettingChanged");

            if let Some(reduced) = read_reduced_motion(&proxy) {
                let changed = super::set_reduced_motion(reduced);
                if changed && timed_out_bg.load(Ordering::Acquire) {
                    super::notify_reduced_motion(reduced);
                }
            }

            if let Some(scale) = read_text_scale(&proxy) {
                let changed = super::set_text_scale(scale);
                if changed && timed_out_bg.load(Ordering::Acquire) {
                    super::notify_text_scale(super::text_scale());
                }
            }

            let _ = answered.send(());

            for message in signals.into_iter().flatten() {
                let Ok((namespace, key, value)) =
                    message.body().deserialize::<(String, String, OwnedValue)>()
                else {
                    continue;
                };

                if namespace != GNOME_NAMESPACE {
                    continue;
                }

                if key == ENABLE_ANIMATIONS_KEY
                    && let Some(reduced) = reduced_motion_from_portal(&value)
                    && super::set_reduced_motion(reduced)
                {
                    super::notify_reduced_motion(reduced);
                } else if key == TEXT_SCALING_KEY
                    && let Some(scale) = text_scale_from_portal(&value)
                    && super::set_text_scale(scale)
                {
                    super::notify_text_scale(super::text_scale());
                }
            }
        });

    if started.is_ok() {
        if first.recv_timeout(WAIT_FOR_FIRST).is_err() {
            timed_out.store(true, Ordering::Release);
        }
    } else {
        WATCHER_STARTED.store(false, Ordering::Release);
    }
}

fn settings_proxy() -> Option<Proxy<'static>> {
    let connection = Connection::session().ok()?;

    Proxy::new(&connection, DESTINATION, PATH, INTERFACE).ok()
}

fn read_reduced_motion(proxy: &Proxy<'_>) -> Option<bool> {
    ["ReadOne", "Read"].into_iter().find_map(|method| {
        proxy
            .call::<_, _, OwnedValue>(method, &(GNOME_NAMESPACE, ENABLE_ANIMATIONS_KEY))
            .ok()
            .and_then(|value| reduced_motion_from_portal(&value))
    })
}

fn read_text_scale(proxy: &Proxy<'_>) -> Option<f32> {
    ["ReadOne", "Read"].into_iter().find_map(|method| {
        proxy
            .call::<_, _, OwnedValue>(method, &(GNOME_NAMESPACE, TEXT_SCALING_KEY))
            .ok()
            .and_then(|value| text_scale_from_portal(&value))
    })
}

fn reduced_motion_from_portal(value: &Value<'_>) -> Option<bool> {
    match value {
        Value::Bool(enabled) => Some(!*enabled),
        Value::Value(inner) => reduced_motion_from_portal(inner),
        _ => None,
    }
}

fn text_scale_from_portal(value: &Value<'_>) -> Option<f32> {
    match value {
        Value::F64(scale) => Some(clamp_system_text_scale(*scale as f32)),
        Value::Value(inner) => text_scale_from_portal(inner),
        _ => None,
    }
}

fn gtk_enable_animations_fallback() -> Option<bool> {
    if let Ok(raw) = std::env::var("GTK_ENABLE_ANIMATIONS") {
        let trimmed = raw.trim();
        if trimmed == "0" || trimmed.eq_ignore_ascii_case("false") {
            return Some(false);
        }
        if trimmed == "1" || trimmed.eq_ignore_ascii_case("true") {
            return Some(true);
        }
    }

    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;

    for relative in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        if let Ok(contents) = std::fs::read_to_string(config_dir.join(relative))
            && let Some(enabled) = parse_gtk_enable_animations(&contents)
        {
            return Some(enabled);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::{reduced_motion_from_portal, text_scale_from_portal};
    use zbus::zvariant::Value;

    #[test]
    fn portal_values_unwrap_nested_variants_for_motion_and_text_scale() {
        let disabled = Value::Value(Box::new(Value::Bool(false)));
        let enabled = Value::Bool(true);

        assert_eq!(reduced_motion_from_portal(&disabled), Some(true));
        assert_eq!(reduced_motion_from_portal(&enabled), Some(false));
        assert_eq!(reduced_motion_from_portal(&Value::U32(1)), None);

        let scale = Value::Value(Box::new(Value::F64(1.25)));
        assert_eq!(text_scale_from_portal(&scale), Some(1.25));
        assert_eq!(text_scale_from_portal(&Value::F64(4.0)), Some(2.25));
        assert_eq!(text_scale_from_portal(&Value::F64(0.5)), Some(1.0));
    }
}
