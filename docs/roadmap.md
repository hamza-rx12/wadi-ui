# Roadmap

What exists, what was decided on the way, and what is missing. The milestones themselves are
kept outside of this repository.

| Milestone | Outcome | State |
| --- | --- | --- |
| U01 | Workspace, element tree, layout and a picture without a display | Done |
| U02 | Text in every script | Done |
| U03 | State that updates only what uses it | Done |
| U04 | Draw only what changed | Done |
| U05 | A real window, and the extension point for panels | Done |
| U06 | Pointer, keyboard and focus | Done |
| U07 | Popups, menus, tooltips and monitors | Done |
| U08 | Images and icons | Done |
| U09 | Animation | Done |
| U10 | Scrolling and long lists | Done |
| U11 | A text field | Done |
| U12 | The GPU, only while it is worth it | Done |
| U13 | Complete windows on every desktop | Done |
| U13b | Writing several lines, and dragging | Done |
| U14 | Screen readers | Done, but nobody has listened yet |
| U15 | Reliability, and what a release needs | Done, but nobody else has followed the guide yet |

Between U13 and U13b came a friendlier API, `Ui`. Version 0.1 is not released. See
[what blocks a release](#what-blocks-a-release).

## What works now

- Boxes with a size, padding, gap, background, border and round corners, placed by flexbox.
- SVG icons in one colour or in their own, also in menus.
- Pictures from PNG, JPEG and SVG files or from pixels, fitted or cropped to their box. They load on
  another thread, and stay within a limit.
- Position, scale, rotation, opacity, colours and sizes that move to new values, by a time and a curve or
  by a spring. Elements appear and leave with a motion, and glide when others make room. One switch
  turns all of it off.
- With the feature `gpu`, the GPU draws large pictures while they are scaled, turned or moved. It
  starts by itself and goes away some seconds later. Without a GPU that works, the CPU goes on.
- Labels in Latin, Arabic, Chinese and emoji, also mixed. They wrap, or end with an ellipsis
  after a number of lines. Family, size, weight, colour and alignment can be set.
- State in signals and derived values. Bindings connect it to single properties, and lists follow
  the items of a signal. A trace says what ran and why.
- An `App` that owns the fonts, glyphs, state and events of all its windows.
- Windows on Wayland with a title, limits for the size and fullscreen, at any scale. They follow
  what the compositor wants, and draw only when something changed and somebody can see it.
- Timers, messages from other threads, and files that the application waits for.
- Surfaces with a role from outside of the library, such as a panel.
- Pointer, touchpad and keyboard, with every layout of the system, key repeat, shortcuts for each
  window, and shapes of the pointer. Focus moves with Tab and shows a ring only for the keyboard.
- A button, a switch, a slider and a field. They use only what applications can use too.
- Popups that stay on the screen and follow their element. On top of them menus with submenus, for
  the pointer and the keyboard, and tooltips.
- Shadows, windows that draw their own frame, and a wish for blur behind them.
- Title bars with buttons where the compositor draws none, and edges that change the size. Dialogs that have
  to be answered first, and windows that ask to come forward.
- A light and a dark look, more contrast and less motion, as the desktop prefers. Colours follow at once.
- With the feature `accessibility`, screen readers read and use every window. A test finds elements that lack
  a name, also without it.
- A short way to build an interface, in which every property can follow a signal, the look, or what somebody
  does with the element.
- A list of the monitors that follows what is plugged in, and fullscreen on one of them.
- Areas that scroll up and down by wheel, touchpad, keys and a scrollbar, and lists of any length that build
  only the rows that can be seen. The keys choose a row, and other items leave the view where it is.
- A field for text in every language, with one line or many, with the clipboard, undo, input methods, and
  keys for accents. It can have a placeholder, a limit, a filter for letters, or hide a password.
- Files and text that are copied, pasted, dragged and dropped, inside of the application and between
  applications.
- Adding, moving and removing at any time. An old handle never points to a newer element.
- Pictures in memory at any size and scale, with a clock that only the test moves.
- Only what looks different is drawn, with the same pixels as a drawing of everything. Every frame
  says which areas changed. `show_changes` colours them for a moment.
- Clipping to the inside of an element, also with round corners, and opacity of whole groups.
- Counters for layouts, placed elements, frames, shaped texts, bindings, marks and painted pixels.
  Tests count allocations themselves.

Try it with `cargo run --example counter`, `cargo run --example notes` and
`cargo run --release --example list`.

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

## Decisions in U04

**The areas come from comparing draw commands.** The view makes its whole list of commands for
each frame, which takes about 0.1 us for each. A command that was in the last list too, in the
same order, stays. Where the others are or were is drawn again. The prompt had asked every element
to remember its place. This is safer: moving, removing, clipping, a new order and the opacity of
a parent need no code of their own, and a mistake in a mark cannot leave old pixels behind.

**An area is drawn at its own place in the picture, with a border of one tile around it.** Four ways
were compared in an experiment, with one label of 100x24 pixels:

| | Bar 2880x51 | Window 1440x900 | Window 2880x1800 | Same pixels as a full drawing |
| --- | --- | --- | --- | --- |
| Move the area to the origin | 34 us | 23 us | 3.2 us | No, some bytes differ by 1 |
| Clip the whole picture | 59 us | 38 us | 40 us | Yes |
| Let the target begin at the area | 46 us | 26 us | 7.8 us | Yes, with the two rules below |
| Draw everything | 630 us | 4100 us | 12,400 us | |

The third one is used. Random tests found two more places where `vello_cpu` rounds differently by
one step: it treats the 4x4 tile in which a shape begins or ends as an edge, and it adds up the
position inside of an emoji from the first pixel that it draws. So the scene is one tile larger
than the area, also outside of the picture, and an area that touches a text with emoji begins at the
left side of that text. After that, 1,200,000 random areas and 6000 random sequences of 150 changes
had no different pixel.

**Text is cut at its bounds.** The core works out how far the glyphs reach from the outlines in the
font. Of 47,000 texts in all 679 fonts of this computer 17 reached further, mostly because
`vello_cpu` draws spikes when it makes thin Chinese letters bolder. Damaged fonts can draw
anywhere: without the cut, one of 340 texts in randomly damaged fonts did. The cut makes a complete
drawing of 100 labels 9% slower, and a partial one not at all.

**A clip around everything avoids a panic in `vello_cpu` 0.5.** It panics when a round clip and
something in it both go on behind the right side of the picture. The random tests found this once
in 3000 runs. 14 million random pictures had 8082 panics without another clip around them, and none
with one, with the same pixels. It costs time, so it is only there when it is needed. There is no
newer version yet. Look at `paint_area` again when there is one.

**Layout starts at the nearest part whose size cannot change.** Its width and height must be fixed in
pixels, or be stretched in a parent that is fixed. `taffy` remembers results too, so this mainly
saves the way from the root.

**Two areas become one if that adds fewer than 2000 pixels, and there are at most 16.** An area costs
about 3.5 us and a pixel 2 ns, so 2000 pixels are worth one area. Each text that an area touches
costs about 30 us more, however little of it shows.

**`opacity` and `clip` came earlier than planned,** because partial drawing has to be right with them,
and input in U06 needs to know what is cut off. Opacity fades an element and everything in it as one
picture. An opacity of 0 draws nothing.

## Decisions in U05

**The loop is one call of `poll`, not `calloop`.** Both were built and measured with the same window:

| | Own loop | `calloop` |
| --- | --- | --- |
| Wakeups at rest | 0 | 0 |
| Crates in the experiment | 31 | 38 |
| Stripped program | 775 KB | 857 KB |

We need timers, one way to wake it from other threads, and a list of files. That is about 100
lines. The order is also ours: everything that has arrived is handled before the next picture, and
events that a role read for others are handled before sleeping. `prepare_read` of `wayland-client`
says that it returns `None` when events are waiting, but version 0.31 does not do that. A test
found an application that slept with a closed window in its queue.

**Drawing goes directly into the memory that the compositor reads.** `vello_cpu` writes red first and
Wayland wants blue first, so the drawn areas are swapped afterwards, in place. For a label this
takes 2.4 us, and for all of 2880x1800 pixels 2.8 ms. A second picture for this would take 20 MiB.

**Each buffer remembers what changed since it was used.** The compositor may keep a buffer for as long
as it likes. Then another one is used, at most three, and only what it lacks is drawn.

**Reading comes before sending.** A compositor says why it ends a connection. If our next request fails
first, `wayland-client` refuses to read that reason. So the loop reads once more before it sends.

**A closed connection ends the application.** `App::run` returns an error and all windows are closed.
Going on with a new connection would be possible, but nothing needs it yet.

**`Window::tree` takes a function.** The other choice was a guard. With one, `tree.add(tree.root(), ..)`
does not compile, and a guard that is kept too long would stop the window.

## Decisions in U06

**The view hands out functions, and the backend runs them.** The view cannot run them itself, because
it is borrowed then, and a function that adds a row or removes its own button would panic. So
`View::next_call` returns a function, the backend runs it with nothing borrowed, and `View::answer`
takes the reply. If a function panics or lets the loop turn, the view goes on with the next one.

**States are signals and not flags in a style.** The other choice was a style for each state, such as a
hover style in `BoxStyle`. That would need rules for which one wins, and memory in each
element. With a signal the existing bindings do the work, and an element that does not react costs
nothing: 1000 movements over it run no binding, lay out nothing and draw nothing.

**The pointer is looked up in the last frame.** Somebody clicks on what they see. So a press goes by the
places of the last picture, also if a signal has changed since. Drawing and looking up share the
code that works out the edges, and so agree about every pixel.

**Something that flees from the pointer gets three chances.** When a new layout brings another element
under the pointer, its states can change the layout again. After three rounds the frame is drawn as
it is.

**The focus never stays on something that cannot be seen.** Enter would then press a button that nobody
sees. If its element is removed, disabled or gets an opacity of 0, the focus goes to the next one
that can have it, or to the last one before.

**An empty space takes no focus away.** Browsers do that, and people who click beside a field then lose
their place. Here the focus only moves to something that can have it.

**Shortcuts look at the Latin letter of a key.** With an Arabic layout the N key writes ى, and Ctrl+N
should still work. So each key also has the character of the current layout, or, if that is not
Latin, of the first layout that has one.

**The keymap is read, not mapped.** Compositors send it as a file, and most programs map it into memory,
which needs `unsafe`. Reading 70 KB once is as good.

**The ring is drawn by the core,** over the neighbours of the element. As a part of each element it would
need space there, or be cut off by the next one. In a clipped list there is often no room beside a
row. There the ring moves inwards, so that it always has four sides. An application can change its look, or turn
it off and use `States::ring`.

## Decisions in U07

**A popup is a window.** `Window::open_popup` returns the same `Window` as `App::open`, with the same tree,
bindings and input. It never fails: if the window below is closed, the popup is closed too, which
an application has to expect at any time anyway. Compositors close popups before their first
picture, while they are drawn, and together with a monitor.

**The compositor places it.** Only the compositor knows where the window is on the screen. So a popup
says beside which element it wants to be, on which side, and that it may flip, move and get
smaller. The space between both is a part of the element for the compositor. As a distance it would
be lost when the popup flips, because compositors do not turn it around.

**Its size comes from its content,** and not from the application. The layout runs once with as much
room as there is, and the result is asked for. When the content changes, the popup follows.

**Each press opens menus once, and only on its own window.** With the press a menu takes the keyboard, and the
compositor closes it after a click on another application. The protocol lets a compositor close a menu at
once that comes with an old press. One of three compositors in the tests does that. So a menu without a
press of its own opens without this right. It gets its keys through its window, and closes when
that loses the keyboard.

**The press that closes a menu does nothing else.** Otherwise a press on the button that opened the menu would
close it and open it again.

**A menu has one highlighted entry,** and not one for the pointer and one for the focus. A signal holds it.
The elements of a menu cannot have the focus, because the window below still shows its own.

**A submenu waits for 200 ms** until the pointer rests, for opening as well as for closing. The way to a
submenu often leads over the next entry, and the menu should not close on this way.

**What a closed window owns is dropped at once.** Functions in a popup usually own the popup itself. That is a
circle, and would keep it for ever. So closing removes all elements with their functions.

**Elements are where the last frame showed them,** also for popups. They ask for a size at a new scale, and wait
for the answer. Until the next frame, the pointer and the menus below still count with the old one.

**The shadow is in the margin of the picture.** A window with a shadow is larger for the painter, and the
compositor is told where it really ends. Sizes, positions and the pointer count from there.

## Decisions in U08

**A picture takes the size of its box.** The core asks for exactly the physical pixels inside of the
border. So a picture that arrives cannot move anything. A round corner and the polygon of
`set_outline` cut it off for the painter and for the pointer.

**One thread for all pictures, only while there are any to load.** It reads the files away from the
loop, and puts the pixels where all elements that show the picture find them. Then it wakes the loop
like `App::receive` does. It never touches an element, so a picture can arrive after its element is
gone. It stops early if nobody waits any more. A panic while decoding costs only this one picture.

**The room is taken before loading.** `App::set_image_limit` says how many bytes of finished pixels all
windows may have. The default is 64 MiB, enough for one picture on a whole 5K monitor. If there is no
room, pictures that nobody shows go, the one that was not used for longest first. What is on the
screen always stays. Otherwise a grid that is a little too large would load its pictures again and
again. A picture that found no room is asked for again when there is some.

**The old picture stays until the new size is there.** Otherwise everything would flash while a window
is resized. It stays in the middle and is not stretched, because a stretched one had other pixels in
a partial drawing than in a complete one.

**Made smaller while reading.** The rows of a PNG go directly into the filter. A JPEG is first made 2, 4 or
8 times smaller by its decoder. That way a 4K picture for a small box never needs its 33 MB. Making
smaller takes the average of all pixels, and making larger blends the nearest ones. Against
ImageMagick the difference is 0.1 to 3 of 255 on average, depending on the picture.

**The limit is memory, not pixels.** Decoding one picture may take 96 MiB on top. Interlaced PNG and
progressive JPEG need most of the picture at once, so they are refused sooner: a progressive
JPEG at about 16 megapixels. Others of 48 megapixels need 3 to 54 MiB. Files may have 128 MiB. A
file gets five seconds, checked at each row, but a drive that does not answer cannot be stopped.
Animated PNG, and JPEG that is lossless or CMYK, are refused.

**One SVG mask for every tint.** The worker draws an icon at each physical size that is needed.
Highlighting a menu entry only changes the colour in the painter. A submenu arrow uses the same path
as any other icon. The notes example shows icons on a button and in its menus.

**`resvg` for SVG.** The first version was our own, with paths and basic shapes in one colour. It
refused 1498 of the 1500 action icons of Breeze and 79 of the 81 app icons in hicolor, because icon
themes use style sheets, references, transforms, gradients and opacity. `resvg` draws 16,808 of the
16,809 icons on the machine of the author. It costs 12 crates and 0.9 MB, and it is only used by the
worker. Drawing the result with `vello_cpu` instead would need our own code for masks, filters and
opacity.

**An SVG is checked before it is drawn.** `resvg` cannot be stopped, and a small file can ask for a
lot. One arc with a radius of 1e38 never ended. So a file may have 1 MiB of text, 4 MiB with every
reference replaced by a copy, 64 elements inside of each other, and numbers up to a million. What
it paints is added up before, and may not take more than about three seconds. Patterns, markers and rare
filters are refused, which is why the icon of `btop` is missing. After that, 3 million damaged copies
of real icons caused no panic, and none took longer than 1.7 seconds. An icon cannot open other files,
and its text is not drawn.

## Decisions in U09

**A motion belongs to a property, not to a change.** `Tree::animate` says once how a property gets to
new values. Bindings and handlers set values like before, and `Tree::style` returns the new one at once.
So nothing of the application runs while something moves.

**Each place on the way is computed from the time since the start.** Nothing adds up small steps. The
tests see the same pictures at 1000 and 100 frames per second and with uneven ones, and a frame that
comes a day late shows the end. A spring uses the exact formula of a weight with friction, and ends when
less than 1/3800 of the way is left.

**A new end takes over the place and the speed.** Of the old speed nothing is left after a quarter of a
second. Without this limit, a motion of 10 seconds after one of 50 ms went 30 times too far.

**The compositor is the clock.** While something moves, each frame asks for the next one, also if no pixel
changed in it. A hidden window gets no answer, so it sleeps. What began before is over when it is shown
again. There is no timer.

**A removed element is gone for the application at once.** What can still be seen of it has new handles
that nobody knows, and no bindings or functions. It takes no room, no click and no focus. Otherwise
every function of an application would have to ask whether its element is only half there. At most 64 can
be on their way out in one window, because a hidden one has no frames in which they could end.

**`animate_place` moves pictures of the old layout, not the layout.** One layout runs, and then the element
is drawn at a distance that goes to 0. So a list with 100 rows that make room needs one layout and
not 20.

**Positions are whole pixels.** Text stays sharp and keeps its letters. Only scale and rotation use
the transforms of the painter. Letters are drawn without hints there, because `glifo` keeps those with
hints for each size. 100 sizes took 3.4 MB of letters with them and none without.

**What is scaled or turned is drawn from its left side.** `vello_cpu` adds up places in pictures and along
slanted edges from the first pixel that it draws. A partial drawing that began in the middle
differed by 1 of 255 in 7 of 1500 pictures. It can also draw a faint pixel beside a slanted edge, so these
shapes are cut at their bounds.

**Pictures wait for the last size.** While any size moves, an element keeps the picture that it has. Otherwise
each frame would load the file once more.

## Decisions in U10

**What scrolls is drawn higher up, and not laid out again.** An element knows by how many whole
pixels its children are drawn higher. A scroll changes this number. So text stays sharp, and a page
of text scrolls without a layout.

**The place of a long list is a row and not a distance.** Nobody knows how high 100,000 rows are
before they are built. So the list remembers one row that can be seen, and where it is. All others
follow from it. If rows above get higher, come or go, nothing moves on the screen.

**The scrollbar of a long list counts rows and not pixels.** Its position is the number of rows
above the view, divided by those above and below. This is exact without knowing any height, so the
thumb never jumps back. In a list with rows of very different heights, it moves faster over the low
ones.

**A place in the middle is searched for.** A thumb that is dragged to 70 % asks for a position, and
which row is there depends on the heights of the rows around it. The list builds a page, looks where
that is, and corrects it. In 400 jumps over 100,000 rows of mixed heights, 83 % took at most three
rounds of building and layout, and 99 % at most eight. More than eight wait for the next frame. In
a list whose parts have rows of 2, 500 and 4 to 170 pixels, the worst of 100 jumps took 31 rounds,
so four frames. It always arrives, and the thumb stays with the pointer meanwhile.

**A row that goes out of sight is removed.** It is not kept for another item, because then every row
would have to forget what it was. What has to last belongs into the state of the application. A row
with the focus, or with a button held on it, stays. Rows that scroll in or out do not play the
motions for coming and going.

**Fingers move the content directly, and it goes on when they are lifted.** The speed comes from the
times of the last 100 ms of events, and falls to a third every 0.36 seconds. The place is computed
from the time since the fingers were lifted, like any other motion. A wheel moves by 60 pixels for
each step, in 150 ms.

**The pixels that are there already are not moved.** That was tried: it copies the old picture and
draws only the new strip. At 900x600 and scale 1.6 it takes 0.1 ms instead of 0.9 ms for each frame.
But in 273 to 314 of 320 pictures some pixels differed from a new drawing. Most differed by 1 of 255
in a slanted edge, because `vello_cpu` adds up along it from the first pixel. Scrolling needs 0.07 W
more than the same input without scrolling, and this could save only a part of that. So the rule
that a partial drawing has the pixels of a complete one stays.

**Choosing rows with the keyboard is a function of its own.** `Tree::choose_with_keys` needs only a
signal with the key of the chosen row. A list without it scrolls with the same keys.

## Decisions in U11

**The text is ours, and `parley` says where letters are.** `parley` has an editor for plain text,
and the plan was to build on it. An experiment gave it six texts with characters that consist of
several code points, and pressed Backspace once:

| Text | Left by the editor of `parley` | Left by ours |
| --- | --- | --- |
| `e` with an accent of its own | `e` | nothing |
| An Arabic letter with a vowel sign | the letter | nothing |
| The flag of Morocco | half of the flag | nothing |
| A Korean syllable of three parts | two parts | nothing |
| An astronaut, an emoji made of two | nothing | nothing |
| A thumb with a colour of skin | nothing | nothing |

Its cursor does stop only between characters. So the text, the selection and what can be undone are in
`edit.rs`, and moving, selecting and pointing ask the shaped line of `parley`. The places between
characters come from `icu_segmenter`, which `parley` uses too.

**The text is in a signal of the application,** and both sides may change it. If the application
sets another text, the cursor stays beside the same letters, and nothing can be undone any more. The
library never decides what a text means: Enter, Escape and the keys up and down go to the
application.

**A field is a label that shows something else than its text.** For a password that is a dot for
each character. So nothing that reads elements can come across a password by accident. It is not
copied, no input method gets it, nothing of it can be undone, and a double click does not show where
its words are.

**A letter shapes one line and lays out nothing.** The size of a field does not depend on its text,
so the property table has a new kind for this. Its height comes from the font and not from the
letters, or it would jump with the first Chinese one. The shaped line takes some KB, so only the
field with the focus keeps it.

**The cursor blinks for five seconds after the last key, and then stays.** Each change of it is two
wakeups and draws only the cursor. In a hidden window, without the focus, or with
`App::reduce_motion` it does not blink.

**A paste is asked for and comes later.** Another application can be slow or never answer. So the text
comes through a pipe that the loop watches, and after five seconds nobody waits any more. An own text
is there at once, and comes before the letters that are typed after it. At most 1 MiB is read,
and a field takes 16 KiB.

**An input method is told about a field after each frame.** Both sides talk at the same time. So
everything that it says about an earlier field is ignored, and it has to begin again when the cursor
moves, the application changes the text, or another field gets the focus.

**What the review found.** An accent was lost right after a click. Sway told a window nothing about
its fields, because we asked for that only together with the first keyboard. A long text was drawn
over the padding of its field. The random drawing test hardly ever showed a cursor or a selection,
so it has a part of its own for fields now.

**Accents are read from the table of the system.** The dead keys and the Compose key work as in
other applications, also with the own file of a person. The table is read with the first such key,
because most people have none. That takes 2.5 ms and 0.1 MiB.

## Decisions in U12

**The GPU draws into its own memory, and the picture is copied from there.** The plan was a surface of
`wgpu` that the compositor shows directly. That needs `unsafe` code, the C library of Wayland and a
second way to show a window. So both ways were measured first, with fifteen slanted pictures in a hidden
session (power over idle, median of 4 rounds):

| Size | CPU | GPU, surface | GPU, copied |
| --- | --- | --- | --- |
| 300x200 | +0.09 W | +0.10 W | +0.09 W |
| 600x400 | +0.23 W | +0.17 W | +0.18 W |
| 900x600 | +0.74 W | +0.33 W | +0.31 W |
| 2880x800 | +1.28 W, 42 pictures per second | +1.08 W | +0.97 W |

The copy needs no more power than the surface. It takes 2.5 ms at 900x600 and 4.1 ms at 2880x800, in
which the thread waits. In exchange both painters fill the same buffers, so a window can change
between them at any time, and a failure is repaired in the same frame.

**Both painters share the code for shapes.** `scene.rs` says what a box, a shadow or a text looks like,
and each painter only passes that on to its library. Every stored picture is compared between both. They
differ by at most 3 of 255. In 3,000 random runs nothing differed by more than 8, except for three
values of up to 11 where a whole interface shrank to a few pixels.

**The GPU is there for smooth motion.** The table above comes from a hidden session at 60 Hz. On the real
display at 120 Hz the GPU needed 0.2 to 1.0 W more than the CPU. The rule stays, because the CPU has no
time left there: it draws 36 pictures per second at 2880x800, and the GPU 120.

**Emoji can keep a window on the CPU.** `vello_gpu` draws emoji that are stored as pictures only from an
atlas, and only upright and up to 128 pixels. Otherwise it panics. Such frames are for the CPU.

**A moving text is not drawn into a picture first.** That was worth a test, because it would make the
GPU useful for panels. But a sliding panel with text at 2880x800 needs no measurable power on the
CPU today. As a picture it took +0.14 W on the GPU and +0.29 W on the CPU.

**A failure is final.** The GPU could be tried again, but a missing or broken driver would fail again,
and each try costs up to 300 ms. The reason is printed once. Panics of the libraries count as
failures, which needs a program that unwinds. With `panic = "abort"` they end it.

**Only one thread at a time starts a GPU.** The loader of Vulkan crashed in the driver of NVIDIA when
two threads did it at once. The lock is the only global thing in the library, because the loader is
global too.

**What the review found.** The memory for the newest window size was given back instead of the oldest.
A picture larger than the GPU allows would have been a failure, and so the end of the GPU. With
`keep_gpu` of zero, the GPU would have started again for each frame. And a short transition after a
long rest started it at once, because the last motion still counted.

## Decisions in U13

**Small code instead of less code.** The notes window was above its limit of 12 MiB, and half of that was the
program itself. Built for size, except for painting and layout, it takes 1 MiB less and paints as fast. See
[performance.md](performance.md#small-code). `Cargo.toml` of an application needs the same lines, because
Cargo ignores those of a library.

**The edges of a window are a matter of the Wayland crate.** The first idea was an element for each edge. But
they lie outside of the window, where no element is, and the application would have to leave them alone.
Now the shadow itself is the edge, and nobody has to know.

**A title bar is made of ordinary elements.** `Theme::frame` uses only what every application can use, and so
does every other ready-made element. An application that wants a bar with a search field in it can write
its own, with `Window::state` and `Window::start_move`.

**A reader for D-Bus of our own.** `zbus` was measured with 1.1 MiB and a thread, for one setting. Ours has
355 lines, no thread and no wakeups. It can ask for one setting and nothing else. It waits
for the first answer for at most a tenth of a second, because the window would flash in the wrong colours
otherwise.

**A look is a value, and a theme makes elements.** Before U13, `Look` was both. With a look that can
change, an element has to know where to read it later, so `Theme` holds a value or a signal.

**The library blocks the window below a dialog itself.** The protocol for modal dialogs is new, and even a
compositor that knows it may only use it as a hint.

**What the review found.** Two quick clicks on two neighbours were a double click on the second one. On
compositors that do not say "leave" when a window begins to move, the button stayed pressed, so nothing
reacted any more. The toolkit called a window tiled only if all four sides were.

**What was seen on real compositors.** The test `windows_on_a_real_compositor` moves a window by its bar and
changes its size by its corner in Sway and Wadi. In River with Wadi, the window manager draws a border of its
own and cuts off the shadow. There the size changes only with the keys and buttons of the window manager.

## Decisions for the friendlier API

**A builder that runs once, and no macro language.** `Ui` reads like GPUI or egui, but nothing is built
again: it calls the functions of the tree, one after the other. So everything after the first picture costs
what it did before. The page of the notes example got from 709 lines to 548, with the same pixels.

**Every property takes every kind of value.** `Value` tells a number from a signal and from a closure by
its type. The other way was a function for each kind, such as `label_bound` or `background_from_look`, and
nobody would remember them.

**The first error ends the building.** With a `Result` from each line, the `?` was longer than the rest. Now
the error has the line of the application, so nothing is lost.

**It costs 1% of the first picture.** Each value is set on its own, and by hand they are set together. That
is 0.5 us for a row of three elements. Collecting the values first saved nothing. See
[performance.md](performance.md#building-with-ui).

**What the review found.** The colour of a label came back when the look changed, although the application had
given it another one. `Tree::unbind` now ends what a value replaces. Letters that were typed right after
Ctrl+N, before the next frame, were lost, also in U13. Now what a function opened is there before the next
key.

## Decisions in U13b

**Every paragraph is a layout of its own.** The first try gave the whole text to `parley`, as its own editor
does. In Arabic that did not work: after Enter the cursor stayed on the line before, and the arrow keys got
stuck. With one layout for each paragraph, `parley` never sees a line break, and the way from one line to the
next is our own code. It has two more advantages. A letter shapes only its paragraph, and each paragraph has
the direction of its own letters.

**Each line is drawn by itself.** A letter in a text of 16 KiB took 16 ms at first, because the whole text was
one command, and so it was painted again. Now it takes 0.8 ms. See [performance.md](performance.md#typing).

**The field grows, and something else scrolls.** A field with its own scrollbar would be a second kind of
scrolling, with its own keys and wheel. So a field with many lines is as high as its text, and belongs into an
element that scrolls. That one follows the cursor.

**One function for what is dropped and what is pasted.** `on_receive` gets both, and `on_give` is asked by a
drag and by Ctrl+C. An application that supports dragging has a way by keyboard for free.

**Files count before text.** Every file manager offers the paths as a text too. If a field took that, nobody could
drop a picture on a page with text. But browsers offer links as a list of addresses, like files. So what arrives
decides, and a link is a text.

**Only copies.** A move means that the source deletes something after the target said that it is safe. That is
where data gets lost, and no example needs it.

**What the review found.** Links from a browser did nothing. A slider on something that can be dragged could not
be used. A window behind a dialog that opened in the middle never heard that a drag was over. Whoever dropped
something on a window that closed waited for an answer. A drag named the last key instead of the button, if
somebody pressed one meanwhile, and a compositor refuses that. All of these have a test now.

**A window stayed when its application was gone.** The sessions of River found this. Since U13 the title bar
owned its window, and the window owned the title bar. A program that closes its windows never noticed. One that
only dropped its `App` left a window on the screen that answered nobody. A test with every ready-made element
now looks for such circles.

**What was seen on real compositors.** `something_is_dragged_on_a_real_compositor` drags files and text in hidden
sessions of Sway, River and Wadi. In Sway, a picture and a word also went from one notes window into another
one, which was another process.

## Decisions in U14

**The core describes, and the library tells.** `View::describe` returns an outline of ordinary values, and knows no
reader. So a test can store the outline of a whole app and compare it, and the crate for readers can be
replaced.

**Nothing starts until somebody listens.** `accesskit_unix` starts a thread and a connection when its first adapter
is made, also if nobody listens. So our own small reader for D-Bus asks first, and adapters exist only while the
answer is yes. That costs 0.6 MiB and no wakeups, see [performance.md](performance.md#screen-readers).

**What changed is found by comparing.** The outline is made again after each turn, and only differences go to the
reader. The other way, to mark whatever changes, would cost something in every app, also without a reader.

**`accessibility` is not on by default.** It brings many crates and 2 MB of program. An application for other
people should turn it on.

**More contrast and less motion come along.** Whoever asks for light and dark gets both, on the same connection.
No application has to think of it.

**An older `blocking`.** That crate belongs to `zbus`. Since 1.7.0 its idle thread never ends, and wakes up twice a
second. `Cargo.lock` holds 1.6.2, which ends after half a second. Applications have a lock file of their own, so
the documentation of the crate tells them. A limit in `Cargo.toml` would reach them, but then an application in
which something else needs 1.7 could not be built. Nobody has reported it to its authors yet.

**What the review found.** Closing a tooltip closed the dialog of its window, since U13. A row said the names of its
buttons as well. A reader could not scroll to something disabled. After a reader had gone, the program never
slept again. All of these have a test now, the last one in `scripts/test-readers.sh`.

## Decisions in U15

**Hours of random use, in rounds.** `scripts/soak.sh` runs one program for hours in a hidden session. In each round,
windows, dialogs, menus and what is in them come, change and go, while a pointer and a keyboard are used, monitors
are plugged in and out, the program or the compositor stands still for a moment, and readers come and go. Then
everything closes, and the program has to sleep: not one wakeup in any thread, and no more files or threads than
before. One rest at the end would not show when something began to go wrong.

**It counts the memory in use, and not what the system shows.** The memory of the process goes up and down by many
MiB, because the system keeps what was given back. A leak of 100 KB in each hour would not be seen in it.

**What it found.** With several windows open, a screen reader that came at a bad moment ended the program.
`accesskit_atspi_common` 0.19 searched a list as if it was sorted, and it was not always. It took 20 minutes of random
use to happen once, after 40 readers had come and gone without harm in U14. Version 0.21 sorts the list.
`scripts/test-readers.sh` now brings the windows into the wrong order on purpose.

**Everybody gets a turn.** While something moved, the compositor had often answered before the loop went to sleep. It then
went on at once, and did not look whether another thread had sent something, or whether a file could be read, until the
motion ended. The long test found it once, after two hours, as a wait of more than six seconds. Now each turn looks at
everything. The long test counts turns instead of seconds, so an hour of it shows more than eight did before.

**What others offer is ours.** The toolkit keeps each offer of the clipboard inside of the data of that offer, so none
ever becomes free, also in its newest version 0.21.1. `offers.rs` takes them without it, in 130 lines without a lock.
An offer goes back to the compositor when it is dropped, so nobody can forget that.

**A strange message is left out.** Every program of the session can send us something over D-Bus. Before, one message
that was too long or had an unknown field ended the conversation, and the program never again heard about light
and dark, or about readers.

**Fonts stay mapped.** Overwriting a font file in place can end the program. A copy in memory would be safe, but
costs 19 MB for the Chinese font alone, in every program and all the time. Package managers and font managers write
a new file and rename it, which does no harm.

**What the public API lost.** `App::prefers_less_motion` and `Wayland::window_state` had no user. Of 856 public
names, 12 more were used only by tests. The examples use three of them now. Nine stay as they are, because an
application would miss them, such as the font of a label or its alignment.

**The guide is a test.** [guide.md](guide.md) builds a list of tasks in five steps. The tests compile the steps, and
compare the last one with `examples/tasks.rs`, so it cannot become wrong unnoticed.

**No release.** That is a decision of the owner.

## Decisions about memory after U15

**fontconfig stays in memory.** `fontique` has no way to give its rules back. A changed copy in this repository
[saved 0.7 MiB](performance.md#the-rules-of-fontconfig), and brought the notes window under its limit. But `cargo audit` skips
copies, and somebody would have to bring every new version into it. The owner keeps the library as its authors
publish it. The work waits on the branch `perf/font-memory`, for example until `fontique` can do the same.

**No `unsafe` for `malloc_trim`.** It would save more after hours of use. The owner prefers safe code, and variables of
the environment do the same. What else was tried is in the [measurements](performance.md#hours-of-random-use).

**CI looks for known problems.** `cargo audit` runs after each change of `Cargo.lock` and once a week, because problems
become known without a change of ours. It also fails for a crate that is no longer maintained. The exceptions are in
`.cargo/audit.toml`, each with its reason.

## The licence

**MIT or Apache-2.0, whichever somebody prefers,** like Rust itself. MIT is short, and fits programs under version 2 of the
GPL. Apache-2.0 also gives a permission for patents. Each crate links to both texts, so its package contains them. All
dependencies have permissive licences too: these two, or Unicode-3.0, BSD, Zlib and ISC. `codespan-reporting` and
`spirv` have only Apache-2.0. They come with the feature `gpu`.

## What blocks a release

| What | Who can do it |
| --- | --- |
| **The names on crates.io**, and `publish = false` in `Cargo.toml` | The owner |
| **Somebody has to follow the guide** who does not know the project | A person whom the owner chooses |
| **GNOME and KDE**, with the [list](desktop-checklist.md) | Somebody with these desktops |
| **Orca**, with the [other list](desktop-checklist.md#the-notes-app-with-a-screen-reader) | Somebody who listens |

These do not block it, but have to be said in the release:

- An application with `accessibility` has to hold `blocking` at 1.6.2 in its own lock file, or it wakes up twice a
  second after a reader has gone. Its newest version, 1.7.0, still does that.
- `accesskit_unix` uses `zbus` 5. Three of its parts, `zbus_names`, `zvariant` and `zvariant_derive`, count as
  unmaintained, because `zbus` 6 contains them. No known problem in them is open.
- The notes window can need more memory than its limit of 12 MiB, depending on the fonts that other programs have open.

## Dependencies

All are maintained and under permissive licences, like everything they bring along. The
library uses 121 crates of others. In U01 it was 27, and 82 before there were windows. The
stripped notes example had 5.2 MiB in U07 and 6.9 in U12. Built for size it has 5.9. Most of it comes
from `parley`, with the tables of Unicode, and from `resvg`. The feature `gpu` brings 37 more crates and
4.8 MiB, and `accessibility` 74 more and 1.9 MiB.

| Crate | Licence | For | Instead of |
| --- | --- | --- | --- |
| `taffy` 0.17 | MIT | Flexbox | Writing our own, which would not pay off |
| `parley` 0.14 | Apache-2.0 or MIT | Shaping, line breaks, both directions, fallback | `cosmic-text`, see the [research](stack-research.md) |
| `icu_segmenter` 2.4 | Unicode-3.0 | Where a character begins and ends. From the Unicode project. `parley` brings it with the same tables, so it adds nothing | `unicode-segmentation`, which would bring the tables a second time |
| `fontique` 0.14 | Apache-2.0 or MIT | Part of `parley`. Named only to load fontconfig late | |
| `vello_cpu` 0.5 | Apache-2.0 or MIT | Drawing | `tiny-skia`, 4 to 7 times slower with pictures in the research |
| `vello_gpu` 0.5 | Apache-2.0 or MIT | The GPU painter. Only with the feature `gpu`. From the same project as `vello_cpu`, with the same shapes | `vello`, which runs on compute shaders. It was not compared |
| `wgpu` 30 | MIT or Apache-2.0 | Vulkan without `unsafe`. Only with the feature `gpu`. Firefox uses it for WebGPU, and `vello_gpu` is built on it | `ash`, which is `unsafe` everywhere |
| `glifo` 0.6 | Apache-2.0 or MIT | Part of `vello_cpu`. Named only to make letters bolder | |
| `skrifa` 0.50 | MIT or Apache-2.0 | Reads fonts for the ones above. Named to find damaged glyphs, and in the core to find out how far glyphs reach | |
| `smithay-client-toolkit` 0.21 | MIT | Windows, monitors, shared memory and pointers with their shapes | Writing all of it on `wayland-client`. It brings the protocols of panels along, unused |
| `wayland-client` 0.31, `wayland-protocols` 0.32 | MIT | What the toolkit is made of. Named for fractional scale and for `SurfaceRole` | |
| `rustix` 1.1 | Apache-2.0 or MIT | `poll` and `eventfd` without `unsafe`. The toolkit uses it too | `calloop`, see above |
| `xkbcommon` 0.9 | MIT | What keys mean in every layout. Needs `libxkbcommon`, which every Wayland desktop has, and its development files to build | The keyboard of the toolkit. It repeats keys only with `calloop`, and uses an older version of the same crate |
| `accesskit` 0.25, `accesskit_unix` 0.24 | MIT or Apache-2.0 | Screen readers. Only with the feature `accessibility`. `egui` and Slint use them too. Brings `zbus` and `atspi` | Speaking AT-SPI ourselves, which is a large protocol with many details that only show up with real readers |
| `accesskit_consumer` 0.39 | MIT or Apache-2.0 | Only tests: what a reader knows after each change | |
| `wayland-server` 0.31 | MIT | Only tests: a compositor in the same process | A real one, which is slower and does nothing wrong |
| `png` 0.18 | MIT or Apache-2.0 | Emoji and PNG pictures | Already used by the painter |
| `resvg` 0.49 | Apache-2.0 or MIT | SVG, without its features for text and pictures. From Linebender, like `vello_cpu`. Brings `usvg`, `roxmltree` and `tiny-skia` (BSD-3-Clause) | Our own parser, see above |
| `jpeg-decoder` 0.3 | MIT or Apache-2.0 | JPEG at a reduced size. Its authors only fix it, and use `zune-jpeg` themselves | `zune-jpeg`, which always decodes the full size |

## Known gaps

- A program that ran for a long time holds two or three times as much memory as it uses. Three environment variables
  [prevent most of it](performance.md#hours-of-random-use).
- A popup or window that closes while it waits for its picture to be shown leaves less than 200 bytes behind, because
  `wayland-backend` forgets an object only after an answer. In a test, that was one of 20 popups.
- Nobody has listened to an app with Orca yet, only a script. There is a
  [list](desktop-checklist.md#the-notes-app-with-a-screen-reader) for it.
- Readers do not learn where single letters are, so a magnifier cannot follow the cursor in a text.
- Words begin after a space for them. A sentence in Chinese is one word.
- Nothing can be announced that is not in the window, and there are no headings.
- An element cannot say that it opens something, such as a menu.
- The GPU was tested on one computer, with AMD graphics. Not on Intel, and not on NVIDIA alone.
- On a real display at 120 Hz the GPU needs more power than the CPU, not less. The reason is not known.
- With graphics of AMD and NVIDIA, starting the GPU loads both drivers, unless the app is started with
  `VK_DRIVER_FILES`.
- After the GPU is gone, about 14 MiB more than before stay in the process, mostly for its driver. It
  does not grow.
- A window with emoji that are turned, or larger than 128 pixels, stays on the CPU.
- A length cannot move from or to `Length::Auto`, because nobody knows its pixels before the layout. It
  jumps. Shadows, alignment and everything else that `Animate` does not list jump too.
- Nothing tells the application that a motion is over.
- Windows and popups appear and close without a motion of their own. Their content can move.
- A motion that begins shows its first new pixel one frame after the change.
- Letters lose their hints while they are scaled or turned. They can move by a part of a pixel when that
  ends.
- An element that leaves keeps its place in its parent. If the parent gets smaller and clips, it is cut
  off.
- A shadow is most of the work for a small panel that slides, because it is computed again for each frame.
- Touch and gestures are missing.
- A field has one style and no spelling. Text in a label cannot be selected.
- Dragging always copies. Selected text that is dragged to another place in the same field is there twice.
- Nothing is shown beside the pointer during a drag. Only the target shows that it would take something.
- While something is dragged, nothing scrolls at the edge of an area.
- Only text and files can be exchanged, and no pictures from memory. Files from a sandbox such as Flatpak have
  paths that others cannot open, because the portal for that is not used.
- An empty line has the height of the main font. It grows when a letter of a higher font comes, such as Arabic.
- The field with the focus keeps some KB for each of its paragraphs, until the focus goes.
- A dead key shows nothing while it waits for its letter.
- A text that comes from another application is pasted where the cursor is when it arrives. Letters
  that were typed meanwhile are before it.
- In a field with one line, every letter paints the whole line again. With 1,000 letters that takes 2 ms, and
  with the most that a field takes 29 ms at 2 GHz, so about two frames. With many lines it is less than one.
- If the application changes what somebody typed, such as to capital letters, nothing can be undone.
- When the pointer selects beyond the side of a field, the line only moves on while the pointer moves.
- The memory of a password is not overwritten when its field goes.
- Wadi has no input methods yet. They were tested in Sway, with one that a script plays, and not
  with a person who writes Chinese.
- Two seats, for two people at one computer, work like one: they share the focus and the states. A
  paste comes from the clipboard of the seat that was used last.
- Only up and down can be scrolled, not to the side.
- In an area that is not a long list, content that gets higher above the view moves what is seen.
- Shift+Tab into a long list goes to the last row that exists, and not to the last item.
- A long list has one column. There are no tables, trees or grids.
- Only one row at a time can be chosen with the keys, and typing letters does not search.
- A scrollbar is always there if there is something to scroll. It does not fade away.
- Content goes on after the fingers only if the compositor says that it was a touchpad, and when they were
  lifted. Wadi in a window of another compositor does not. Its own touchpad was not tested.
- In an element that clips and does not scroll, Tab can still reach what is hidden, and then no ring shows.
- `Tree::set_outline` has straight sides only.
- Photos of phones can lie on their side, because the direction in EXIF is ignored. So are colour
  profiles.
- A picture file that is changed in place keeps its old pixels. A new name, or a new `Image::rgba`,
  shows the new ones.
- An application learns only from `Tree::image_status` that a picture has arrived or failed.
- One drive that does not answer blocks all pictures that come after it.
- Pixels that the application hands over itself are not part of the limit.
- An SVG with a pattern is refused, and text in an SVG is missing.
- Title bars, dialogs and edges were not tested on GNOME and KDE, only on Sway, River and Wadi. There is a
  [list](desktop-checklist.md) of what to try.
- The notes window takes 12.3 to 12.4 MiB, and its limit is 12. With a D-Bus session it was up to 12.9 in U14. The fonts
  that other programs have open [change that](performance.md#the-rules-of-fontconfig).
- The buttons of a title bar have English names, cannot be reached with Tab, and are always on the right side.
- A press on a title bar with a finger does nothing, like every touch.
- A program that was started with permission to come forward passes `XDG_ACTIVATION_TOKEN` on to the programs
  that it starts. They cannot use it, because it works once.
- The first picture of a window has scale 1. Compositors tell the scale only after it is shown.
- A new window size is drawn completely, and needs new memory for each step while it is dragged.
- `App::turn` can be called from a function of the application. A window whose elements are in use at
  that moment is not drawn until later.
- An element that moves far back in the order of drawing can take others along, which are then
  drawn too. That is never too little, but it can be more than needed.
- An area that touches a text draws all glyphs of that text, also those outside of the area. A
  long text with a small change around it costs as much as the whole text.
- Shadows are outside of a box, and each box has one. There is no shadow for a text.
- Menus show no shortcuts or marks for what is turned on. A letter does not jump to an entry, and
  a menu does not open while the button that opens it is held.
- A tooltip shows up only for the pointer, and not for the focus.
- A submenu is always on the right side first, also in Arabic.
- Some compositors do not move an open popup along when its window moves.
- Few compositors blur what is behind a window. The request is tested only against our own.
- Emoji that are stored as pictures are decoded whenever they are drawn, about 33 us each. The
  glyph renderer decodes these internally and does not use the image cache.
- A changed text always runs layout, also if the label keeps its size.
- A long text with a line limit is still shaped completely. 10,000 letters take 2 ms, and 1 ms
  more for each new width.
- A tab is shown as a single space, and pasted as one into a field. There are no tab stops.
- Labels of different sizes cannot stand on one common line. `Align` has no value for it.
- Thai and similar scripts wrap in the middle of words. The dictionaries of `parley` for them
  would add 3 MB to every program.
- All paragraphs of a label have the alignment and direction of the first one.
- In debug builds, `icu_provider` prints a warning when Chinese or Japanese text is shaped.
  This repository turns it off in `Cargo.toml`. Applications have to do the same.
- A font made on purpose to use much memory or time is not stopped.
- Overwriting a font file in place can end the program, because the file is mapped. See
  [why](#decisions-in-u15).
- Fonts that are installed while the program runs are not noticed.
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
- After a change, `bind_list` copies the items and compares all of them, also if one changed. With
  2000 numbers and one move this takes 0.24 ms at 2 GHz. `bind_long_list` copies only those that have a
  row, but goes through the others to find where they are now. A filter that leaves 50,000 of 100,000 takes 2 ms
  with its picture, at 4.1 GHz.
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
