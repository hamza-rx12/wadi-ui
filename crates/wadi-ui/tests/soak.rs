//! Hours of random use in one program. `scripts/soak.sh` runs this in a private session.
//!
//! It works in rounds. In each, windows, dialogs, menus and everything inside of them come, change and go,
//! while somebody moves the pointer, writes, and plugs monitors in and out. Then everything closes, and the
//! program has to be as quiet and as small as before.

#![allow(missing_docs)]

#[path = "../../../tests/support/devices.rs"]
mod devices;
#[path = "../../../tests/support/fonts.rs"]
mod fonts;
#[path = "../../../tests/support/random.rs"]
mod random;

use std::cell::Cell;
use std::fs;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant};

use devices::{Devices, run};
use random::Random;
use wadi_ui::{
    Align, App, Color, Content, Curve, Derived, Element, Field, Headless, Image, Look, Menu,
    Motion, PopupOptions, Property, Signal, Theme, Ui, Viewport, Window, WindowOptions, clone,
};

const ACTIVE: Duration = Duration::from_secs(90);
/// The cursor of a field blinks for five seconds, and five seconds later the second picture of a window goes.
const UNTIL_QUIET: Duration = Duration::from_secs(12);
const REST: Duration = Duration::from_secs(8);
/// Until then caches fill up, and threads start that stay.
const WARM: usize = 5;

const TEXTS: [&str; 9] = [
    "",
    "Milk",
    "خبز، حليب، تفاح وقهوة 123 (abc)",
    "学习十个新的汉字，然后去公园散步。",
    "🇲🇦🇲🇦👩‍👩‍👧‍👦👍🏽 e\u{301}\u{302}\u{303}\u{304}\u{305}\u{306}\u{307}",
    "one\n\n\ttwo\r\nthree\u{2028}four\u{0}\u{7}",
    "\u{202e}turned around\u{202c} \u{200f}\u{200b}\u{feff}",
    "aVeryLongWordThatCannotBeWrappedAnywhereBecauseItHasNoPlaceForIt",
    "नमस्ते สวัสดีครับ שלום a\u{fe0f}\u{20e3}",
];

/// The state of one window.
#[derive(Clone)]
struct Page {
    items: Signal<Vec<u32>>,
    chosen: Signal<Option<u32>>,
    text: Signal<String>,
    line: Signal<String>,
    number: Signal<f64>,
    is_on: Signal<bool>,
    picture: Signal<u32>,
    turned: Signal<f32>,
}

impl Page {
    fn new(app: &App, random: &mut Random) -> Self {
        let count = random.pick(&[0, 1, 7, 100, 5000]);
        Self {
            items: app.signal((0..count).collect()),
            chosen: app.signal(None),
            text: app.signal(random.pick(&TEXTS).to_owned()),
            line: app.signal(String::new()),
            number: app.signal(14.0),
            is_on: app.signal(false),
            picture: app.signal(random.below(1000) as u32),
            turned: app.signal(0.0),
        }
    }

    fn change(&self, random: &mut Random) {
        match random.below(9) {
            0 => self.items.update(|items| {
                let at = random.below(items.len() + 1);
                items.insert(at, 10_000 + random.below(1_000_000) as u32);
                items.sort_unstable();
                items.dedup();
            }),
            1 => self.items.update(|items| {
                let keep = random.below(5);
                items.retain(|item| *item as usize % 5 != keep);
            }),
            2 => self.items.update(|items| items.reverse()),
            3 => self.text.set(match random.below(12) {
                0 => TEXTS.concat().repeat(20),
                _ => random.pick(&TEXTS).to_owned(),
            }),
            4 => self.number.set(8.0 + random.below(32) as f64),
            5 => self.is_on.update(|is_on| *is_on = !*is_on),
            6 => self.picture.set(random.below(1000) as u32),
            7 => self.turned.set(random.below(360) as f32),
            _ => self.line.update(|line| line.push_str(random.pick(&TEXTS))),
        }
    }
}

fn picture(number: u32) -> Image {
    let images = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/images/");
    match number % 8 {
        0 => Image::file(format!("{images}blue.png")),
        1 => Image::file(format!("{images}orange.jpg")).cover(),
        2 => Image::file(format!("{images}cmyk.jpg")),
        3 => Image::file(format!("{images}is-not-there.png")),
        // This is no picture.
        4 => Image::file(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml")),
        5 => Image::svg("<svg viewBox='0 0 9 9'><path d='M", Color::rgb(1, 2, 3)),
        6 => {
            let shades: Vec<u8> = (0..64 * 48 * 4u32)
                .map(|at| (at * number) as u8 | 1)
                .collect();
            Image::rgba(64, 48, shades).unwrap()
        }
        _ => {
            let circle = "<svg viewBox='0 0 9 9'><circle cx='4' cy='4' r='3'/></svg>";
            Image::svg(circle, Color::rgb(number as u8, 90, 160))
        }
    }
}

const COME_AND_GO: Motion = Motion::over(Duration::from_millis(180), Curve::EaseOut);
const SPRING: Motion = Motion::spring(Duration::from_millis(300), 0.3);

fn menu(page: &Page) -> Menu {
    let more = Menu::new()
        .item("Small", page.number.setter(9.0))
        .item("Large", page.number.setter(30.0));
    let icon = Image::svg(
        "<svg viewBox='0 0 9 9'><path d='M1 1H8V8Z'/></svg>",
        Color::default(),
    );
    Menu::new()
        .item_with_icon("On", icon, page.is_on.setter(true))
        .submenu("Size", more)
        .separator()
        .disabled("Nothing")
        .item("Clear", page.text.setter(String::new()))
}

fn build(ui: &mut Ui<'_>, page: &Page, window: Option<&Window>) {
    let row = |row: Element<'_>, item: &Derived<u32>| {
        let number = item.get();
        row.padding(3)
            .gap(4)
            .come_and_go(Property::Opacity, 0.0, COME_AND_GO)
            .animate_place(SPRING)
            .on_give(move || Some(Content::Text(format!("Item {number}"))))
            .children(|ui| {
                if number % 3 == 0 {
                    ui.image(picture(number)).width(24).height(18);
                }
                ui.label(item.map(|number| format!("Item {number}")))
                    .max_lines(1);
            });
    };
    ui.column().grow(1).padding(8).gap(6).children(|ui| {
        ui.row().shrink(0).gap(6).align(Align::Center).children(|ui| {
            let button = ui.button("Menu");
            let id = button.id();
            if let Some(window) = window {
                let window = window.clone();
                button.tooltip(&window, "Opens a menu").on_click(clone!(page => move || {
                    let _ = Theme::default().open_menu(&window, PopupOptions::beside(id), menu(&page));
                }));
            }
            ui.switch("On", &page.is_on);
            ui.slider("Number", &page.number, 8.0..=40.0);
            ui.field("Line", &page.line, "Write here");
        });
        ui.row().grow(1).gap(6).children(|ui| {
            let list = ui
                .long_list(&page.items, |item: &u32| *item, row)
                .choose_with_keys(&page.items, |item: &u32| *item, &page.chosen)
                .name("Items")
                .id();
            ui.scrollbar(list);
            ui.column().grow(2).gap(6).children(|ui| {
                ui.image(picture(0))
                    .set(Property::Image, page.picture.map(|number| picture(*number)))
                    .width(120)
                    .height(90)
                    .shrink(0)
                    .set(Property::Rotation, &page.turned)
                    .animate(Property::Rotation, SPRING);
                ui.row().grow(1).children(|ui| {
                    let area = ui.column().grow(1).scrollable().children(|ui| {
                        let options = Field {
                            many_lines: true,
                            ..Field::default()
                        };
                        ui.field_with("Text", &page.text, options);
                        let size = page.number.map(|number| *number as f32);
                        ui.label(&page.text)
                            .set(Property::FontSize, size)
                            .animate(Property::FontSize, SPRING);
                    });
                    let area = area.id();
                    ui.scrollbar(area);
                });
            });
            ui.when(&page.is_on, |ui| {
                ui.label("It is on").come_and_go(Property::Scale, 0.2, SPRING);
            });
        });
    });
}

/// What the system says about this program.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Usage {
    private: u64,
    threads: usize,
    files: usize,
}

impl Usage {
    fn now() -> Self {
        let count = |folder: &str| fs::read_dir(folder).unwrap().count();
        let memory = fs::read_to_string("/proc/self/smaps_rollup").unwrap();
        let private = memory.lines().filter(|line| line.starts_with("Private_"));
        let size = |line: &str| line.split_whitespace().nth(1)?.parse::<u64>().ok();
        Self {
            private: private.filter_map(size).sum(),
            threads: count("/proc/self/task"),
            files: count("/proc/self/fd"),
        }
    }
}

/// How often the threads other than this one began to run.
fn switches() -> u64 {
    let own = fs::read_link("/proc/thread-self").unwrap();
    let mut count = 0;
    for task in fs::read_dir("/proc/self/task").unwrap() {
        let task = task.unwrap();
        // It can be over by now.
        let status = fs::read_to_string(task.path().join("status")).unwrap_or_default();
        if own.file_name() != Some(&task.file_name()) {
            let lines = status.lines().filter(|line| line.contains("ctxt_switches"));
            let number = |line: &str| line.split_whitespace().nth(1)?.parse::<u64>().ok();
            count += lines.filter_map(number).sum::<u64>();
        }
    }
    count
}

struct Soak {
    app: App,
    is_dark: Signal<bool>,
    theme: Theme,
    windows: Vec<(Window, Page)>,
    devices: Devices,
    helpers: Vec<Child>,
    is_held: bool,
    /// How often each thing was done.
    done: [u32; 20],
}

impl Soak {
    fn work(&self, time: Duration) {
        let start = Instant::now();
        while let Some(left) = time.checked_sub(start.elapsed()) {
            self.app.turn(Some(left)).unwrap();
        }
    }

    /// Waits for something that wakes the loop by itself. If it does not, this sleeps for too long.
    fn until(&self, is_so: impl Fn() -> bool) {
        let start = Instant::now();
        while !is_so() {
            self.app.turn(Some(Duration::from_secs(10))).unwrap();
            // The program can be frozen for two seconds meanwhile, and the compositor for one.
            assert!(start.elapsed() < Duration::from_secs(6), "nothing woke it");
        }
    }

    fn open(&mut self, random: &mut Random) {
        let size = (
            200 + random.below(700) as u32,
            150 + random.below(450) as u32,
        );
        let options = WindowOptions {
            app_id: "wadi-ui.test".to_owned(),
            fullscreen: random.below(12) == 0,
            own_frame: random.below(3) == 0,
            ..WindowOptions::new("Soak", size)
        };
        let owner = random.below(self.windows.len() + 1);
        let window = match self.windows.get(owner) {
            Some((owner, _)) if random.below(2) == 0 => owner.open_dialog(&options),
            _ => self.app.open(&options),
        };
        let (window, page) = (window.unwrap(), Page::new(&self.app, random));
        window
            .tree(|tree| {
                let content = self.theme.frame(tree, &window).unwrap();
                Ui::build(tree, content, &self.theme, |ui| {
                    build(ui, &page, Some(&window))
                })
            })
            .unwrap();
        self.windows.push((window, page));
    }

    fn popup(&self, window: &Window, page: &Page, random: &mut Random) {
        let at = window.tree(|tree| tree.root());
        let options = PopupOptions {
            point: Some((random.below(300) as f32, random.below(300) as f32)),
            takes_input: random.below(2) == 0,
            max_width: Some(260),
            ..PopupOptions::beside(at)
        };
        if random.below(2) == 0 {
            self.theme.open_menu(window, options, menu(page)).unwrap();
            return;
        }
        let popup = window.open_popup(options);
        let text = page.text.clone();
        popup
            .build(&self.theme, |ui| {
                ui.column().padding(8).children(|ui| {
                    ui.label(&text);
                    ui.button("Fine");
                });
            })
            .unwrap();
    }

    /// The state of the windows, as the compositor or the application changes it.
    fn change_window(&self, window: &Window, random: &mut Random) {
        match random.below(8) {
            0 => window.set_fullscreen(!window.is_fullscreen()),
            1 => window.set_maximized(random.below(2) == 0),
            2 => window.minimize(),
            3 => window.set_title(random.pick(&TEXTS)),
            4 => window.set_blur(random.below(2) == 0),
            5 => window.show_changes(random.below(4) == 0),
            6 => window.activate(),
            _ => {
                #[cfg(feature = "gpu")]
                window
                    .use_gpu(random.pick(&[wadi_ui::UseGpu::Always, wadi_ui::UseGpu::WhenNeeded]));
            }
        }
    }

    fn use_pointer(&mut self, random: &mut Random) {
        let (x, y) = (random.below(1280), random.below(720));
        self.devices.send(&format!("move {x} {y} 2560 720"));
        match random.below(8) {
            0..=2 => {
                self.is_held = !self.is_held;
                self.devices
                    .send(&format!("button {}", u8::from(self.is_held)));
            }
            3 => {
                self.devices.send("right 1");
                self.devices.send("right 0");
            }
            4 => self
                .devices
                .send(&format!("wheel {}", random.below(9) as i32 - 4)),
            5 => self
                .devices
                .send(&format!("fingers {}", random.below(400) as i32 - 200)),
            _ => {}
        }
    }

    fn use_keys(&mut self, random: &mut Random) {
        // Enter, space, Tab, Escape, arrows, Page Up and Down, Home, End, both ways to delete.
        const KEYS: [u32; 14] = [
            28, 57, 15, 1, 103, 108, 105, 106, 104, 109, 102, 107, 111, 14,
        ];
        match random.below(4) {
            0 => {
                // Ctrl with A, C, V, X, Z and Y.
                let key = random.pick(&[30, 46, 47, 45, 44, 21]);
                self.devices.ctrl(key);
            }
            1 => {
                let layout = random.below(3);
                self.devices.send(&format!("modifiers 0 {layout}"));
                for _ in 0..random.below(12) {
                    self.devices.key(16 + random.below(34) as u32);
                }
                self.devices.send("modifiers 0 0");
            }
            _ => self.devices.key(random.pick(&KEYS)),
        }
    }

    fn change_monitors(&self, random: &mut Random) {
        let second = random.pick(&["enable", "disable", "scale 1", "scale 1.6", "scale 2"]);
        let command = match random.below(2) {
            0 => format!("output HEADLESS-2 {second}"),
            _ => format!(
                "output HEADLESS-1 scale {}",
                random.pick(&["1", "1.25", "1.6", "2"])
            ),
        };
        run("swaymsg", &[&command]);
    }

    fn help(&mut self, program: &str, arguments: &[&str]) {
        let mut command = Command::new(program);
        let command = command.args(arguments).stdin(Stdio::null());
        let command = command.stdout(Stdio::null()).stderr(Stdio::null());
        self.helpers.push(command.spawn().unwrap());
    }

    /// Stops a program for a moment, like a computer that sleeps.
    fn freeze(&mut self, process: &str, seconds: &str) {
        let command = format!("kill -STOP {process}; sleep {seconds}; kill -CONT {process}");
        self.help("sh", &["-c", &command]);
    }

    /// Tells everybody whether a screen reader listens.
    fn listen(&mut self, is_on: bool) {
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

    /// Things that have nothing to do with the windows.
    fn use_app(&self, random: &mut Random) {
        match random.below(4) {
            0 => {
                let count = Rc::new(Cell::new(0));
                let timer = self.app.every(Duration::from_millis(5), {
                    let count = Rc::clone(&count);
                    move || count.set(count.get() + 1)
                });
                self.until(|| count.get() > 3);
                timer.stop();
            }
            1 => {
                let heard = Rc::new(Cell::new(0));
                let count = Rc::clone(&heard);
                let sender = self
                    .app
                    .receive(move |by: u32| count.set(count.get() + by))
                    .unwrap();
                let all: Vec<_> = (0..4)
                    .map(|_| {
                        let sender = sender.clone();
                        std::thread::spawn(move || (0..50).for_each(|_| sender.send(1).unwrap()))
                    })
                    .collect();
                all.into_iter().for_each(|thread| thread.join().unwrap());
                self.until(|| heard.get() == 200);
            }
            2 => {
                let other = App::without_system_fonts();
                for file in fonts::FONTS {
                    other.add_font(file.to_vec()).unwrap();
                }
                let scale = random.pick(&[1.0, 1.25, 1.6, 2.0]);
                let mut page = Headless::new(&other, Viewport::new(400, 300, scale).unwrap());
                let state = Page::new(&other, random);
                page.build(&Theme::default(), |ui| build(ui, &state, None))
                    .unwrap();
                for _ in 0..10 {
                    page.draw().unwrap();
                    state.change(random);
                    page.advance(Duration::from_millis(random.below(200) as u64));
                }
            }
            _ => self.app.reduce_motion(random.below(3) == 0),
        }
    }

    fn step(&mut self, random: &mut Random) {
        self.windows.retain(|(window, _)| window.is_open());
        let some = self
            .windows
            .get(random.below(self.windows.len().max(1)))
            .cloned();
        let what = random.below(100);
        let kind = match (what, some) {
            (0..=3, _) if self.windows.len() < 4 => {
                self.open(random);
                0
            }
            (4..=5, Some((window, _))) => {
                window.close();
                1
            }
            (6..=11, Some((window, page))) => {
                self.popup(&window, &page, random);
                2
            }
            (12..=16, Some((window, _))) => {
                self.change_window(&window, random);
                3
            }
            (17..=44, Some((_, page))) => {
                page.change(random);
                4
            }
            (45..=69, _) => {
                self.use_pointer(random);
                5
            }
            (70..=89, _) => {
                self.use_keys(random);
                6
            }
            (90, _) => {
                self.change_monitors(random);
                7
            }
            (91, _) if random.below(4) == 0 => {
                self.freeze(&std::process::id().to_string(), "2");
                8
            }
            (92, _) if random.below(4) == 0 => {
                let compositor = std::env::var("WADI_UI_COMPOSITOR_PID").unwrap();
                self.freeze(&compositor, "1");
                9
            }
            (93, _) if random.below(4) == 0 => {
                let is_on = random.below(3) > 0;
                self.listen(is_on);
                if is_on {
                    let walk = concat!(env!("CARGO_MANIFEST_DIR"), "/../../scripts/walk-screen.py");
                    self.help(walk, &["5"]);
                }
                10
            }
            (94..=96, _) => {
                self.use_app(random);
                11
            }
            (97, _) => {
                self.is_dark.update(|is_dark| *is_dark = !*is_dark);
                12
            }
            _ => 13,
        };
        self.done[kind] += 1;
        let pause = random.pick(&[0, 5, 20, 20, 60, 150]);
        self.work(Duration::from_millis(pause));
    }

    /// Closes everything, and puts the session back to how it was.
    fn end_round(&mut self) {
        for mut helper in self.helpers.drain(..) {
            assert!(helper.wait().is_ok());
        }
        for (window, _) in self.windows.drain(..) {
            window.close();
        }
        if std::mem::take(&mut self.is_held) {
            self.devices.send("button 0");
        }
        self.devices.send("move 2559 719 2560 720");
        self.listen(false);
        self.app.reduce_motion(false);
        run(
            "swaymsg",
            &["output HEADLESS-1 scale 1, output HEADLESS-2 enable scale 1"],
        );
        self.work(UNTIL_QUIET);
    }
}

fn middle(rounds: &[Usage]) -> u64 {
    let mut all: Vec<_> = rounds.iter().map(|round| round.private).collect();
    all.sort_unstable();
    all[all.len() / 2]
}

#[test]
#[ignore = "takes hours and needs a private session, see scripts/soak.sh"]
fn everything_at_random() {
    std::env::var("WADI_UI_PRIVATE_SESSION").expect("only in a private session");
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|text| text.parse::<f64>().unwrap())
    };
    let time = Duration::from_secs_f64(number("WADI_UI_HOURS").unwrap_or(8.0) * 3600.0);
    let first = number("WADI_UI_SEED").unwrap_or(0.0) as u64;
    let app = App::new();
    app.on_error(|error| panic!("{error}"));
    app.set_image_limit(8 << 20).unwrap();
    #[cfg(feature = "gpu")]
    app.keep_gpu(Duration::from_secs(3));
    // This one stays, because a program without windows is over.
    let always = app.open(&WindowOptions::new("Always", (120, 60))).unwrap();
    let round = app.signal(0);
    let theme = Theme::default();
    always
        .build(&theme, |ui| {
            ui.label(round.map(|round| format!("Round {round}")));
        })
        .unwrap();
    let is_dark = app.signal(false);
    let look = is_dark.map(|is_dark| match is_dark {
        true => Look::dark().with_more_contrast(),
        false => Look::light(),
    });
    let mut soak = Soak {
        theme: Theme::following(app.derived(look)),
        app: app.clone(),
        is_dark,
        windows: Vec::new(),
        devices: Devices::new(),
        helpers: Vec::new(),
        is_held: false,
        done: [0; 20],
    };
    let start = Instant::now();
    let mut rounds: Vec<Usage> = Vec::new();
    while start.elapsed() < time || rounds.len() < WARM + 4 {
        let seed = first + rounds.len() as u64;
        println!("seed {seed}");
        let mut random = Random(seed);
        round.set(rounds.len());
        let begin = Instant::now();
        while begin.elapsed() < ACTIVE {
            soak.step(&mut random);
        }
        soak.end_round();

        let (others, wakeups, begin) = (switches(), app.wakeups(), Instant::now());
        while let Some(left) = REST.checked_sub(begin.elapsed()) {
            app.turn(Some(left)).unwrap();
        }
        // The last one is the end of the time.
        let woken = (app.wakeups() - wakeups - 1, switches() - others);
        let usage = Usage::now();
        println!(
            "round {} after {} s: {usage:?}, woken {woken:?}, done {:?}",
            rounds.len(),
            start.elapsed().as_secs(),
            &soak.done[..14],
        );
        rounds.push(usage);
        assert_eq!(woken, (0, 0), "it does not rest: our thread, all others");
        if let Some(warm) = rounds.get(WARM) {
            assert_eq!(usage.files, warm.files, "files stay open");
            assert!(usage.threads <= warm.threads, "threads stay");
        }
    }
    // Memory goes up and down a little, so this compares the middle of many rounds.
    let warm = &rounds[WARM..];
    let part = (warm.len() / 4).max(1);
    let (before, after) = (middle(&warm[..part]), middle(&warm[warm.len() - part..]));
    println!("private memory: {before} KiB at first, {after} KiB in the end");
    assert!(after < before + 1024, "memory grows");
}
