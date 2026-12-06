//! The desktop's display scale, turned into the DPI Wine should use.
//!
//! Wine on X11 is an X client, so it gets what the X server tells X
//! clients: `Xft.dpi`. Desktops set it to match their scale when X clients
//! draw at full resolution, and leave it at 96 when the compositor
//! enlarges them instead (GNOME's and KDE's legacy XWayland scaling), so it
//! is right in both cases.
//!
//! Wine's Wayland driver is a Wayland client, so it gets the compositor's
//! output scale: the current mode's size over the output's logical size
//! (xdg-output), which includes fractional scales, or `wl_output`'s whole
//! number scale where xdg-output is missing.

use std::process::{Command, Stdio};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_output, wl_registry};
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};

/// The DPI matching the desktop's scale, for Wine's Wayland driver or its
/// X11 one. `None` when the desktop does not say.
pub fn system_dpi(wayland_driver: bool) -> Option<u32> {
    if wayland_driver {
        wayland_scale().map(dpi)
    } else {
        xft_dpi()
    }
}

fn dpi(scale: f64) -> u32 {
    (96.0 * scale).round() as u32
}

/// `Xft.dpi` from the X server's resources.
fn xft_dpi() -> Option<u32> {
    std::env::var_os("DISPLAY")?;
    let out = Command::new("xrdb")
        .arg("-query")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    parse_xft_dpi(&String::from_utf8_lossy(&out.stdout))
}

fn parse_xft_dpi(resources: &str) -> Option<u32> {
    resources.lines().find_map(|line| {
        let value = line.strip_prefix("Xft.dpi:")?.trim();
        let dpi: f64 = value.parse().ok()?;
        (dpi >= 1.0).then(|| dpi.round() as u32)
    })
}

/// The scale of the compositor's first output.
///
/// Wine gets one DPI for every monitor, so with outputs at different
/// scales this is the first one the compositor lists.
fn wayland_scale() -> Option<f64> {
    std::env::var_os("WAYLAND_DISPLAY")?;
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn).ok()?;
    let qh = queue.handle();

    let manager: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1> =
        globals.bind(&qh, 2..=3, ()).ok();
    let mut state = State::default();
    let outputs: Vec<(u32, u32)> = globals.contents().with_list(|list| {
        list.iter()
            .filter(|g| g.interface == "wl_output")
            .map(|g| (g.name, g.version))
            .collect()
    });
    for (index, (name, version)) in outputs.into_iter().enumerate() {
        // Version 2 added the scale event.
        if version < 2 {
            continue;
        }
        let output: wl_output::WlOutput = globals.registry().bind(name, version.min(4), &qh, index);
        if let Some(manager) = &manager {
            manager.get_xdg_output(&output, &qh, index);
        }
        state.outputs.push(Output::default());
    }
    // Every output and xdg-output sends its state before the roundtrip
    // returns.
    queue.roundtrip(&mut state).ok()?;
    state.outputs.iter().find_map(Output::scale)
}

#[derive(Default)]
struct State {
    outputs: Vec<Output>,
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Output {
    /// `wl_output`'s whole number scale.
    integer: Option<i32>,
    /// The current mode, in pixels.
    mode: Option<(i32, i32)>,
    /// Rotated a quarter turn, so the mode's width is the logical height.
    rotated: bool,
    /// The size in logical pixels, from xdg-output.
    logical: Option<(i32, i32)>,
}

impl Output {
    fn scale(&self) -> Option<f64> {
        if let (Some((w, h)), Some((lw, _))) = (self.mode, self.logical)
            && lw > 0
        {
            let width = if self.rotated { h } else { w };
            // Fractional scales are multiples of 1/120 (fractional-scale-v1).
            let scale = (f64::from(width) / f64::from(lw) * 120.0).round() / 120.0;
            if scale > 0.0 {
                return Some(scale);
            }
        }
        self.integer.filter(|&s| s > 0).map(f64::from)
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_output::WlOutput, usize> for State {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.outputs.get_mut(*index) else {
            return;
        };
        match event {
            wl_output::Event::Geometry { transform, .. } => {
                use wl_output::Transform as T;
                output.rotated = matches!(
                    transform,
                    WEnum::Value(T::_90 | T::_270 | T::Flipped90 | T::Flipped270)
                );
            }
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => {
                output.mode = Some((width, height));
            }
            wl_output::Event::Scale { factor } => output.integer = Some(factor),
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_manager_v1::ZxdgOutputManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &zxdg_output_manager_v1::ZxdgOutputManagerV1,
        _: zxdg_output_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        index: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let (Some(output), zxdg_output_v1::Event::LogicalSize { width, height }) =
            (state.outputs.get_mut(*index), event)
        {
            output.logical = Some((width, height));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xft() {
        assert_eq!(
            parse_xft_dpi("Xft.antialias:\t1\nXft.dpi:\t192\n"),
            Some(192)
        );
        assert_eq!(parse_xft_dpi("Xft.dpi:\t120.0\n"), Some(120));
        assert_eq!(parse_xft_dpi("*background:\tblack\n"), None);
    }

    #[test]
    fn output_scales() {
        let output = |mode, logical, integer, rotated| Output {
            integer,
            mode,
            rotated,
            logical,
        };
        let scale = |o: Output| o.scale();
        assert_eq!(
            scale(output(
                Some((3840, 2160)),
                Some((1920, 1080)),
                Some(2),
                false
            )),
            Some(2.0)
        );
        assert_eq!(
            scale(output(
                Some((2560, 1600)),
                Some((2048, 1280)),
                Some(2),
                false
            )),
            Some(1.25)
        );
        assert_eq!(
            scale(output(
                Some((2880, 1800)),
                Some((1920, 1200)),
                Some(2),
                false
            )),
            Some(1.5)
        );
        // Portrait: the mode stays landscape.
        assert_eq!(
            scale(output(
                Some((3840, 2160)),
                Some((1080, 1920)),
                Some(2),
                true
            )),
            Some(2.0)
        );
        // No xdg-output.
        assert_eq!(
            scale(output(Some((3840, 2160)), None, Some(2), false)),
            Some(2.0)
        );
        assert_eq!(scale(Output::default()), None);
        assert_eq!(dpi(1.25), 120);
        assert_eq!(dpi(1.75), 168);
    }
}
