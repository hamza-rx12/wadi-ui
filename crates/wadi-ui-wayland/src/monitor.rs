//! The monitors of the session.

use smithay_client_toolkit::output::{OutputHandler, OutputInfo, OutputState};
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::{Connection, QueueHandle};

use crate::Event;
use crate::connection::State;

/// Names one monitor. It is not used again for another one that is plugged in later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MonitorId(u32);

/// A monitor.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    /// For [`Wayland::set_fullscreen`](crate::Wayland::set_fullscreen).
    pub id: MonitorId,
    /// A short name such as `DP-1`. It usually stays the same.
    pub name: String,
    /// What it is, for people. It can be empty.
    pub description: String,
    /// Where it is among the others, in logical pixels.
    pub position: (i32, i32),
    /// Width and height in logical pixels.
    pub size: (u32, u32),
    /// Physical pixels for each logical one.
    pub scale: f64,
}

impl Monitor {
    /// `None` if the monitor shows nothing now.
    fn new(info: &OutputInfo) -> Option<Self> {
        let whole = f64::from(info.scale_factor.max(1));
        let mode = info.modes.iter().find(|mode| mode.current)?;
        let is_turned = matches!(
            info.transform,
            Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
        );
        let physical = match is_turned {
            true => (mode.dimensions.1, mode.dimensions.0),
            false => mode.dimensions,
        };
        let side = |side: i32| u32::try_from(side).ok().filter(|side| *side > 0);
        let physical = (side(physical.0)?, side(physical.1)?);
        // Older compositors only know whole scales.
        let known = info.logical_size;
        let known = known.and_then(|size| Some((side(size.0)?, side(size.1)?)));
        let (size, scale) = match known {
            // Nobody says the scale itself. Both sizes are whole, so what they tell is off by a
            // little. Scales come in steps of 1/120.
            Some(size) => {
                let exact = f64::from(physical.0) / f64::from(size.0);
                (size, (exact * 120.0).round().max(1.0) / 120.0)
            }
            None => {
                let logical = |side: u32| (f64::from(side) / whole) as u32;
                ((logical(physical.0), logical(physical.1)), whole)
            }
        };
        Some(Self {
            id: MonitorId(info.id),
            name: info.name.clone().unwrap_or_default(),
            description: info.description.clone().unwrap_or_default(),
            position: info.logical_position.unwrap_or(info.location),
            size,
            scale,
        })
    }
}

impl State {
    pub(crate) fn monitors(&self) -> Vec<Monitor> {
        let known = self.outputs.outputs();
        let infos = known.filter_map(|output| self.outputs.info(&output));
        infos.filter_map(|info| Monitor::new(&info)).collect()
    }

    pub(crate) fn output(&self, id: MonitorId) -> Option<WlOutput> {
        let is_it = |output: &WlOutput| {
            let info = self.outputs.info(output);
            info.is_some_and(|info| info.id == id.0)
        };
        self.outputs.outputs().find(is_it)
    }

    fn monitors_changed(&mut self) {
        if !self.events.contains(&Event::MonitorsChanged) {
            self.events.push(Event::MonitorsChanged);
        }
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.monitors_changed();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.monitors_changed();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.monitors_changed();
    }
}
