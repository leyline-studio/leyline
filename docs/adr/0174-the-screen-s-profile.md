# ADR 0174 — The screen's profile

**Status:** Accepted — 2026-12

## Context

Every pixel Studio shows is 8-bit sRGB. That holds for the cached previews and
thumbnails ([ADR 0015](0015-color-management-srgb.md)), the live render of a
drag, the "before" half of a comparison, and the soft proof's sRGB
appearance ([ADR 0051](0051-watermark-rasterization-and-soft-proof-surface.md)
§4). Those bytes reach the window through `slint::Image` unchanged. Slint does
no colour management, and neither does any compositor on the platforms that
ship (X11, Wayland, Windows). A wide-gamut screen, or simply one that is not
sRGB, therefore reads sRGB values as if they were its own primaries. A
photographer judging colour on a wide-gamut monitor sees skin and skies that
are too saturated, and corrects towards an image that is wrong everywhere else.
In a colour-managed RAW editor, this is a correctness gap, not a missing
feature: `PROJECT-REVIEW` §6.3 ranks it first for 0.3, and LightCraft #4
names the same gap.

Windows 11's *Auto Color Management* fixes this only on certified displays,
and the user has to turn it on. GNOME and KDE colour-manage on Wayland only for
clients that describe their surfaces (`wp_color_management_v1`), which winit
does not. Nothing the platform does today can be counted on.

## Decision

1. **A view transform, in Studio alone.** A `DisplayTransform` in
   `leyline-color` converts 8-bit sRGB to the screen's profile with
   LittleCMS: relative colorimetric with black-point compensation, precomputed
   once per profile. It is a way of *looking*, like the soft proof (ADR 0034):
   nothing about it is stored. There is no revision, no preset, no
   preview-cache entry, and no CLI or SDK surface. Exports, print, `verify` and
   §5.1 never see it. A cache rendered for one screen would be wrong on the next
   one, or on the same disk opened from another machine. That is why the
   transform comes after the cache, never inside it.
2. **One choke point.** Every image of *photo pixels* reaches Slint through a
   single Studio function that applies the current transform. The file-backed
   sites (`Image::load_from_path` in the grid, the loupe and the events) decode
   into memory first so they can pass through it. Everything else on the screen
   stays as it is: Slint chrome, icons, the map, the histogram and the curve
   graph. The histogram measures the photo, not the screen.
3. **Order with a soft proof:** the proof first (sRGB → destination → its sRGB
   appearance), then the screen. The gamut-warning colour is a colour on the
   screen like any other.
4. **Where the profile comes from.** A new preference, *Screen profile*, has
   three choices:
   - **Automatic** (the default) reads the profile of the monitor the window is
     on.
     - On Linux, it asks colord over D-Bus (`zbus`, already in the tree) for the
       display device's default profile. colord answers under X11 and Wayland
       alike. Under X11 only, it falls back to the `_ICC_PROFILE` property of
       the root window (`_ICC_PROFILE_n` for screen *n*, per the X ICC Profiles
       convention).
     - On Windows, it reads `GetICMProfileW` on the device context of the
       window's monitor (`MonitorFromWindow`, through the winit handle Studio
       already reaches with `unstable-winit-030`).
     - On macOS, it does nothing: AppKit colour-manages windows itself, and
       whether winit's surface is tagged sRGB has to be measured on hardware
       first. The project has no Mac (ADR 0155).
   - **sRGB (no conversion)** is today's behaviour and the escape hatch.
   - **File…** names an `.icc` or `.icm` explicitly, for a profile the system
     does not expose, or for a calibration made outside the system tools.
5. **Which monitor, and when.** The profile is read at start-up, and again when
   the window's monitor changes (checked on focus and on scale-factor
   changes). It is also read again when the preference changes. Transforms are
   cached by profile path, so moving between two monitors costs nothing after
   the first visit. On a change, the shown images are refreshed, as
   `reproof` does today.
6. **A profile that cannot be used never stops anything** (ADR 0152). This
   covers a profile that is unreadable, not RGB, not of the display or
   colour-space class, or rejected by LittleCMS. Studio falls back to sRGB, and
   the preference says why in one line under the choice. It never fails
   silently, and it never shows an error dialog at every start.
7. **The limit, written down.** The transform makes sRGB colours *accurate* on
   a wide-gamut screen. It cannot show colours beyond sRGB, because the
   previews never hold any. Rendering previews in a wider space (Display P3 or
   Rec. 2020, 16-bit) touches the preview cache, the GPU output stage and
   Slint's 8-bit images. It is a later decision of its own, not a slice of
   this one.

### Slices

1. `DisplayTransform` in `leyline-color`, with tests: identity on an sRGB
   profile within one 8-bit level, and a known wide-gamut profile moves
   saturated sRGB primaries inward. Plus the choke point and the *File…*
   preference.
2. *Automatic* on Linux (colord, then X11), including the monitor change.
3. *Automatic* on Windows, checked on the real machine, not under Wine.
4. A measurement of the drag path: the CPU transform after the GPU readback
   on a full-size preview. If it costs more than a frame at 60 Hz, a 3D LUT
   in the GPU output pass gets its own ADR.
5. Guide, specification §2, `docs/pipeline.md` (the view is outside §5).

## Rejected

- **Transforming in the engine or the preview cache**: the cache would hold
  screen-specific bytes, wrong on another monitor and fatal to sharing a
  library between machines. The engine also serves the CLI and the SDK, which
  have no screen.
- **A 3D LUT on the GPU first**: the CPU path is needed anyway (no GPU, a
  failed GPU, thumbnails), and nothing measured yet says it is too slow.
- **Leaving it to the system**: see Context. Windows only on certified
  displays, Wayland only for clients that describe their surfaces, X11 never.
- **Perceptual intent**: a display profile's perceptual table, when it has
  one, compresses the whole gamut, so sRGB colours that the screen can show
  would move anyway. Relative colorimetric leaves them where they are, which is
  the point of the exercise.
- **Widening the preview space in the same ADR**: much more work, and the
  accuracy fix does not depend on it (§7).

## Consequences

- On a wide-gamut screen with a profile, Studio stops oversaturating. On an
  sRGB screen, nothing visible changes.
- Images that came from a file now come through memory. The grid's
  thumbnails pay a decode they did not pay before, while Slint already decoded
  the file anyway. The cost is measured in slice 1.
- macOS stays without automatic profiles until someone measures it on a Mac.
  *File…* works there too.
