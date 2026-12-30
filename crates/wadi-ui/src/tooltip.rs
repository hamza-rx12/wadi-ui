//! A few words about an element.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use wadi_ui_core::{
    Align, BoxStyle, ElementId, Event, Insets, Reply, Role, TextStyle, Tree, TreeError,
};

use crate::window::WeakWindow;
use crate::{Look, PopupOptions, Theme, Timer, Window};

/// How long the pointer rests on an element until its tooltip shows up.
const REST: Duration = Duration::from_millis(500);

/// Longer lines are hard to read at a glance.
const MAX_WIDTH: u32 = 300;

impl Theme {
    /// Shows a few words below an element while the pointer rests on it. They go away when it
    /// leaves, and when the element is pressed or gets a key.
    ///
    /// `window` is the one that shows the element.
    pub fn tooltip(
        &self,
        tree: &mut Tree,
        window: &Window,
        element: ElementId,
        text: &str,
    ) -> Result<(), TreeError> {
        let tip = Rc::new(Tip {
            theme: self.clone(),
            window: window.downgrade(),
            element,
            text: text.to_owned(),
            timer: RefCell::default(),
            popup: RefCell::default(),
        });
        tree.on_event(element, move |event| {
            match event {
                Event::Enter => tip.wait(),
                Event::Leave | Event::Press(..) | Event::KeyDown(_) => tip.hide(),
                _ => {}
            }
            Reply::Pass
        })
    }
}

/// The function of its element owns it.
struct Tip {
    theme: Theme,
    window: WeakWindow,
    element: ElementId,
    text: String,
    timer: RefCell<Option<Timer>>,
    popup: RefCell<Option<WeakWindow>>,
}

impl Tip {
    fn wait(self: &Rc<Self>) {
        self.hide();
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let tip = Rc::downgrade(self);
        let show = move || {
            if let Some(tip) = tip.upgrade() {
                tip.show();
            }
        };
        *self.timer.borrow_mut() = Some(window.app.after(REST, show));
    }

    fn show(&self) {
        self.timer.take();
        let Some(window) = self.window.upgrade() else {
            return;
        };
        // Somebody is busy with a menu, and only its own popups may open.
        if window.is_behind_menu() {
            return;
        }
        let popup = window.open_popup(PopupOptions {
            align: Align::Center,
            gap: 6,
            max_width: Some(MAX_WIDTH),
            takes_input: false,
            ..PopupOptions::beside(self.element)
        });
        match popup.tree(|tree| self.theme.with(|look| self.build(tree, look))) {
            Ok(()) => *self.popup.borrow_mut() = Some(popup.downgrade()),
            Err(error) => {
                eprintln!("wadi-ui: cannot show a tooltip: {error}");
                popup.close();
            }
        }
    }

    fn build(&self, tree: &mut Tree, look: &Look) -> Result<(), TreeError> {
        let root = tree.root();
        let sheet = BoxStyle {
            padding: Insets::symmetric(8.0, 4.0),
            radius: look.radius.min(6.0),
            background: look.on_surface,
            ..BoxStyle::default()
        };
        tree.set_style(root, sheet)?;
        tree.set_role(root, Role::Tooltip)?;
        let text = TextStyle {
            weight: 400,
            max_lines: None,
            color: look.surface,
            ..look.text.clone()
        };
        tree.add_label(root, &self.text, text).map(drop)
    }

    fn hide(&self) {
        if let Some(timer) = self.timer.take() {
            timer.stop();
        }
        let popup = self.popup.take();
        if let Some(popup) = popup.and_then(|popup| popup.upgrade()) {
            popup.close();
        }
    }
}

impl Drop for Tip {
    fn drop(&mut self) {
        self.hide();
    }
}
