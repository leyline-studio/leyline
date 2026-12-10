//! Where the system keeps the profile of the window's monitor (ADR 0174 §4).
//!
//! Linux reads colord over D-Bus, which answers under X11 and Wayland alike,
//! then, in an X11 session only, the root window's `_ICC_PROFILE`. Windows
//! asks GDI for the ICM profile of the monitor's display device. macOS
//! answers nothing until it is measured on a Mac (ADR 0174 §4).

use std::path::PathBuf;

/// Whether *Automatic* reads anything on this platform at all.
pub(super) const READS_PROFILES: bool = cfg!(any(target_os = "linux", windows));

/// A profile the system pointed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Located {
    /// A file on disk, as colord gives it.
    File(PathBuf),
    /// The profile's bytes, as an X11 property holds them; `name` is what
    /// the preferences line shows.
    #[cfg(target_os = "linux")]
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
    #[cfg(windows)]
    {
        windows::icm_profile(monitor).map(Located::File)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = monitor;
        None
    }
}

#[cfg(any(target_os = "linux", test))]
/// One display colord knows: the output name it recorded, and its default
/// profile's object path.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Display {
    output: Option<String>,
    default_profile: Option<String>,
}

#[cfg(any(target_os = "linux", test))]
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

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "three Win32 calls with no safe wrapper: a display DC, its ICM profile, and the DC's release (ADR 0174 §4)"
)]
mod windows {
    use std::path::PathBuf;

    use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, GetDC, HDC, ReleaseDC};
    use windows_sys::Win32::UI::ColorSystem::GetICMProfileW;

    /// The profile Windows assigns to `monitor` (winit's name for it, the
    /// `\\.\DISPLAYn` device), or to the primary screen when there is no
    /// name yet.
    pub(super) fn icm_profile(monitor: Option<&str>) -> Option<PathBuf> {
        match monitor {
            Some(device) => {
                let wide: Vec<u16> = device.encode_utf16().chain([0]).collect();
                // SAFETY: `wide` is NUL-terminated and outlives the call; the
                // port and the device mode may be null for a display device.
                let dc = unsafe {
                    CreateDCW(
                        wide.as_ptr(),
                        wide.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                    )
                };
                if dc.is_null() {
                    return None;
                }
                let profile = profile_of(dc);
                // SAFETY: `dc` came from `CreateDCW` above and is deleted once.
                unsafe { DeleteDC(dc) };
                profile
            }
            None => {
                // SAFETY: a null window asks for the whole screen's DC.
                let dc = unsafe { GetDC(std::ptr::null_mut()) };
                if dc.is_null() {
                    return None;
                }
                let profile = profile_of(dc);
                // SAFETY: `dc` came from `GetDC(null)` and is released once.
                unsafe { ReleaseDC(std::ptr::null_mut(), dc) };
                profile
            }
        }
    }

    fn profile_of(dc: HDC) -> Option<PathBuf> {
        let mut buffer = [0u16; 1024];
        let mut length = u32::try_from(buffer.len()).ok()?;
        // SAFETY: `length` holds the buffer's size in characters, as the
        // function requires, and `buffer` lives across the call.
        let found = unsafe { GetICMProfileW(dc, &mut length, buffer.as_mut_ptr()) };
        if found == 0 {
            return None;
        }
        let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        let path = PathBuf::from(String::from_utf16_lossy(&buffer[..end]));
        (!path.as_os_str().is_empty()).then_some(path)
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

    /// Windows always answers: a screen nobody profiled still carries the
    /// system's sRGB profile. Run on Windows itself, never under Wine
    /// (`windows-cross-build-setup`).
    #[cfg(windows)]
    #[test]
    fn windows_names_an_existing_profile_for_the_primary_screen() {
        let primary = windows::icm_profile(None);
        eprintln!("primary screen: {primary:?}");
        assert!(primary.as_ref().is_some_and(|path| path.exists()));
        let first = windows::icm_profile(Some(r"\\.\DISPLAY1"));
        eprintln!("DISPLAY1: {first:?}");
        assert!(first.is_some_and(|path| path.exists()));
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
