# How wadi-ui updates and draws

28 December 2026. Agreed scope: Linux and Wayland, general-purpose. This document is the
proposal for the programming model and the drawing policy. Numbers marked **measured** come
from the programs in [prototypes](prototypes/README.md), on the machine described in
[stack-research.md](stack-research.md).

## In short

1. The interface is a **retained tree**. Elements live until they are removed.
2. **Signals** connect state to single properties. A change runs only the bindings that
   read it. Nothing is rebuilt and compared.
3. Every property declares **what it affects**, so a new colour never runs layout.
4. **Only changed areas are drawn**, and the compositor is told which.
5. The **CPU draws by default**. The GPU is used only while something large keeps moving.
6. **No change, no work.** There is no frame loop to stop, because none runs.

## Programming model

Four ways to change one label (**measured**, time to update the tree, without drawing):

| | 100 labels | 2000 labels | Memory per label |
|---|---|---|---|
| Direct handles | 0.10 us | 0.07 us | none |
| Signals, own small runtime | 0.16 us | 0.11 us | about 170 bytes |
| Signals, `floem_reactive` | 0.56 us | 0.40 us | 750 to 810 bytes |
| Rebuild one component of 20 labels, compare | 1.3 us | 1.2 us | not measured |
| Rebuild everything, compare | 6.4 us | 92 us | not measured |

And when the description is written in Lua, as wadi-shell will do:

| | 100 labels | 2000 labels |
|---|---|---|
| One bound function | 0.28 us | 0.29 us |
| Rebuild everything, compare | 29 us | 592 us |

**What this says.** In Rust, every model is cheap next to drawing, which takes 26
microseconds or more. Speed alone would not rule out rebuilding. Signals win because their
cost does not grow with the size of the interface, because Lua is about 100 to 2000 times
cheaper that way, and because they say exactly what changed, which partial drawing needs.

**What it costs.** Signals are harder to debug than rebuilding: one must know which binding
ran and why. The runtime therefore needs a trace from the start. Lists need keys. Large
structural changes are clearer as "remove and build again", and that stays possible.

Applications build an interface with `Ui`. Every line of it runs once:

```rust
window.build(&theme, |ui| {
    ui.column().padding(20).gap(8).children(|ui| {
        ui.label(clicks.map(|n| format!("{n} clicks"))).font_size(20);
        ui.button("More").on_click(clicks.updater(|n| *n += 1));
    });
})?;
```

- Every property takes a value, or something that it follows: `&signal`, `signal.map(..)`,
  `move || ..`, `Look::accent`, or `|look: &Look, states: States| ..`. The last one that somebody gives
  is the one that counts.
- `ui.list` and `ui.long_list` have a row for each item, and `ui.when` something that is only there
  while a condition is true.
- Nothing returns a `Result` on the way. The first error ends the building, and `build` returns it with the
  line of the application.
- `clone!(a, b => move || ..)` gives a closure its own clone of each value.
- `ui.add` and `element.with` lead to the tree, for everything that is not that common.

`Ui` is only a short way to call the tree, and it is gone after the last line. The tree itself looks like
this since milestone U03:

```rust
let clicks = app.signal(0);
let label = tree.add_label(parent, "", TextStyle::default())?;
tree.bind(label, Property::Text, clicks.map(|n| format!("{n} clicks")))?;

// A closure that uses several values takes a clone of each. It is the same signal.
let (count, limit) = (clicks.clone(), limit.clone());
let color = move || if count.get() > limit.get() { RED } else { GREEN };
tree.bind(label, Property::TextColor, color)?;

clicks.update(|n| *n += 1); // Both run once, before the next frame.
```

Rows of a list follow the items of a signal. `build` runs once for each new key:

```rust
tree.bind_list(list, notes.map(Vec::clone), |note| note.id, |tree, row, note| {
    let title = tree.add_label(row, "", TextStyle::default())?;
    tree.bind(title, Property::Text, note.map(|note| note.title.clone()))
})?;
```

wadi-shell offers the same idea in Lua without any support from this library. Its proxies
read signals, so a function becomes a binding:

```lua
bar.label { text = function() return clock.time end }
```

Rules that keep it predictable:

- All changes between two frames form one batch. Bindings run once, before the next frame, or
  when the application calls `Tree::update`. There is no function to start a batch.
- Bindings run in the order in which they were made. A list is older than its rows, so it
  removes a row before a binding of that row could ask for something that is gone.
- An element owns its bindings. Removing the element ends them.
- A binding that keeps triggering itself ends with an error, after 100 runs.
- A binding that fails keeps the old value and runs again after the next change. The others go
  on. `Tree::take_errors` returns what failed, and where it was bound.
- The runtime belongs to the `App`. There is no global state.

## Input

Since U06 a backend tells a view what happened, in logical pixels and in the words of
`Input`. The view finds out whom it is for, and hands out one function of the application after
the other. Nothing is borrowed while such a function runs, so it can change signals, elements and
windows, and also remove the element that it belongs to.

```rust
tree.on_click(button, move || clicks.update(|n| *n += 1))?;

let states = tree.states(button)?; // hovered, pressed, focused, ring and disabled
tree.bind(button, Property::Background, states.map(|now| if now.hovered { LIGHT } else { DARK }))?;
```

- An event goes to the innermost element and then outwards, until a function answers
  `Reply::Stop`. After that the view does what is left: Tab moves the focus, Enter and the space bar
  click, and shortcuts run.
- The pointer finds elements where the last frame showed them, with the same edges as in
  the picture. What a clip or a round corner cuts off is not there. `Tree::set_outline` declares any
  other shape with straight sides, such as a slanted card.
- From the first button that goes down until the last one goes up, everything belongs to the element
  on which it began, also outside of it and outside of the window.
- States are ordinary values, and only elements that ask for them have any. So a movement over
  something that does not react marks nothing, and no frame follows.
- When elements move, the view looks again at what is under the pointer, before it draws. The
  same frame shows the new place and the new look.
- Movements wait while the last picture was not shown yet, and only the last one counts.
  Everything else is handled at once, at the position where it happened.
- If the element with the focus is removed or disabled, the focus goes to the next one, or to the
  one before.

## Popups

Since U07 a window can open others that belong to it:

```rust
let popup = window.open_popup(PopupOptions::beside(button));
popup.tree(|tree| tree.add_label(tree.root(), "Saved", TextStyle::default()))?;

let menu = Menu::new().item("Rename", rename).separator().item("Remove", remove);
theme.open_menu(&window, PopupOptions::beside(button), menu)?;
theme.tooltip(tree, &window, button, "Ctrl+N")?;
```

- A popup is a `Window` with elements of its own. It is as large as they like to be, and stays beside its
  element when either of them changes.
- It appears after its window has shown a picture. If there is no room on one side, it is on the
  other one.
- It closes with its element, with its window, and whenever the compositor wants. `Window::on_closed`
  runs in every case, and everything in it is dropped.
- One that takes input also closes by Escape or a press beside of it. That press does nothing else. Only one
  chain of these can be open.
- One that takes no input lets the pointer through. It suits hints.
- `App::monitors` is a derived value. A binding that reads it follows what is plugged in. The handle of a
  monitor that is gone does no harm.

## Windows on a desktop

Since U13 a window can have everything that desktops expect:

```rust
let content = theme.frame(tree, &window)?;      // Its own title bar, but only if nobody else draws one.
let dialog = window.open_dialog(&options)?;     // Has to be answered first.
window.activate();                              // Asks to come forward.
```

- **The compositor decides about the title bar,** and can change its mind. `Window::state` is a derived value
  that says who draws it now, and whether the window is active, maximized, tiled or fullscreen. The bar of
  `Theme::frame` exists only while it is needed.
- **The edges for changing the size are 8 pixels wide and lie in the shadow,** outside of what one sees. The
  application gets no input from there. Near a corner both sides move. A window that fills the screen or a
  part of it has no edges.
- While a button is held, everything belongs to the element where it went down, also above an edge.
- When the window begins to follow the pointer, the button belongs to the compositor. The elements get
  `Event::Cancel`, even if the compositor does not say so.
- **A dialog is a `Window`.** Until it is closed, the window below takes no input, and a press on it brings
  the dialog forward. The library sees to that itself, because not every compositor knows modal dialogs.
- The compositor decides whether a window may come forward. It gets the last press as a reason.
- **A double click** is two clicks on one element, soon after each other and close together.

**Light and dark.** A `Look` is a set of values, such as colours. A `Theme` makes elements with it, and can follow
a signal:

```rust
let theme = Theme::light_or_dark(&app, Look::light(), Look::dark());
```

This follows what the desktop prefers, see `App::color_scheme`. `Theme::following` takes any other signal.

A change sets only colours, so no layout runs. Everything else in the look, such as the size of text, is as
it was when the element was made.

## Pictures

Since U08 an element can show a picture:

```rust
let photo = tree.add_image(root, Image::file("/home/me/cat.jpg").cover(), style)?;
let icon = tree.add_image(root, Image::svg(TRASH, Color::rgb(200, 0, 0)), style)?;
app.set_image_limit(32 * 1024 * 1024)?;
```

- The box decides the size, never the picture. So a picture that arrives moves nothing, and needs one frame
  without layout.
- `wadi-ui-core` asks for a picture in the physical pixels of its box, and only if it can be seen. A thread
  reads the file, makes it that small right away, and wakes the loop. The thread ends when nothing is left
  to do.
- The same picture at the same size exists once in an `App`, in all of its windows. The colour of an icon is
  not part of that: all colours share one picture.
- What nobody shows stays until the room is needed. What somebody shows always stays. A new picture that
  has no room is `ImageStatus::Failed` with `ImageError::NoRoom`, and comes when there is room.
- While a new size loads, the old picture stays in the middle, without being stretched. Without an old one
  the background shows.
- A file that is damaged, or asks for too much memory or time, ends in an error that `Tree::image_status`
  returns. It costs no other picture anything.

## Motion

Since U09 an application says once how something moves:

```rust
let quick = Motion::over(Duration::from_millis(150), Curve::EaseOut);
let soft = Motion::spring(Duration::from_millis(350), 0.0);

tree.animate(card, Property::Background, quick)?; // every new value from now on, also from a binding
tree.enter_from(card, Property::Opacity, 0.0, quick)?; // now
tree.leave_to(card, Property::Opacity, 0.0, quick)?; // when it is removed
tree.animate_place(card, soft)?; // when others come and go
app.reduce_motion(true); // everywhere, also for what is on its way
```

- What moves can be turned around at any time. It goes on from where it is and as fast as it is.
- `Property::Offset`, `Scale` and `Rotation` change only how an element is drawn, with everything inside of
  it. The others do not give way. The pointer finds it where it is drawn, and gets positions as if it
  was not turned.
- Sizes, paddings and the size of a font can move too. They need a layout for each frame.
- A removed element is gone at once: its handle, its functions, and its place in the layout. Only its
  picture stays until it has left.
- An element that appears can have the focus and take clicks from the start. One that fades out has lost
  the focus already.
- Opacity fades an element as one picture, so nothing shines through from behind its parts.
- Time only comes with the frames of the compositor. In `Headless`, only `advance` moves it.

## Scrolling and long lists

Since U10 an element can scroll, and a list can have any number of items:

```rust
tree.set_scrollable(page, true)?;
look.scrollbar(tree, frame, page)?; // beside it, in an element that holds both

tree.bind_long_list(list, move || items.get(), |id| *id, |tree, row, id| {
    tree.add_label(row, &name(id.get()), TextStyle::default()).map(drop)
})?;
tree.choose_with_keys(list, move || items.get(), |id| *id, &chosen)?;
```

- The children of an area that scrolls are as high as they like to be, in a row too. What does not fit
  is cut off. Content that is centred or at the end begins at the start as soon as it is too high.
- A wheel or touchpad scrolls the innermost area under the pointer that still can. Keys scroll what
  has the focus. An application can answer the event itself with `Reply::Stop`.
- When the focus moves by keyboard, everything around the new place scrolls so that it can be seen.
- A long list builds the rows that can be seen and two more on each side. They exist only while they
  are needed, so what should last belongs into signals. Rows may have any height, but only a whole
  number of pixels.
- `items` may be anything that turns into a slice, such as an `Rc<[usize]>`. Then a filter copies
  nothing.
- When the items change, the first row that can be seen stays where it is. If it is gone, the next
  one takes its place. A list that shows its start goes on to show it.
- Building rows needs their layout, and their layout can need other rows. So a frame repeats both
  until nothing is missing, at most eight times. If that is not enough, it shows what there is, and
  the next frame goes on.
- `Tree::scrolled` is a derived value with the position and the part that can be seen.
  `Property::ScrollPosition` goes the other way. The scrollbar uses only these two.

## Fields

Since U11 somebody can write into a line of text:

```rust
let text = app.signal(String::new());
let options = Field { placeholder: "Search".into(), max_length: Some(80), ..Field::default() };
let field = look.field(tree, parent, "Search", &text, options)?;
tree.focus(Some(field))?;
```

- The text belongs to the application. A field and everything else that reads the signal follow it,
  and a field follows the application.
- One character is what a reader sees as one, also if it has several code points. The cursor never
  stands inside of it, and Backspace deletes all of it.
- Left and right are directions on the screen, also in Arabic. Ctrl jumps over words, and Shift
  selects. The pointer selects letters, words with two clicks and the whole paragraph with three.
- What somebody selects can be pasted with the middle button, and what they copy with Ctrl+V. In
  `Headless`, `clipboard` and `set_clipboard` are the other application.
- Text from an input method is underlined until it is finished. The signal only gets what is finished.
- A function of the element comes before the field, so an application can take any key. The keys
  that a field does not need go on to parents and shortcuts.
- A field with one line does not grow with its text. A long line moves inside of it, so that the cursor can be
  seen.
- With `many_lines`, Enter begins a new line and long lines wrap. The field is as high as its text. Put it
  into an element that scrolls, and give it `grow`, so that a click below the text reaches it.

A backend asks `View::take_requests` what a field wants from the clipboard, and tells the input
method what `View::text_input` returns.

## Copying, pasting and dragging

Fields copy, paste and drag text by themselves. Everything else says what it takes and what it gives:

```rust
ui.column()
    .on_receive(Kinds::FILES, move |content| {
        if let Content::Files(paths) = content {
            files.update(|files| files.extend(paths.iter().cloned()));
        }
    })
    .background(|look: &Look, states: States| match states.dropping {
        true => look.track,
        false => look.surface,
    });
ui.image(Image::file(&path)).on_give(move || Some(vec![path.clone()].into()));
```

- `on_receive` gets what is dropped on the element, and what is pasted while it or something inside of it has
  the focus. `on_give` is asked when somebody drags the element or presses Ctrl+C on it.
- The innermost element that takes something gets it. Files go to an element that takes files, also if a field
  is above it. Files are also a text with their paths, for everyone who takes only text.
- `States::dropping` is `true` while something is over the element that would get it. In a field, a mark shows
  where a text would land.
- Something inside that reacts to a press, such as a button or a slider, does not start a drag.
- What comes from another application comes later. It goes to its element also if the focus moved on.
- In `Headless`, `drop_at` and `take_dragged` are the other application.

A backend sends `Input::DragMove`, `DragLeave` and `Drop`, and answers `Request::Accept`, `Drop` and `Drag`.

## From a change to pixels

```
event -> signals -> bindings -> marks on elements -> text -> layout -> areas -> draw -> commit
```

Each step runs only for elements that carry its mark.

| A change of | Text | Layout | Area to draw |
|---|---|---|---|
| Colour, radius, opacity | - | - | the element |
| Offset, scale, rotation | - | - | the element, where it was and where it is |
| Scroll position | - | -, except for new rows of a long list | what scrolls |
| Size, padding, gap, clip | - | from the nearest part with a fixed size | what looks different |
| Text, font | this label | from the nearest part with a fixed size | what looks different |
| Text or cursor of a field | this paragraph, if it changed | only if it gets higher or lower | what looks different, line by line |
| Order of children | - | from the nearest part with a fixed size | what looks different |
| Same value again | - | - | nothing |

Since U04 the areas come from the result and not from the marks. The new list of draw commands
is compared with the last one, and the places of all commands that are not in both are drawn
again. So a mark that is missing or too much can cost time but cannot leave old pixels behind.

## Partial drawing

One label changes (**measured**, microseconds, one thread). The partial result had the same
pixels as a full redraw in all 120 steps of each case.

| | Shape | Layout | Draw all | Draw the change |
|---|---|---|---|---|
| Bar 2880x51, 12 elements | 4 | 5 | 240 | 27 |
| Window 1440x900, 75 elements | 6 | 9 | 1588 | 35 |
| Window 2880x1800, 200 elements | 31 | 45 | 5449 | 57 |

This matters far more than the programming model. `vello_cpu` draws a small scene straight
into its place in the large buffer, so nothing is copied. The numbers of the finished library
are in [performance.md](performance.md#partial-drawing).

Two limits. The area must be cleared first, because `vello_cpu` can only draw over old pixels.
And Wadi accepts only the two pixel formats that Wayland
guarantees, while `vello_cpu` writes a third, so the changed area must be converted there.

The compositor pays too. With a small change 60 times per second in a 2880x1800 window
(**measured**, power of the whole processor package over idle):

| | Power | Client CPU | Compositor CPU |
|---|---|---|---|
| Draw everything | +3.01 W | 694 ms/s | 85 ms/s |
| Draw the change, but report everything as changed | +0.21 W | 47 ms/s | 242 ms/s |
| Draw and report only the change | no difference from idle | 23 ms/s | 47 ms/s |

## CPU or GPU

The same scene drawn by `vello_cpu` and `vello_gpu`, everything moving at 60 fps
(**measured**, median of 4 interleaved rounds, power over idle):

| Scene | Size | CPU | GPU |
|---|---|---|---|
| Panel with text | 420x120 | none | none |
| | 900x600 | none | none |
| | 2880x800 | +1.52 W | +1.50 W |
| | 2880x1800 | +3.36 W | +3.38 W |
| 15 scaled, slanted pictures | 900x600 | +1.28 W | +0.27 W |
| | 1440x900 | +1.98 W | +0.56 W |
| | 2880x800 | +2.68 W | +0.88 W |
| Panel moving 0.3 s out of every 2 s | 900x600 | none | none, +0.20 W if reopened each time |

"None" means below 0.2 W, which the sensor cannot separate from idle. Every variant kept
about 60 fps.

**The size of the surface is the wrong question. What matters is whether pictures move.**
For text and shapes, `vello_gpu` still prepares every shape on the CPU, so the GPU saves
nothing. For scaled pictures it needed a third to a fifth of the power in this test. This replaces the
earlier idea to use the GPU for anything large.

An open GPU painter also costs memory: 16 MiB PSS more than the CPU painter for a 900x600
panel, plus 42 MiB of GPU memory. With the default settings of `wgpu` the latter was
222 MiB. The setting `MemoryHints::MemoryUsage` made the difference.

### Policy

A window starts on the CPU. The automatic choice moves it to the GPU when all of these
hold, and back when they stop:

1. Pictures are scaled, rotated or moved on every frame.
2. They cover at least 400,000 physical pixels of what changes. At 900x600 and 120 Hz the CPU needs
   7.0 of the 8.3 ms of a frame, and the GPU leaves 7 ms of them free.
3. The motion lasts for 250 ms. Most transitions are over by then.
4. A GPU exists, has not failed in this session, and can draw the frame.

**The reason is smooth motion, not power.** In hidden sessions at 60 Hz the GPU saved power. On a real
display at 120 Hz it needed 0.2 to 1.0 W more, see [performance.md](performance.md). But there the CPU
only managed 36 pictures per second at 2880x800.

A window that is on the GPU stays there while half of that area moves, and for 500 ms without any
motion. So it does not go back and forth. Each change of the painter draws the whole window once,
because some pixels differ a little.

The GPU starts on another thread, which takes 75 ms with one driver and up to 300 ms with two. The CPU
draws meanwhile. An app can announce motion with `App::prepare_gpu`. Then the GPU draws from the first
frame on that finds it ready. It goes away five seconds after its last frame, or after another time that
the app chooses. `Window::use_gpu` overrides the choice for a window.

**The GPU draws into the same shared memory as the CPU.** Its picture is copied out of its own memory,
and only the areas that changed. This was measured against a surface of `wgpu` and needs no more power,
see [roadmap.md](roadmap.md). In exchange a window can change its painter at any time without a flicker,
a failure is repaired in the same frame, the compositor learns what changed, and there is no `unsafe`
code.

**Which GPU:** the one that needs less power. The driver of the other one is loaded too, because the
loader of Vulkan looks at all of them. An app that knows better sets `VK_DRIVER_FILES` for the process
before it starts. The library cannot do that, because changing the environment is `unsafe` in Rust.

## Screen readers and other help

An application says what its elements are, and with the feature `accessibility` a screen reader can read and
use it:

```rust
ui.list(&notes, |note| note.id, row).name("Notes");
// And in each row:
row.setting(open.map(move |open| Setting::Chosen(*open == Some(id))));
```

- **Buttons, labels, fields, switches, sliders and menus say all of it themselves.** A button and a row are
  called what the labels in them say, if they have no name of their own.
- **`View::describe` makes an outline:** what there is, in the order in which it is read, with names, places,
  settings and texts. Elements that only arrange others are not in it. It needs no reader, so a test can
  compare it with a stored text, as `examples/notes.rs` does, and find what lacks a name.
- `Property::Setting` says what a colour shows otherwise: on or off, chosen, or a number.
- **A long list has only the rows that exist,** but says how many there are, and each row says its number. While
  a list has the focus, a reader hears the chosen row.
- **A password has only dots,** also for a reader.
- What a reader does arrives as `Input::Act` and takes the same way as a key. So a disabled element does
  nothing, and neither does a window below a dialog.

**At rest.** The library asks the desktop once whether somebody listens, and hears when that changes. Nothing
else exists until then. With a reader, every window has an adapter of `accesskit_unix`, which answers questions on
a thread of its own. After each turn of the loop it gets what changed since the last one.

**Contrast and motion.** An application that asks for what the desktop prefers, for example with
`Theme::light_or_dark`, also gets a look with more contrast if somebody needs that, and nothing moves if somebody
does not like it. `App::reduce_motion` decides otherwise.

## Sleeping

- The process waits for events, one timer for the next known deadline, or a message. It has
  no periodic work.
- A frame is requested only when something changed, and only drawn when the compositor asks.
- A hidden window gets no frames, so its motions do not wake it. They are over when it is shown again.
- After the last frame of a motion there is one more wakeup, for the answer of the compositor, and then
  none.
- With the feature `gpu` there is one wakeup more, some seconds after the last frame of the GPU, to let it
  go.
- Clocks wait for the next moment at which the shown text changes, not one second.
- A blinking text cursor stops after five quiet seconds.
- A window that was quiet for five seconds gives its second buffer back. At 2880x1800 it takes
  20 MiB.
- A text on its way from or to another application is waited for like a file, for at most five
  seconds.
- A held key wakes the process for each repetition, and only until it goes up.
- The answer of the compositor to a picture ends the sleep too. So a change is two wakeups:
  one for its reason, and one shortly after for the answer.

The prototypes had 0 wakeups when nothing changed. This is a pass or fail test in every
milestone, because it does not vary between runs, unlike power.

## Not known

- One laptop with AMD graphics, on battery, and mostly at 60 Hz in a hidden session. No other GPU, and only
  one short measurement on a real display at 120 Hz.
- Another GPU renderer could be better at text than `vello_gpu`. None was compared.
- The reactive benchmark covers labels. Real components do more per change.
- The memory of rebuilding was not measured.
