//! Several windows, and readers that come and go. `scripts/test-readers.sh` runs this in a private session.

#![allow(missing_docs)]
#![cfg(feature = "accessibility")]

#[path = "../../../tests/support/devices.rs"]
mod devices;

use std::fs;
use std::thread::sleep;
use std::time::Duration;

use wadi_ui::{App, Theme, WindowOptions};

/// Windows can get their content in another order than their numbers: with two applications in one program, or
/// if another window gets the keyboard at the wrong moment. `accesskit_atspi_common` 0.19 ended the program then.
#[test]
#[ignore = "needs a private session with D-Bus, see scripts/test-readers.sh"]
fn windows_are_told_in_any_order() {
    std::env::var("WADI_UI_PRIVATE_SESSION").expect("only in a private session");
    let apps = [App::new(), App::new()];
    let open = |app: &App| {
        [1, 2, 3].map(|number| {
            let title = format!("Window {number}");
            let window = app.open(&WindowOptions::new(&title, (200, 100))).unwrap();
            window
                .build(&Theme::default(), |ui| {
                    ui.label(&title);
                })
                .unwrap();
            window
        })
    };
    let windows = [open(&apps[0]), open(&apps[1])];
    let turn = |app: usize| {
        sleep(Duration::from_millis(30));
        apps[app].turn(Some(Duration::ZERO)).unwrap();
    };
    for _ in 0..6 {
        turn(0);
        turn(1);
    }
    let threads = || fs::read_dir("/proc/self/task").unwrap().count();
    let before = threads();
    devices::listen(true);
    // The first application gives numbers to its windows, and that starts a thread.
    while threads() == before {
        turn(0);
    }
    // The second one gives higher numbers to its windows, but tells first what is in them.
    (0..10).for_each(|_| turn(1));
    (0..10).for_each(|_| turn(0));
    // They also have to go in any order.
    for number in [1, 0, 2] {
        windows[0][number].close();
        turn(0);
        windows[1][2 - number].close();
        turn(1);
    }
    devices::listen(false);
    for _ in 0..5 {
        turn(0);
        turn(1);
    }
}
