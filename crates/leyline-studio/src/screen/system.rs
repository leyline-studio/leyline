//! Where the system keeps the profile of the window's monitor (ADR 0174 §4).
//!
//! Linux reads colord over D-Bus, which answers under X11 and Wayland alike,
//! then, in an X11 session only, the root window's `_ICC_PROFILE`. Windows
//! and macOS answer nothing yet: each platform's reading lands with its own
//! check on real hardware.

use std::path::PathBuf;

/// A profile the system pointed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Located {
    /// A file on disk, as colord gives it.
    File(PathBuf),
    /// The profile's bytes, as an X11 property holds them; `name` is what
    /// the preferences line shows.
    Bytes { name: String, icc: Vec<u8> },
}

/// The profile the system assigns to `monitor` (winit's name for it, when
/// the window exists yet), if it says.
pub(super) fn profile(monitor: Option<&str>) -> Option<Located> {
    #[cfg(target_os = "linux")]
    {
        linux::colord(monitor)
            .map(Located::File)
            .or_else(linux::x11_root_profile)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = monitor;
        None
    }
}

/// One display colord knows: the output name it recorded, and its default
/// profile's object path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Display {
    output: Option<String>,
    default_profile: Option<String>,
}

/// Which display's profile applies to `monitor`.
///
/// The one whose recorded output name matches; failing a name (the window
/// does not exist yet, or the compositor names outputs differently), the
/// only display that has a profile, when there is exactly one. With two
/// profiled screens and no name to tell them apart, guessing would be worse
/// than sRGB.
fn choose(monitor: Option<&str>, displays: &[Display]) -> Option<String> {
    if let Some(name) = monitor
        && let Some(display) = displays.iter().find(|d| d.output.as_deref() == Some(name))
    {
        return display.default_profile.clone();
    }
    let mut profiled = displays.iter().filter_map(|d| d.default_profile.as_ref());
    match (profiled.next(), profiled.next()) {
        (Some(only), None) => Some(only.clone()),
        _ => None,
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::OwnedObjectPath;

    use super::{Display, Located, choose};

    const SERVICE: &str = "org.freedesktop.ColorManager";

    /// colord's default profile for the display under `monitor`.
    ///
    /// Every failure is `None`: no system bus, no colord, a display without
    /// a profile. Automatic then says "no profile", which is the truth.
    pub(super) fn colord(monitor: Option<&str>) -> Option<PathBuf> {
        let bus = Connection::system().ok()?;
        let manager = Proxy::new(&bus, SERVICE, "/org/freedesktop/ColorManager", SERVICE).ok()?;
        let devices: Vec<OwnedObjectPath> = manager.call("GetDevicesByKind", &("display",)).ok()?;
        let displays: Vec<Display> = devices
            .into_iter()
            .filter_map(|path| {
                let device =
                    Proxy::new(&bus, SERVICE, path, "org.freedesktop.ColorManager.Device").ok()?;
                let profiles: Vec<OwnedObjectPath> = device.get_property("Profiles").ok()?;
                let metadata: HashMap<String, String> =
                    device.get_property("Metadata").unwrap_or_default();
                Some(Display {
                    output: metadata.get("XRANDR_name").cloned(),
                    default_profile: profiles.first().map(|p| p.as_str().to_owned()),
                })
            })
            .collect();
        let chosen = choose(monitor, &displays)?;
        let profile = Proxy::new(
            &bus,
            SERVICE,
            chosen.as_str(),
            "org.freedesktop.ColorManager.Profile",
        )
        .ok()?;
        let filename: String = profile.get_property("Filename").ok()?;
        (!filename.is_empty()).then(|| PathBuf::from(filename))
    }

    /// The root window's `_ICC_PROFILE`, in an X11 session only (the X ICC
    /// Profiles convention). Under Wayland, an X connection reaches
    /// XWayland, whose root property says nothing about the real outputs.
    pub(super) fn x11_root_profile() -> Option<Located> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

        if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("DISPLAY").is_none() {
            return None;
        }
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let atom = connection
            .intern_atom(true, b"_ICC_PROFILE")
            .ok()?
            .reply()
            .ok()?
            .atom;
        if atom == u32::from(AtomEnum::NONE) {
            return None;
        }
        let reply = connection
            .get_property(false, root, atom, AtomEnum::CARDINAL, 0, u32::MAX / 4)
            .ok()?
            .reply()
            .ok()?;
        (reply.format == 8 && !reply.value.is_empty()).then(|| Located::Bytes {
            name: "_ICC_PROFILE".to_owned(),
            icc: reply.value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(output: Option<&str>, profile: Option<&str>) -> Display {
        Display {
            output: output.map(str::to_owned),
            default_profile: profile.map(str::to_owned),
        }
    }

    #[test]
    fn the_monitor_s_own_display_wins() {
        let displays = [
            display(Some("DP-1"), Some("/p/a")),
            display(Some("HDMI-1"), Some("/p/b")),
        ];
        assert_eq!(choose(Some("HDMI-1"), &displays).as_deref(), Some("/p/b"));
    }

    #[test]
    fn without_a_name_only_a_single_profiled_display_is_trusted() {
        let one = [
            display(Some("DP-1"), Some("/p/a")),
            display(Some("HDMI-1"), None),
        ];
        assert_eq!(choose(None, &one).as_deref(), Some("/p/a"));
        assert_eq!(choose(Some("eDP-1"), &one).as_deref(), Some("/p/a"));
        let two = [
            display(Some("DP-1"), Some("/p/a")),
            display(Some("HDMI-1"), Some("/p/b")),
        ];
        assert_eq!(choose(None, &two), None);
    }

    #[test]
    fn a_named_display_without_a_profile_is_srgb() {
        let displays = [
            display(Some("DP-1"), None),
            display(Some("HDMI-1"), Some("/p/b")),
        ];
        assert_eq!(choose(Some("DP-1"), &displays), None);
    }
}
