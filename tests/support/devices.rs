//! A pointer and a keyboard in a private session, and other programs that help. For tests with a real
//! compositor.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};

/// The compositor under test can show its screen in a window of another one. This one then has the
/// screen, the pointer and the keyboard.
pub fn on_the_screen(program: &str) -> Command {
    let mut command = Command::new(program);
    if let Ok(outer) = std::env::var("WADI_UI_SCREEN") {
        command.env("WAYLAND_DISPLAY", outer);
    }
    command
}

pub fn run(program: &str, arguments: &[&str]) -> Vec<u8> {
    let output = on_the_screen(program).args(arguments).output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program} {arguments:?}: {errors}");
    output.stdout
}

/// Tells everybody whether a screen reader listens.
pub fn listen(is_on: bool) {
    let value = format!("<{is_on}>");
    let status = ["org.a11y.Status", "IsEnabled", &value];
    let set = ["--method", "org.freedesktop.DBus.Properties.Set"];
    let service = [
        "call",
        "--session",
        "--dest",
        "org.a11y.Bus",
        "--object-path",
        "/org/a11y/bus",
    ];
    run("gdbus", &[&service[..], &set, &status].concat());
}

/// A pointer and a keyboard. They go away with this.
pub struct Devices {
    process: Child,
    answers: BufReader<ChildStdout>,
}

impl Devices {
    pub fn new() -> Self {
        Self::with(&[])
    }

    pub fn with(arguments: &[&str]) -> Self {
        let script = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../scripts/virtual-input.py"
        );
        let mut command = on_the_screen(script);
        command.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut process = command.args(arguments).spawn().unwrap();
        let answers = BufReader::new(process.stdout.take().unwrap());
        let mut devices = Self { process, answers };
        assert_eq!(devices.answer(), "ok");
        devices
    }

    fn answer(&mut self) -> String {
        let mut line = String::new();
        self.answers.read_line(&mut line).unwrap();
        line.trim_end_matches('\n').to_owned()
    }

    /// Returns when the compositor has handled it, which is before the window does.
    pub fn send(&mut self, command: &str) {
        assert_eq!(self.ask(command), "ok");
    }

    pub fn ask(&mut self, command: &str) -> String {
        let input = self.process.stdin.as_mut().unwrap();
        writeln!(input, "{command}").unwrap();
        self.answer()
    }

    pub fn key(&mut self, code: u32) {
        self.send(&format!("key {code} 1"));
        self.send(&format!("key {code} 0"));
    }

    /// Ctrl with a key. One compositor looks at the modifiers, and another one at the key for Ctrl.
    pub fn ctrl(&mut self, code: u32) {
        self.send("key 29 1");
        self.send("modifiers 4 0");
        self.key(code);
        self.send("key 29 0");
        self.send("modifiers 0 0");
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
