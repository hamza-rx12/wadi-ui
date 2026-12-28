# Roadmap

What exists, what was decided on the way, and what is missing. The milestones themselves are
kept outside of this repository.

| Milestone | Outcome | State |
| --- | --- | --- |
| U01 | Workspace, element tree, layout and a picture without a display | Done |
| U02 | Text in every script | Done |
| U03 | State that updates only what uses it | Done |
| U04 | Draw only what changed | In progress |
| U05 | A real window, and the extension point for panels | |

U06 to U15 follow: input, popups, images, animation, lists, text fields, the GPU, desktop
windows, accessibility and the first release.

## What works now

- Boxes with a size, padding, gap, background, border and round corners, placed by flexbox.
- Labels in Latin, Arabic, Chinese and emoji, also mixed. They wrap, or end with an ellipsis
  after a number of lines. Family, size, weight, colour and alignment can be set.
- State in signals and derived values. Bindings connect it to single properties, and lists follow
  the items of a signal. A trace says what ran and why.
- An `App` that owns the fonts, glyphs and state of all its windows.
- Adding, moving and removing at any time. An old handle never points to a newer element.
- A role and a name on every element. They are stored and nothing reads them yet.
- Pictures in memory at any size and scale, with a clock that only the test moves.
- Counters for layouts, frames, shaped texts, bindings, marks and painted pixels. Tests count allocations themselves.

Try it with `cargo run --example notes -- notes.png 1.6`.

## Decisions in U01

**One tree instead of two.** `taffy` has a ready-made tree, but every element would then
exist twice and could leak in one of them. The core implements the traits of `taffy` for its
own tree. Dropping an element releases its layout too. The ready-made tree also needed 912
bytes for each box, on top of our own data. Now an element needs 594 bytes in total, measured
with 2000 boxes.

**Layout runs in physical pixels.** Border widths become whole before layout. Edges become
whole after it, and widths follow from the edges. All of it is in `pixels.rs`. The
experiment `cargo run --example rounding` shows why, with 30 touching boxes at scale 1.25:

| What is rounded | Blurred pixels | Background shining through | Box widths |
| --- | --- | --- | --- |
| Nothing | 22 | 0 | 15 to 16 |
| Position and width | 0 | 7 | 16 |
| Both edges | 0 | 0 | 16 to 17 |

The price is in the last column: equal boxes can differ by one pixel.

**An element that touches its parent or the element before it uses the pixel of that edge.**
`taffy` adds up 32-bit numbers, so an edge can be missed by a hair and round the other way.
Without the rule for parents, 796 of 40,000 random layouts had a gap or an overlap. Without
the rule for the element before, 58 of 2.8 million edges between centred or end-aligned boxes
did. With both there was none in 400,000 layouts of each kind.

**A tree knows which view used it last.** An application can swap the trees of two views. The
new view then forgets the old layout and draws everything.

**A frame is compared with the last one.** If the commands are the same, there is no frame.
This also covers changes outside of the window or in invisible elements.

**Elements can be 128 levels deep.** `taffy` calls itself for every level. A debug build on a
2 MiB stack ended the process between 200 and 400 levels. Adding more is an error instead.

## Decisions in U02

**Glyphs are drawn from outlines, not from an atlas.** An atlas keeps finished pictures of
glyphs in one large image. `vello_cpu` offers both, so both were measured, with labels in
1440x899 pixels:

| | 100 labels | 2000 labels | Process PSS with 100 labels |
| --- | --- | --- | --- |
| Outlines | 2.1 ms | 47 ms | 12.6 MiB |
| Atlas | 1.2 ms | 28 ms | 77 MiB |

The atlas would break the limit of 12 MiB for a window many times over. Drawing only what
changed (U04) saves far more time than the atlas and costs no memory.

**1024 outlines are kept, or twice as many as the last frames needed.** `vello_cpu` forgets
those that were not drawn for 64 frames, but text that grows in an animation fills the memory
faster than that. An outline takes 2 KB for Latin and up to 5 KB for Chinese, so 1024 are about
5 MB. An interface with 4 styles of Latin text needs about 400 and a page of Chinese about 600.
Above the limit all are dropped, and the next frame reads again what it needs. That made every
frame 2.7 times slower if a page showed more than 1024, so what the last 4 frames showed counts
too. The same happens with hinting for more than 16 fonts, sizes and weights in one frame.
That limit is now 64.

**A see-through colour fades emoji too.** They have their own colours, so they are drawn on a
layer that fades as a whole. Letters do not need it and cost the same as before.

**A label keeps its glyphs, not its layout.** The layout of `parley` takes about 4 KB for each
label and is needed only while lines are broken. A new width therefore shapes a label again,
but only if its lines can change.

**The ellipsis is our own work,** because `parley` has none. The text is cut in the order in
which it is read, and shaped again with its first direction. So the ellipsis is at the left
of an Arabic line, and at the right of an English one that ends with Arabic words.

**Fonts wait for the first text.** Finding the 763 fonts of this computer takes 13 ms, and a
window without text does not pay it. fontconfig is loaded at that moment too. Linked normally
it made each start 0.24 ms slower. Without fontconfig there are no system fonts, but no error.
Font files are mapped into memory, not copied.

**An application can say its language.** Chinese and Japanese share characters that look
different. Without a language this computer shows the Japanese shapes for Chinese text.

**Every glyph is checked before it is drawn first.** `glifo`, the text part of `vello_cpu`,
panics on damaged fonts. Catching that would not work in programs that abort on a panic. The
check reads a glyph as `glifo` will, and leaves it out if that fails. It takes 0.5 ms when 100
labels are drawn for the first time, and nothing later. 150,000 randomly damaged fonts then
did no harm.

**Text keeps its hinting,** which moves horizontal strokes to whole pixels. It is visibly
sharper at scale 1.

**An element can refuse to shrink.** Without that, long text beside a sidebar made the sidebar
narrower.

## Decisions in U03

**Our own runtime instead of `floem_reactive`.** Both were given the same nine small programs:

| | `floem_reactive` 0.2 | Ours |
| --- | --- | --- |
| Setting an equal value | Runs again | Runs nothing |
| A diamond, two ways from one value to a binding | Runs twice, once with old and new mixed | Runs once |
| A derived value that nobody reads | Computed with every change | Not computed |
| A value read only under a condition | Correct | Correct |
| Nested batches | Correct | Correct, there is nothing to nest |
| After a panic in a binding | Bindings of others stop | Others go on, and it runs after the next change |
| A binding of a row that is being removed | Runs without its item | Does not run |
| Reading a value whose owner is gone | Panics | Cannot happen, a handle keeps its value |
| A binding that changes what it reads | Ends the process | An error after 100 runs |

It also keeps its state in a thread-local. The price of our own is a file with 700 lines, and that a
closure which uses several signals needs a clone of each.

**A change marks, and an update runs.** Setting a signal runs nothing. It marks what depends on
it, and bindings wait in a queue of their tree until the next frame. So everything between two
frames is one batch without a function for it. Between a signal and a binding there can be
derived values. They are asked first, and if none of them changed, the binding does not run.

**Closures own state, and state owns nothing.** The graph of who read what holds only numbers.
Signals live as long as their handles, and bindings as long as their elements, so the two cannot
keep each other alive. An application can still make a circle, if it stores a derived value in a
signal that this value reads.

**One table says what a property affects.** It is in `property.rs` and also makes the
`Property` values, whose types fit: a colour for a width does not compile. No property only
moves an element yet, so the table has paint, layout, and text. Position comes with the first
one that does.

**The first error of a new binding goes to the caller, later ones to `Tree::take_errors`.** An
application can handle the first with `?`. Later there is no caller, and one mistake must not
stop the rest. At most 100 errors wait.

**The library makes the row of a list, and the application fills it.** So a row that cannot be
built can be removed again, whatever was done to it until then. It costs one element for each
row, also if the row only holds a label.

**Name and bindings are in a part that most elements do not have.** As ordinary fields the
bindings made every element 24 bytes larger and the first layout of 2000 boxes about 7% slower.
Now an element has 603 bytes instead of 611.

## Dependencies

All are maintained and under permissive licences, like everything they bring along. The
library uses 82 crates of others, 14 of them only while building. In U01 it was 27 and 7. The
stripped notes example has 4.1 MiB instead of 1.4. Most of both comes from `parley`, with the
tables of Unicode.

| Crate | Licence | For | Instead of |
| --- | --- | --- | --- |
| `taffy` 0.17 | MIT | Flexbox | Writing our own, which would not pay off |
| `parley` 0.14 | Apache-2.0 or MIT | Shaping, line breaks, both directions, fallback | `cosmic-text`, see the [research](stack-research.md) |
| `fontique` 0.14 | Apache-2.0 or MIT | Part of `parley`. Named only to load fontconfig late | |
| `vello_cpu` 0.5 | Apache-2.0 or MIT | Drawing | `tiny-skia`, 4 to 7 times slower with pictures in the research |
| `glifo` 0.6 | Apache-2.0 or MIT | Part of `vello_cpu`. Named only to make letters bolder | |
| `skrifa` 0.50 | MIT or Apache-2.0 | Reads fonts for the ones above. Named to find damaged glyphs | |
| `png` 0.18 | MIT or Apache-2.0 | Emoji. Tests and examples also use it directly | |

## Known gaps

- Every frame is drawn completely. U04 changes that.
- Emoji that are stored as pictures are decoded for every frame, about 33 us each. Partial
  drawing (U04) hides most of it. A cache can come with images (U07).
- A changed text always runs layout, also if the label keeps its size.
- A long text with a line limit is still shaped completely. 10,000 letters take 2 ms, and 1 ms
  more for each new width.
- A tab is shown as a single space. Tab stops can come with text fields (U11).
- Labels of different sizes cannot stand on one common line. `Align` has no value for it.
- Thai and similar scripts wrap in the middle of words. The dictionaries of `parley` for them
  would add 3 MB to every program.
- All paragraphs of a label have the alignment and direction of the first one.
- In debug builds, `icu_provider` prints a warning when Chinese or Japanese text is shaped.
  This repository turns it off in `Cargo.toml`. Applications have to do the same.
- A font made on purpose to use much memory or time is not stopped.
- Overwriting a font file in place can end the program, because the file is mapped. It happened
  in a test in which the new file was smaller. A copy would be safe, but the Chinese font alone
  has 19 MB. Decide before the first program that runs for days.
- Fonts that are installed while the program runs are not noticed.
- Frames do not say what changed or when to wake up. Nothing needs it before U04 and U09.
- No minimum and maximum size, percentages, wrapping of boxes, or corners that differ.
  They come with their first user.
- A box that is 1 logical pixel wide is 1 or 2 pixels wide at scale 1.6, depending on where it
  is. Borders are always the same width. A separator element should follow the border rule.
- Round corners differ from the exact shape by up to 49 of 255 in single pixels, because
  `vello_cpu` allows curves to be 0.25 pixels off. A see-through background can still show a
  little outside of an opaque round border.
- A handle used with a different tree than its own is not noticed. The same is true for a signal
  in a binding of another `App`: the binding runs once and never again.
- Memory for elements is kept at its largest size until the view is dropped, and that for
  signals and bindings until the `App` is.
- A change of a list copies its items and compares all of them, also if one changed. With 2000
  numbers and one move this takes 0.24 ms at 2 GHz. Long lists come in U10.
- If each row reads which one is selected, a new selection runs the binding of every row. Only the
  two rows that look different are marked.
- `Signal::update` copies the value, to notice if nothing changed.
- Derived values that depend on each other over thousands of steps can use up the stack. A debug
  build reaches about 2200 on a thread with 2 MiB, a release build 15,600.
- Two windows whose bindings change each other's state go on forever, with one frame each time. The
  limit of 100 runs only counts within one update of one window.
- `Tree::set_style` also replaces the properties that are bound, until their bindings run again.
- A panic in a derived value goes through the update, even if the binding that reads it would
  catch it.
- CI is written but has never run, because the repository has no remote.

## For U04

- `Tree::mark` is the one place through which every change goes, with the element and what the
  change affects. That is where an area to draw can start.
- `Counters::marked` counts these marks, and `Counters::bindings` what ran.
- A binding only calls the ordinary setters, so partial drawing needs to know nothing about
  state.
- Nothing shows the errors of bindings unless the application takes them. A window should hand them
  on by itself in U05, so that a mistake cannot go unnoticed.
- A backend must learn that a signal changed, or no frame follows. `Headless` does not need that,
  because the test calls `draw`. The queue of a tree is the place to ask in U05.
