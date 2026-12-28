//! An application together with a compositor, both in the test.

#![allow(dead_code)]

use std::time::Duration;

use wadi_ui::{App, Window, WindowError, WindowOptions};

use super::compositor::{Compositor, Offer};
use super::fonts;

/// An application and its compositor.
pub struct Session {
    pub app: App,
    pub compositor: Compositor,
}

impl Session {
    pub fn new(offer: Offer) -> Self {
        Self::connect(offer).unwrap()
    }

    pub fn connect(offer: Offer) -> Result<Self, WindowError> {
        let app = App::without_system_fonts();
        for file in fonts::FONTS {
            app.add_font(file.to_vec()).unwrap();
        }
        let (mut compositor, socket) = Compositor::new(offer);
        compositor.during(|| app.connect_to(socket))?;
        Ok(Self { app, compositor })
    }

    /// Opens a window that has got its first size.
    pub fn open(&mut self, options: &WindowOptions) -> Window {
        let window = self.app.open(options).unwrap();
        let index = self.compositor.desk.surfaces.len();
        self.settle();
        self.compositor.desk.configure(index, 0, 0, &[]);
        window
    }

    /// Lets both sides work until neither has anything to say.
    pub fn settle(&mut self) {
        let mut quiet = 0;
        for _ in 0..1000 {
            self.app.turn(Some(Duration::ZERO)).unwrap();
            quiet = if self.compositor.turn() == 0 {
                quiet + 1
            } else {
                0
            };
            if quiet == 3 {
                assert_eq!(self.compositor.desk.mistakes, [""; 0]);
                return;
            }
        }
        panic!("the window never comes to rest");
    }
}

pub fn options(width: u32, height: u32) -> WindowOptions {
    WindowOptions {
        size: (width, height),
        ..WindowOptions::default()
    }
}
