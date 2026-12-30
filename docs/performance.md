# Performance

Measured on one machine: AMD Ryzen AI 9 HX 370, Rust 1.97.1 (1.101 since U12), on battery, power
profile "quiet" unless it says something else. Release build, one thread. Compare only numbers from
the same machine and setup.

## Every milestone

All of them on one day in U15, in turns, medians of three rounds. U01 to U04 had no window. The window is that of the
notes example, 2880x1800 at scale 1.6 in a hidden Sway without D-Bus. The times are for a page of 1440x900 with 100
elements, on one core at 2 GHz. Everything in power saver.

| | One text changes | Paint everything | PSS of the window | Private | Program, stripped |
| --- | --- | --- | --- | --- | --- |
| Limit | 200 us | | 12 MiB | | |
| U04 | 68.5 us | 2.42 ms | | | |
| U05 | 69.2 us | 2.40 ms | 9.4 MiB | 7.7 MiB | 4.97 MB |
| U06 | 68.6 us | 2.41 ms | 9.7 MiB | 8.0 MiB | 5.25 MB |
| U07 | 69.8 us | 2.37 ms | 9.8 MiB | 8.2 MiB | 5.43 MB |
| U08 | 72.1 us | 2.45 ms | **11.0 MiB** | 9.4 MiB | 6.76 MB |
| U09 | 73.0 us | 2.39 ms | 11.0 MiB | 9.4 MiB | 6.81 MB |
| U10 | 73.6 us | 2.37 ms | 11.1 MiB | 9.5 MiB | 6.90 MB |
| U11 | 74.8 us | 2.40 ms | **11.5 MiB** | 9.9 MiB | 7.25 MB |
| U12 | 75.5 us | 2.33 ms | 11.5 MiB | 9.9 MiB | 7.22 MB |
| U13 | 73.3 us | 2.22 ms | **10.5 MiB** | 9.0 MiB | 6.16 MB |
| `Ui` | 73.0 us | 2.21 ms | 10.5 MiB | 9.0 MiB | 6.22 MB |
| U13b | 72.5 us | 2.25 ms | 10.7 MiB | 9.1 MiB | 6.33 MB |
| U14 | 72.8 us | 2.25 ms | 10.7 MiB | 9.1 MiB | 6.36 MB |

At rest, none of them woke up in 3 s, and each had one thread.

- **One text is 4 us slower than in U04.** All of that is in the update of the tree, 38 to 44 us, while painting got
  faster. It grows with the number of elements: 5 us with 100 of them, 1.4 us with 12. Each element can
  have more than before, such as a picture, a motion or a place that scrolls, and the walk over the page asks for that.
- **U08 needs 1.2 MiB more.** The program grew by as much, mostly because of `resvg`.
- **U11 needs 0.4 MiB more,** and the program grew by as much: fields, the clipboard and input methods.
- **U13 needs 1.0 MiB less,** because most of the code is [built for size](#small-code) since then.
- **The limit of 12 MiB holds here, but not everywhere.** With a D-Bus session, the same window took 12.5 to 12.9 MiB in U13b
  and U14. Which font files other programs have open also counts, and that changes from hour to hour. Only
  numbers from the same table can be compared.

## Boxes

`taskset -c 0 cargo bench --bench boxes`, median of 7 rounds with 300 runs each. The picture
has 1440x899 pixels. Every box has round corners and a border, which is the slow case.

| Milestone | Boxes | Create | First layout | One colour | One size | Paint all | Tree | Painter | Process PSS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| U01 | 100 | 5.2 us | 41 us | 3.0 us | 7.0 us | 0.39 ms | 72 KiB | 0.36 MiB | 6.5 MiB |
| U01 | 2000 | 270 us | 814 us | 55 us | 71 us | 5.3 ms | 1.13 MiB | 4.8 MiB | 12.3 MiB |
| U02 | 100 | 4.5 us | 40 us | 3.0 us | 7.0 us | 0.40 ms | 74 KiB | 0.36 MiB | 7.3 MiB |
| U02 | 2000 | 286 us | 773 us | 54 us | 71 us | 5.3 ms | 1.17 MiB | 4.8 MiB | 13.1 MiB |

- **First layout**, **One colour** and **One size** end with the list of commands and include
  no painting. A colour runs no layout.
- **Process PSS** includes the picture itself, which takes 4.9 MiB. Private memory was 0.3 MiB
  less.
- The 7 rounds differed by less than 10% in U01. In U02 single rounds were up to 55% slower
  than the median, while the fastest ones agreed.
- The code for text costs a program without text 0.8 MiB.

What this says:

- For one changed colour, painting is about 99% of the time. Among 100 boxes that change takes
  0.39 ms. The limit is 0.2 ms, so it needs partial drawing (U04).
- With 2000 boxes the working memory of `vello_cpu` is about as large as the picture. It grows
  with what is drawn at once, so partial drawing should help here too. Not tested.

The review of U01 changed these numbers:

| Change | 100 boxes | 2000 boxes |
| --- | --- | --- |
| Opaque boxes are two plain shapes instead of a shape and a ring | Paint all 0.53 to 0.39 ms | 8.3 to 5.3 ms |
| Every child is compared with the one before it | One size 6.4 to 7.0 us | 59 to 71 us |

## Labels

`taskset -c 0 cargo bench --bench labels`, median of 3 rounds in U02, with the 763 fonts of
this computer. The picture has 1440x899 pixels. Every fourth label mixes Arabic, digits and
Chinese, and there are three sizes.

| | 1 label | 100 labels | 2000 labels |
| --- | --- | --- | --- |
| Create, shape and place all | 23 us | 1.3 ms | 27 ms |
| Paint for the first time | 0.53 ms | 3.9 ms | 56 ms |
| Paint again | 0.16 ms | 2.3 ms | 51 ms |
| Change one text, without painting | 13 us | 23 us | 262 us |
| Tree, for each label | 3.0 KB | 1.5 KB | 1.9 KB |
| Painter | 0.1 MiB | 1.0 MiB | 16.6 MiB |
| Process PSS | 11.2 MiB | 12.6 MiB | 33.5 MiB |
| Process private memory | 10.2 MiB | 11.2 MiB | 32.0 MiB |

| Once, or for each label | Time |
| --- | --- |
| First label of an application, with finding the fonts | 14.6 ms |
| First label that also has Arabic, Chinese and emoji | 2.0 ms more |
| A frame without text before that | 0.01 ms |
| Change a short text, with layout | 10 us |
| Change a text in four scripts, with layout | 25 us |
| Shape only, short and mixed | 5.6 and 15.5 us |

- Memory includes the picture with 4.9 MiB.
- The notes example at scale 1.6 needs 9.9 MiB PSS, of which 8.5 MiB are private. Its picture
  has 2 MiB. The limit is 12 MiB for a window, and there is no real window yet.
- "Shape only" was measured with `parley` alone. The research had 6 and 23 us.
- One changed label among 100 takes 23 us and then 2.3 ms to paint everything. The limit is
  0.2 ms, so this too needs U04.
- With 2000 labels the painter keeps 16.6 MiB. Only 0.15 MiB of that are glyphs. The rest is
  working memory of `vello_cpu`, as with boxes.

The review of U02 changed these frames. The tables above stayed the same.

| Frame | Before | After |
| --- | --- | --- |
| A text with 1040 different glyphs | 11.2 ms | 4.2 ms |
| 32 labels in 17 sizes | 0.49 ms | 0.30 ms |
| 25 labels with 2 emoji each, half see-through | 1.7 ms, but not faded | 2.4 ms |

## State

`taskset -c 0 cargo bench --bench state`, median of 3 rounds in U03. The processor was limited to
2 GHz on that day. Everything took about twice as long as in the tables above, also the code of
U02, so do not compare across them. Nothing here shapes or paints.

| Update the tree after one change | 100 labels | 2000 labels |
| --- | --- | --- |
| Direct handle, a text | 0.07 us | 0.07 us |
| Direct handle, a colour | 0.04 us | 0.04 us |
| Signal, a text | 0.21 us | 0.23 us |
| Signal, a colour | 0.18 us | 0.20 us |
| Signal through 2 derived values, a colour | 0.33 us | 0.33 us |
| Signal that all labels use | 18 us | 420 us |
| Move one row of a list | 12 us | 240 us |
| Nothing | 0.007 us | 0.007 us |

| Memory | With 2000 of each |
| --- | --- |
| A signal with a small value | 186 bytes |
| A binding, for an element that has no other | 187 bytes |
| An element without a binding or name | 603 bytes, 611 in U02 |

- The research had 0.11 to 0.16 us and about 170 bytes for a signal with its binding. Its
  prototype had no owners, errors or trace and could not remove anything. `floem_reactive` needed
  0.40 to 0.56 us and 750 to 810 bytes for the same.
- A change allocates once, for the new value.
- The notes example at scale 1.6 needs 9.7 MiB PSS, of which 8.5 MiB are private, as in U02.
- Bindings wait in an ordered map, so that one can leave when its element is removed. A heap was
  0.01 us faster for one change and 80 us for 2000, but kept entries of removed elements until
  the next update, which a hidden window may never have.

Measured in turns with U02 on the same day, medians of 3 rounds:

| | U02 | U03 |
| --- | --- | --- |
| One colour among 100 and 2000 boxes, commands | 6.2 and 113 us | 4.8 and 85 us |
| One size among 100 and 2000 boxes, with layout | 14.2 and 146 us | 13.3 and 121 us |
| First layout of 2000 boxes | 1.55 ms | 1.61 ms, within the noise |
| One text among 100 labels, commands | 47 us | 45 us |
| Paint 100 labels | 4.7 ms | 4.7 ms |

## Partial drawing

`taskset -c 0 cargo bench --bench windows`, median of 3 rounds in U04, with the processor limited
to 2 GHz and the profile "power-saver". Half of the elements are cards with round corners, the
other half are labels in them. The research table ran at full speed, about twice as fast.

| From the change to the pixels | Bar 2880x51, 12 elements | Window 1440x900, 74 | Window 1440x900, 100 | Window 2880x1800, 200 |
| --- | --- | --- | --- | --- |
| Paint everything | 0.24 ms | 2.0 ms | 2.4 ms | 7.2 ms |
| One text, all steps | 56 us | 65 us | **69 us** | 83 us |
| of that shaping, layout and commands | 26 us | 35 us | 38 us | 52 us |
| One colour, all steps | 31 us | 38 us | 41 us | 52 us |
| The first and the last text | 108 us | 118 us | 123 us | 139 us |
| Research: draw everything, and the change | 240 and 27 us | 1588 and 35 us | | 5449 and 57 us |

- The limit is 0.2 ms for one label among 100 elements. It takes 69 us, although the processor ran
  at half its speed. One changed label paints 980 of 1.3 million pixels.
- In the bench `labels` a changed text moves five others in its row, which are also Arabic and Chinese
  and up to 29 pixels high. Painting them takes 0.50 ms, and all 100 labels 5.1 ms. So the limit
  holds for a label that keeps its place, not for a whole row.
- One changed box among 100 takes 9 us and 11 us to paint, instead of 0.79 ms.
- An area costs about 3.5 us and 2 ns for each pixel. A text that it touches costs about 30 us more.

Measured in turns with U03 on the same day, medians of 3 rounds:

| | U03 | U04 |
| --- | --- | --- |
| One colour among 100 and 2000 boxes, commands | 4.8 and 83 us | 8.8 and 163 us |
| One size among 100 and 2000 boxes, with layout | 13 and 121 us | 18 and 203 us |
| First layout of 2000 boxes | 1.60 ms | 1.73 ms |
| One text among 100 and 2000 labels, commands | 45 and 415 us | 51 and 463 us |
| Paint 100 and 2000 boxes completely | 0.79 and 10.9 ms | 0.79 and 10.7 ms |
| Paint 100 labels completely | 4.7 ms | 5.1 ms |
| An element without a binding or name | 603 bytes | 643 bytes |
| Process PSS with 100 boxes | 7.4 MiB | 7.5 MiB |

- Comparing the commands costs about 0.04 us for each. It is what makes the areas small.
- A complete drawing of labels is 9% slower, because each text is cut at its bounds.
- Shadows and popups in U07 made one changed text up to 3% slower: 70 us instead of 68 us among 100
  elements, measured in turns on one day.

## Windows

`docs/prototypes/measure/session.sh 1.6 python3 docs/prototypes/measure/measure.py NAME COMMAND` in a
hidden Sway with 2880x1800 pixels at scale 1.6. 8 seconds to settle, then 10 seconds.

| U05 | Picture | PSS | Private | Context switches | Processor |
| --- | --- | --- | --- | --- | --- |
| `counter --still` | 512x320 | 3.5 MiB | 2.0 MiB | **0** | 0 |
| `counter`, one change each second | 512x320 | 3.4 MiB | 2.0 MiB | 2.1 per second | 0.34 ms per second |
| `counter --still`, as large as the screen | 2874x1755 | 12.9 MiB | 2.1 MiB | **0** | 0 |
| `counter`, as large as the screen | 2874x1755 | 12.9 MiB | 2.1 MiB | 2.4 per second | 0.46 ms per second |
| `notes`, with Arabic, Chinese and emoji | 896x576 | 9.9 MiB | 7.8 MiB | **0** | 0 |
| Research: bar with three labels and a clock | 2880x51 | 6.0 MiB | 5.5 MiB | 1.0 per second | not measured |

- The limit is 12 MiB for the window of the example at rest. It holds with 9.9 MiB. Without a window
  the example took 9.7 MiB.
- A picture is shared with the compositor, so half of it counts here. It takes 19 MiB for the whole
  screen, which no code of ours can change. That is why the large counter is above 12 MiB.
- A change is two wakeups and not one: the timer, and the answer of the compositor that the picture
  was shown and the memory is free. Without the answer a window cannot know that it is hidden. Both
  together take 0.34 ms of the processor.
- The program of the research bar was not kept. So it is not known why it needed more memory and
  only one wakeup.

## Input

The notes example in a hidden Sway, 1280x720 at scale 1, with the virtual pointer and keyboard of
`scripts/virtual-input.py`. Times are from the log of `WAYLAND_DEBUG=1`: from the line for the event
to the line for the commit of the new picture, 60 events each, in two runs. They include writing the
log, but not the way of the event to the process.

| U06 | Median | Worst |
| --- | --- | --- |
| Pointer onto another row, two rows look different | 0.59 ms | 0.81 ms |
| Press or release of a button | 0.41 ms | 1.46 ms |
| Tab, the ring moves | 0.57 ms | 1.35 ms |

- 3000 movements over a plain area, as fast as the compositor takes them, need 10 ms of the processor,
  so about 3 us each. None draws anything.
- With a pointer and a keyboard the window takes 9.8 MiB PSS at rest, 0.6 MiB more than without. Most
  of that is the keymap. It has 0 context switches in 8 seconds, also with the pointer over a row.
- Finding the element under the pointer happens at most once for each picture. It takes about 50 ns
  for each element of the window: 10 us with 200 of them, and 0.22 ms with 4000.

## Popups

The menu of the notes example in the same kind of session, but on mains power, with the profile
"power-saver". 40 events each.

| U07 | Median | Worst |
| --- | --- | --- |
| Release of the button until the first picture of the menu | 1.44 ms | 2.34 ms |
| An arrow key, two entries look different | 0.32 ms | 0.58 ms |

- Opening includes a question to the compositor, which says where the menu goes before it is drawn.
- Opening and closing 200 menus takes 230 ms of the processor, so 1.2 ms each.
- The window takes 9.9 MiB PSS before, with an open menu, and after 200 of them. It has 0 context
  switches in 6 seconds in each of these states.
- 1000 popups of one label, every second one without a picture, take 80 to 100 ms on three compositors.

## Counters

These decide pass or fail in the tests.

| Change | Layouts | Frames | Shaped | Allocations in the core |
| --- | --- | --- | --- | --- |
| Nothing, or the same value again | 0 | 0 | 0 | 0 |
| Colour of an element outside of the window | 0 | 0 | 0 | not measured |
| Colour, of 100 labels or 100 boxes | 0 | 1 | 0 | 0, with 100 boxes and a label |
| Text or font size of one label among 100 | 1 | 1 | 1 | not measured |
| Size of the window, if no line changes | 1 | 1 | 0 | not measured |
| Scale of a window with 100 labels | 1 | 1 | 100 | not measured |

| Change in a window with 102 elements | Elements laid out | Pixels painted |
| --- | --- | --- |
| Text of one label | at most 4 | less than 70x20 of 800x1200 |
| Colour of one label | 0 | less than 70x20 |
| Height of one row among 50 | at most 10 | only from that row down |
| An element outside of a clip, or in a group with opacity 0 | not tested | 0, and no frame |

| In a window | Pictures | Pixels painted | Requests to the compositor |
| --- | --- | --- | --- |
| At rest, or the same value again | 0 | 0 | 0 |
| One number, set twice | 1 | less than a fifth of 150x100 | 1 commit |
| 100 changes while hidden | 0 | 0 | 0 |
| The same size again | 0 | 0 | 1 commit |

| Input | Frames | Bindings run | Layouts | Pixels painted |
| --- | --- | --- | --- | --- |
| 1000 movements over something that does not react | 0 | 0 | 0 | 0 |
| 1000 movements over a box that changes its colour | 1 | 1 | 0 | the box |
| The ring appears | 1 | not tested | 0 | the box with its ring |

| Motion | Layouts | Frames | Pixels painted |
| --- | --- | --- | --- |
| A box of 20x20 that slides by 5 pixels in each frame | 0 | 1 for each new place | 25x20 for each |
| A size that grows in 20 frames, above another box | 20 | 20 | not tested |
| A row that glides after one before it was removed | 1 | 1 for each new place | not tested |
| Text that is scaled 100 times | 0 | 100 | not tested, but it shapes nothing and makes no new letters |
| After the last picture | 0 | 0 | 0, and 1 wakeup for the answer of the compositor |
| In a hidden window | 0 | 0 | 0, and no wakeup |

| Popups | Left behind |
| --- | --- |
| 1000 popups, closed in four ways, also before their first picture | no element, function, timer or wakeup |
| 300 menus with a submenu, closed in three ways | the same |

| Change | Bindings run | Elements marked | Shaped |
| --- | --- | --- | --- |
| A signal that one label of 2000 uses | 1 | 1 | 1 |
| A signal that is set to the same value | 0 | 0 | 0 |
| A list of 4 notes: one new, one removed, one new text, two moved | 3 | not tested | not tested |

`vello_cpu` allocates 4 times for each frame, with 100 boxes as well as with 2000.

## Images and icons

A picture that arrives costs one frame and no layout. The same picture somewhere else costs neither
loading nor memory. Of 61 faults that were put into the code on purpose, the tests notice 60. The last
one only makes the library look at an unchanged outline again.

### Loading a grid

200 different JPEG files of 3840x2160 pixels, shown as 20 by 10 pictures of 64x36 that are all visible,
while the pointer moves:

| | |
| --- | --- |
| All pictures loaded | 4.2 s, by one thread |
| Input until the new picture, while loading | 0.17 ms, 0.35 ms at worst |
| Room for the pictures | 1,843,200 bytes, exactly the limit |
| Ten seconds after | no thread, no frame, no layout |

| Whole process | PSS | Private |
| --- | --- | --- |
| Before loading | 4.9 MiB | 4.8 MiB |
| Largest while loading | 8.1 MiB | 8.1 MiB |
| Ten seconds after | 8.2 MiB | 8.2 MiB |

One of these pictures has 33 MB when it is decoded completely. The memory is looked at every 16 ms, so a
shorter peak can be missed. To repeat it with ImageMagick:

```sh
export WADI_UI_PICTURES=$(mktemp -d)
for i in $(seq 0 199); do
    magick -size 3840x2160 "gradient:rgb($i,42,80)-rgb(65,$((255-i)),210)" \
        -strip -quality 90 "$WADI_UI_PICTURES/$i.jpg"
done
cargo bench --bench images
```

### Files that are damaged or made to do harm

| | Files | Panics | Slowest |
| --- | --- | --- | --- |
| Damaged PNG and JPEG | 14.9 million | 0 | 84 ms |
| Damaged SVG, from real icons | 3 million | 0 | 1.7 s |

The largest amount of work that an SVG may ask for takes about 3 seconds at 1000x1000 pixels. It
happens on the thread for pictures.

### SVG icons

All 16,809 SVG files of the icon themes on this machine, each on one of 12 threads:

| Size | Median | 99 % are below | Slowest |
| --- | --- | --- | --- |
| 48x48 | 0.1 ms | 1.4 ms | 24 ms |
| 1000x1000, every 12th file | 1.6 ms | 47 ms | 0.9 s |

### The notes example

It has icons on a button and in its menus now. In the hidden session from above at scale 1.6, floating at
896x576. Medians of six runs, each with its own copy of the program:

| Notes | Program | PSS | Private | Written by the program | Context switches |
| --- | --- | --- | --- | --- | --- |
| U07 | 5.2 MiB | 9.4 MiB | 7.8 MiB | 3.2 MiB | 0 |
| U08 | 6.4 MiB | 10.5 MiB | 8.9 MiB | 3.3 MiB | 0 |
| U08, on the day of U09 | 6.4 MiB | 12.1 MiB | 10.2 MiB | 2.85 MiB | 0 |
| U09 | 6.5 MiB | 12.1 MiB | 10.2 MiB | 2.86 MiB | 0 |

- U09 needs no more than U08, measured in turns. Both were 1.6 MiB above the older number, and so 0.1 MiB
  above the limit of 12. Up to 1.9 MiB are pages of font files, mostly the Chinese one. The system counts a part
  of them for each program that has them open, and on that day probably fewer others had. In two
  single runs they took 1.2 and 1.9 MiB, and the totals were 11.2 and 11.9.
- The 1.1 MiB that U08 needs more than U07 are parts of the program file, most of them `resvg`. The system
  can drop these at any time.
- One of the six runs of U08 had 12.6 MiB. The 2.2 MiB more were neither written by the program nor part
  of its file. Probably they are fonts that no other program had open at that moment.
- One changed label among 74 elements takes 68 us and took 67 before. A changed colour takes 41 and
  took 39. The limit is 200.

## Motion

`taskset -c 0 cargo bench --bench motion`: the processor time for each frame of a panel that moves, from the
time of the frame to its pixels. The screen has 2880x1800 pixels at scale 1.6, so the panels have
672x192 and 1440x960. The processor was limited to 2 GHz. At 60 Hz there are 16.7 ms for each frame.

| Median, and 99 % are below | 420x120, 3 labels | 900x600, 20 labels |
| --- | --- | --- |
| Slides | 2.4 and 2.4 ms | 7.8 and 8.2 ms |
| Fades, as a whole | 2.6 and 2.6 ms | 9.0 and 9.4 ms |
| Changes its colour | 0.5 and 0.5 ms | 3.3 and 3.4 ms |
| Is scaled | 2.1 and 2.6 ms | 7.0 and 8.4 ms |
| Grows, with a layout for each frame | 2.2 and 2.5 ms | 5.6 and 5.9 ms |

- The core needs 2 to 19 us of that. The rest is painting.
- Both panels have a soft shadow. A change of the colour draws all pixels of the panel but not its shadow. So
  for the small panel the shadow is most of the time.

The same panels slide for one second in hidden sessions, `scripts/test-sessions.sh` and the test
`a_panel_slides_at_the_rate_of_the_monitor`:

| Compositor | Window | Panel | Pictures | Longest time between two | Processor for each |
| --- | --- | --- | --- | --- | --- |
| Sway, scale 1.6 | 2880x1800 | 420x120 | 61 in 983 ms | 17.8 ms | 2.0 ms |
| | | 900x600 | 62 in 998 ms | 17.9 ms | 6.7 ms |
| River with Wadi | 764 wide | 420x120 | 62 in 997 ms | 17.3 ms | 1.1 ms |
| | | 900x600 | 62 in 986 ms | 17.2 ms | 2.0 ms |
| Wadi | 1200x660 | 420x120 | 64 in 997 ms | 17.3 ms | 1.1 ms |
| | | 900x600 | 64 in 1000 ms | 17.1 ms | 3.6 ms |

- **No frame was missed.** A missed one would make a pause of about 32 ms. These hidden monitors have a picture
  every 16 ms, a little more often than 60 times in a second.
- No real monitor was used, and none with 120 Hz. There the large panel would have 8.3 ms, which is not enough
  at 2 GHz if it also fades.

Measured in turns with U08 on the same day, medians of 3 rounds:

| | U08 | U09 |
| --- | --- | --- |
| One text among 100 elements, all steps | 72.0 us | 73.6 us |
| One colour among 100 elements, all steps | 44.3 us | 44.8 us |
| One colour among 100 and 2000 boxes, commands | 12.6 and 234 us | 13.9 and 260 us |
| One size among 2000 boxes, with layout | 269 us | 293 us |
| Paint everything, 1440x900 with 100 elements | 2.43 ms | 2.38 ms |
| An element without a binding or name, of 2000 | 684 bytes | 709 bytes |

- An element that stands still costs 12 ns more for each frame that makes commands, and 25 bytes: its style has three
  more properties, and its command has room for a transform.
- 37 faults were put into the motion code on purpose. The tests noticed 30, and with better tests all of
  them.

## Scrolling

`taskset -c 0 cargo bench --bench scroll`: the processor time for each frame of a list that fills
900x600 at scale 1.6, so 1440x960 pixels, with a label in each row and a second one in every
seventh. The processor ran at 4.1 GHz this time and not at 2, so these times are about half of those
above. At 60 Hz there are 16.7 ms for each frame.

| 100,000 rows, for each frame | Median | 99 % are below | Of that without the painter |
| --- | --- | --- | --- |
| 4 pixels further | 0.91 ms | 0.97 ms | 0.01 ms |
| 20 pixels further | 0.92 ms | 0.99 ms | 0.04 ms |
| 100 pixels further | 1.04 ms | 1.15 ms | 0.09 ms |
| A page further, all rows are new | 1.27 ms | 1.40 ms | 0.37 ms |
| Anywhere, as with a scrollbar | 1.47 ms | 1.66 ms | 0.50 ms |
| A filter that takes away or brings back every second row | 2.04 ms | 2.10 ms | 1.06 ms |

- Opening the list takes 1.9 ms with 100,000 rows and 2.6 with 100. The second one runs first and
  finds the letters. Both have 54 elements.
- Almost all of it is painting. To move the old pixels and draw only the new strip takes 0.11 ms for
  4 pixels and 0.32 for 100, but gives other pixels. See the [roadmap](roadmap.md#decisions-in-u10).

The example `list` in a hidden session of Sway, 2880x1800 at scale 1.6:

| | At rest, 8 s | 80 events of a touchpad per second, 6 s | 11 s after the last event, 3 s |
| --- | --- | --- | --- |
| Processor time | 0 ms | 1040 ms, 17 % of one core | 0 ms |
| Wakeups | 0 | 173 per second | 0 |
| PSS | 10.1 MiB | 10.7 MiB | 10.7 MiB |

Power of the whole processor with its graphics, from the sensor of the graphics driver, mean of 4
turns of 4 s each:

| | |
| --- | --- |
| The list at rest | 3.17 W |
| The same events beside the list, so that nothing scrolls | 3.20 W |
| The list scrolls | 3.27 W |

- Between the turns of one kind the values differ by at most 0.04 W. The compositor and Python,
  which makes the events, are part of it. The screen is not.
- Scrolling 3000 rows to the end and back twice leaves less than 4 KiB more memory. A test decides
  this.

Measured in turns with U09, medians of 3 rounds, and of 4 for the memory:

| | U09 | U10 |
| --- | --- | --- |
| One text among 100 elements, all steps | 35.7 us | 36.6 us |
| One colour among 100 elements, all steps | 22.0 us | 22.3 us |
| Paint everything, 1440x900 with 100 elements | 1.18 ms | 1.19 ms |
| Memory for each binding | 251 bytes | 259 bytes |
| The stripped notes example | 6.50 MiB | 6.59 MiB |
| PSS of its window | 12.04 MiB | 12.19 MiB |
| Private memory of it | 9.50 MiB | 9.65 MiB |

- The window of the notes example is above the limit of 12 MiB, and U10 adds 0.15 MiB to that. Up to
  1.9 MiB of it are pages of font files, as in U09.
- Everything costs 1 to 4 % more, because each element is asked whether it scrolls.
- After the review, in turns with the state before it, scrolling takes the same time. The processor ran at
  2 GHz then, so each frame took twice as long as in the table: 1.9 ms for 4 pixels, 3.0 ms anywhere.
  The notes window took 12.15 MiB, and 11.99 with U09.
- About 70 faults were put into the scrolling code on purpose. The tests missed 23 at first. Four of
  these were in code that changed nothing, which is gone. Better tests notice the other 19.

## Typing

`taskset -c 0 cargo bench --bench typing`: from the moment at which a key can be read until the new picture is
on its way to the compositor. The window has 2880x1800 pixels at scale 1.6 and 100 other labels, and
the field is 400 wide. Two rounds with 300 letters each, with the processor limited to 2 GHz.

| Text in the field | Median | 10 to 90 % | Pixels drawn |
| --- | --- | --- | --- |
| Empty | 0.16 ms | 0.15 to 0.17 ms | 312 |
| 20 Latin letters | 0.23 ms | 0.23 to 0.24 ms | 5,250 |
| 20 Arabic letters | 0.29 ms | 0.28 to 0.30 ms | 3,792 |
| 20 Chinese letters | 0.33 ms | 0.32 to 0.33 ms | 10,725 |
| 1,000 letters | 2.1 ms | 2.1 ms | 12,228 |
| 16 KiB, the most that a field takes | 29 ms | 28 to 29 ms | 12,228 |

- Each letter shapes one line, lays out nothing, and draws only a part of the field. Tests decide
  this.
- The compositor is not part of it, and neither is the time until the monitor shows the picture.
- In long lines, shaping is a small part of it. `parley` alone takes 0.22 ms for 1,000 letters and
  about 3.6 ms for 16 KiB. Nobody looked closer at the rest yet. The painter goes through all
  letters of a text, also if few of them can be seen.

Since U13b a field can have many lines. The same benchmark with 400 pixels of width in an area that scrolls,
in the profile "power saver", which is why the first three rows are slower than above:

| Text in the field | All lines are one command | Each line is one | Pixels drawn |
| --- | --- | --- | --- |
| One line with 20 Latin letters | 0.25 ms | 0.25 ms | 5,250 |
| One line with 1,000 letters | 2.4 ms | 2.4 ms | 12,228 |
| One line with 16 KiB | 34 ms | 33 ms | 12,228 |
| 1,000 letters in 6 paragraphs | 2.9 ms | 0.39 ms | 9,840, before 255,152 |
| 16 KiB in 101 paragraphs | 16 ms | 0.81 ms | 9,840, before 564,176 |
| 16 KiB in one paragraph | 20 ms | 5.6 ms | 9,840, before 564,176 |

- A letter shapes its paragraph and draws its line. Lines that are scrolled out of sight are no commands.
- Fields with one line are as fast as before U13b.

The notes example in a hidden session of Sway after one letter, second by second:

| | Seconds 1 to 5 | Seconds 6 to 17 |
| --- | --- | --- |
| Wakeups per second | 4 or 5 | 0 |

- The cursor changes twice per second, and each change is one wakeup for the time and one for the
  answer of the compositor.

Measured in turns with U10, medians of 4 rounds:

| | U10 | U11 |
| --- | --- | --- |
| The stripped notes example | 6.58 MiB | 6.91 MiB |
| PSS of its window | 11.7 MiB | 12.04 MiB |
| Private memory of it | 9.6 MiB | 10.0 MiB |

And the benchmarks of before, medians of 3 rounds in turns:

| | U10 | U11 |
| --- | --- | --- |
| One changed text among 100 elements | 74.3 us | 75.2 us |
| One changed colour among them | 45.3 us | 46.5 us |
| Everything in that window | 2.36 ms | 2.40 ms |
| Shape a short text | 21.4 us | 21.9 us |

- One changed text is still well below its limit of 200 us.
- The program grew by 0.33 MiB, for fields, clipboards and input methods, and the memory by the
  same. The limit is 12 MiB, so this is slightly over it. The day decides on which side the window
  is, because of the font files, see above.
- One of the four rounds of U11 had only 9.9 MiB.
- 61 faults were put into the code for fields on purpose. The tests missed 20 at first. One of these
  was in code that did nothing, which is gone, and one only copies a text more often. Better tests
  notice the other 18.

## The GPU

Fifteen slanted pictures that slide without a break, in a window of the real library. A hidden Sway
with 2880x1800 at 60 Hz, on battery, power profile "performance", median of 4 interleaved rounds. An
idle computer took 3.67 W. Below 0.2 W counts as no difference, and the idle rounds alone differed by
0.4 W.

| Window | Moving area | CPU | GPU |
| --- | --- | --- | --- |
| 900x600 | 900x600 | +0.19 W, 436 ms of the processor per second | +0.05 W, 113 ms |
| 2880x1800 | 900x600 | +0.35 W, 445 ms | +0.09 W, 130 ms |
| 2880x800 | 2880x800 | +1.14 W, 961 ms, only 36 pictures per second | +0.41 W, 197 ms, 60 pictures per second |

A panel with 26 lines of text that slides at 2880x800, as text and as one picture of it:

| | CPU | GPU |
| --- | --- | --- |
| Text | none, 269 ms | +0.20 W, 244 ms |
| Picture | +0.29 W, 434 ms | +0.14 W, 140 ms |

So text stays text, and stays on the CPU.

At 900x600 in a window of that size, the difference of 0.14 W is too small to count. The experiment before
this one, with a program of its own, saw 0.43 W there, see [roadmap.md](roadmap.md). What both agree on is
the time of the processor, which falls to less than a third, and that 2880x800 needs the GPU to be smooth.

### On a real display at 120 Hz

The same pictures in a window that fills the display of the computer, 2880x1800 with Hyprland, median of
3 interleaved rounds. The power is compared with the same picture at rest. Up to 0.4 W are noise here.

| Moving area | Painter | Power | Pictures per second | Processor per second |
| --- | --- | --- | --- | --- |
| 900x600 | CPU | +0.17 W (-0.18 to +0.20) | 119 | 832 ms |
| | GPU | +0.59 W (+0.06 to +0.81) | 119, once 83 | 126 ms |
| 2880x800 | CPU | +0.23 W (+0.15 to +0.32) | 36 | 947 ms |
| | GPU | +1.03 W (+1.01 to +1.24) | 120 | 250 ms |
| A panel with text, 2880x800 | CPU | none | 120 | 580 ms |

**Here the GPU saves no power.** At 900x600 it needed 0.2 to 0.6 W more than the CPU in all three rounds,
and at 2880x800 0.7 to 1.0 W more, for three times as many pictures. That is the opposite of the hidden
sessions at 60 Hz. Whether it comes from the 120 Hz or from the real display is not known. What stays true
is that the CPU cannot do it: 7.0 of the 8.3 ms of a frame are gone at 900x600.

| Starting and ending, 201 times in one process | First | Last |
| --- | --- | --- |
| Memory of the GPU while it runs, at 900x600 | 21.9 MiB | 21.9 MiB |
| Memory of the process while it runs (PSS) | 21.8 MiB | 22.4 MiB |
| The same after it is gone, 1.9 MiB before the first time | 16.1 MiB | 16.4 MiB |
| Threads and files, compared with before | +2 and +1, then none | the same |

What the feature costs an application that never moves a large picture, medians of 4 runs in turns:

| Notes example | U11 | U12 | U12 with `gpu` |
| --- | --- | --- | --- |
| Program, stripped | 6.88 MiB | 6.89 MiB | 11.64 MiB |
| PSS of its window | 12.87 MiB | 12.82 MiB | 13.79 MiB |
| Crates of others | 116 | 116 | 153 |

- All three are above the limit of 12 MiB on this day, U11 too. It took 12.04 MiB when it was finished.
- With the power profile "performance", one changed text among 100 elements took 75.3 us, and 74.6 us in
  U11. Drawing all of that window took 2.33 ms and 2.32 ms.
- In hidden sessions of Sway, River and Wadi no picture was missed when the GPU took over. The longest
  pause between two pictures was 19.4 ms.

## Small code

U13 looked for the memory of the notes window, because it was above its limit of 12 MiB. Of 13.8 MiB in a
hidden Sway at scale 1.6:

| What | PSS |
| --- | --- |
| The code of the program | 6.3 MiB |
| Memory that it asked for. A third is ours, and most of the rest belongs to `fontconfig` | 2.8 MiB |
| The Chinese font, and 0.4 MiB of the Arabic one and the emoji | 2.2 MiB |
| Its picture, shared with the compositor | 1.0 MiB |
| The code and the data of the libraries of the system | 1.4 MiB |

So the code is what we can change. The same example, in turns, with the power profile "power saver":

| Built for | Program | PSS | Private | Painting 100 boxes | One text among 100 |
| --- | --- | --- | --- | --- | --- |
| Speed, as before | 6.89 MiB | 13.4 MiB | 11.9 MiB | 239 us | 28.0 us |
| Size, except for painting and layout | 5.94 MiB | 12.5 MiB | 10.9 MiB | 229 us | 28.5 us |
| The same, and `wadi-ui` for size too | 5.75 MiB | 0.2 MiB less | 0.2 MiB less | 322 us | 28.2 us |
| Size, everything | 5.09 MiB | 12.0 MiB | 10.2 MiB | not measured | not measured |

- **`Cargo.toml` has the second row.** It costs nothing: painting is even a little faster, because the whole
  program is optimised at once. That makes a release build slower, 64 seconds instead of 30.
- In the third row the painter is slower by a third, because its last form is made in `wadi-ui`.
- An application has to copy these settings into its own `Cargo.toml`. Cargo does not take them from a library.
- **The total still changes from hour to hour.** The same program took 13.4 and 14.1 MiB within an hour, with the
  same private memory. The difference are fonts and libraries, which the system counts less if other programs
  use them too. So compare only numbers that were measured in turns, and the private memory.

## Compared with GTK4

The notes example of U13 and a window with the same parts in C with GTK 4.24.2: a list with three notes, a search
field, a text, a slider, a switch and two buttons. Hidden Sway at scale 1.6, power profile "power saver", medians
of 3 rounds in turns. The time runs from the start of the program until the compositor shows its window.

| | wadi-ui | GTK4 | GTK4, `GSK_RENDERER=cairo` |
| --- | --- | --- | --- |
| Window is there after | 47 ms | 410 ms | 133 ms |
| Processor for that | 40 ms | 280 ms | 140 ms |
| PSS | 13.2 MiB | 60.5 MiB | 33.5 MiB |
| Private | 11.1 MiB | 46.0 MiB | 26.4 MiB |
| Threads | 1 | 11 to 13 | 6 to 8 |
| Context switches in 3 quiet seconds | 0 | 0 | 0 |

- GTK does much more, such as links to screen readers, themes and touch. This only says what an application
  pays that needs none of it.
- **The notes window is still above its limit of 12 MiB PSS.** On the same day, the example of U12 took 14.1. What
  is left are 5 MiB of code, 2.2 MiB of the Chinese font, 1 MiB for the picture, and memory of `fontconfig`.
- The title bar, the dialog and the light and dark look add nothing that can be measured.

## The notes example with text and files

The example of U13b lets people write several lines and drop files. In turns with the one before, three rounds in
a hidden Sway at scale 1.6, power saver:

| | Before | U13b |
| --- | --- | --- |
| Until the window is shown | 46 to 58 ms | 46 to 48 ms |
| PSS | 12.6 to 12.7 MiB | 12.9 MiB |
| Private memory | 10.0 to 10.1 MiB | 10.2 MiB |
| Wakeups in 3 s at rest | 0 | 0 |
| The stripped program | 6.22 MB | 6.33 MB |

- The limit is 12 MiB, so this is still over it.
- 17 faults were put into the code for dragging and for many lines on purpose. The tests missed 4 at first. Two
  of these were in code that did nothing, which is gone, and better tests notice the other two.

## Screen readers

The notes example with and without the feature `accessibility`, in turns, three rounds in a hidden Sway at scale
1.6 with a D-Bus session. The accessibility service runs, and nobody listens. Power saver:

| Nobody listens | Without | With the feature |
| --- | --- | --- |
| Until the window is shown, without the first start of all | 67 to 68 ms | 67 to 83 ms |
| PSS | 12.5 to 12.6 MiB | 13.1 to 13.2 MiB |
| Private memory | 10.0 to 10.1 MiB | 10.6 to 10.8 MiB |
| Threads | 1 | 1 |
| Wakeups in 3 s at rest | 0 | 0 |
| The stripped program | 6.36 MB | 8.36 MB |

`scripts/test-readers.sh` has a reader come, use the app and go, at scale 1:

| | Threads | Private memory | Wakeups at rest |
| --- | --- | --- | --- |
| Before | 1 | 11.5 MiB | 0 |
| While a reader listens | 4 | 13.6 MiB | 0 in our thread |
| After it has gone | 3 | 18.7 MiB, after menus, a dialog and bold text | 0 in 10 s |

- 40 more readers that come and go leave memory, threads and files as they were.
- The threads and the connection of `accesskit_unix` stay until the program ends, but they sleep.
- 20 faults were put into the code on purpose. The tests missed 5. Two of these were in code that did nothing,
  which is gone, and one led to a real fault. Better tests notice the others.

## Building with Ui

`Ui` calls the functions of the tree one after the other, so it can cost something only while an interface is
built. `taskset -c 0 cargo bench --bench build`, median of 300 runs in turns, in the power profile "power
saver". A row has three elements, eleven values, a click and one or three bindings.

| 200 rows | By hand | With `Ui` |
| --- | --- | --- |
| Build, with a fixed look | 0.31 ms | 0.41 ms |
| Build, with a look that can change | 0.42 ms | 0.55 ms |
| Until the first picture is there | 13.0 ms | 13.1 ms |
| Allocations, with a fixed look | 2615 | 2615 |

- It costs 0.5 us for a row, or 1% of the first picture. Each value is set and checked on its own, and by
  hand they are set together. Collecting them first took as long.
- Rows of a long list are built while it scrolls. One more is 0.5 us of a frame that takes 2 to 3 ms.
- The same notes example took 46 ms to its first picture and 13.1 to 13.2 MiB PSS both ways, in three rounds.
  Its program grew from 6.16 to 6.22 MB.

One property is now set without a copy of the whole style. That helps every binding (`--bench state`, two
rounds each):

| | U13 | Now |
| --- | --- | --- |
| A colour, by its handle | 0.061 us | 0.039 us |
| A colour, by a signal | 0.25 us | 0.23 us |
| A colour, through 2 derived values | 0.42 us | 0.38 us |
| A text | the same | the same |

## Hours of random use

`scripts/soak.sh` uses everything at random in one program, in rounds, see [the roadmap](roadmap.md#decisions-in-u15).
After each round everything closes, and the program rests.

**What stays in use are caches.** After four rounds of 90 s, the program has 13 to 14 MiB in use while
everything is closed. 8 MiB of that are the limit for pictures that the test sets. With a limit of 1 MiB, 4 to 7 MiB
are in use. The rest are tables of fonts, shapes of letters, and lists that keep their largest size.
2,200 windows that open and close leave nothing behind, and neither do pages without a window. A recording of all
memory that stayed over 15 rounds showed these caches, a very small [leak](roadmap.md#known-gaps) with popups, and one
that is fixed: 358 bytes for each thing that somebody copied or dragged, because the toolkit keeps an offer inside of
its own data. Our windows now take offers without it, and `--test dragging` counts that nothing stays.

**Over eight hours it stays level.** 260 rounds without the GPU, each with 90 s of use: after 30 rounds 14.2 MiB were in
use, after 180 rounds 14.9 MiB, and as much in the end. In every rest there were 4 threads, 14 files and no wakeup.

**With the GPU too.** One hour, 33 rounds: 12.6 MiB in use at first and 12.8 MiB in the end, 4 threads, 14 files and no
wakeup.

**The system's allocator keeps much more than that.** The same program with the same seeds, ten rounds of 30 s, power
saver:

| Environment | In use | Private memory of the process |
| --- | --- | --- |
| As it is | 7.7 MiB | 31 MiB |
| `MALLOC_MMAP_THRESHOLD_=131072 MALLOC_TRIM_THRESHOLD_=131072` | 7.6 MiB | 18 MiB |
| `MALLOC_MMAP_THRESHOLD_=65536 MALLOC_TRIM_THRESHOLD_=65536 MALLOC_ARENA_MAX=1` | 7.6 MiB | 13.5 MiB |

Without these, the allocator of glibc raises its limits when a large picture is given back, and takes the next ones
from memory that it cannot return. The library cannot set this, because that needs `unsafe`. A program that runs for days,
such as a shell, should be started with them. What they cost in time was not measured.

**No other safe way was as good.** All of it in a hidden Sway, power saver, private memory:

| | glibc | `jemalloc` 0.6 | `dlmalloc` 0.2 | `mimalloc` 0.1 |
| --- | --- | --- | --- | --- |
| The notes window, without code and fonts | 3.4 MiB | 4.3 MiB | 3.6 MiB | 15.8 MiB |
| 30 large pictures in turn, then none | 5.4 MiB | 13.4 MiB | 34 to 42 MiB | 53 to 63 MiB |

- With the first line of variables, 1.1 MiB is left after the 30 pictures.
- An application can choose an allocator in one safe line. In random use, `jemalloc` took 13 MiB where glibc took 16, in
  one run. That is not enough to recommend it.
- Giving back what the painter and the text layout keep does not help, because glibc cannot return memory
  from the middle. `malloc_trim` can, but it needs `unsafe`.
- glibc does not raise its limits for blocks above 32 MiB. Reserving that much for each picture changed nothing for the
  better, because the decoders have large blocks of their own.

## The rules of fontconfig

fontconfig keeps its rules in 23,000 small pieces, 0.9 MiB together. They are only needed to look for a font. Now they go
after each picture for which somebody looked for one, and what is drawn next uses their place.

The notes example before and after, in turns, three rounds in a hidden Sway at scale 1.6, power saver. With a D-Bus session
it is the same:

| | Before | Now |
| --- | --- | --- |
| Until the window is shown, without the first start of all | 45 to 55 ms | 45 to 86 ms, 48 in the middle |
| PSS. The limit is 12 MiB | 12.3 to 12.4 MiB | 11.6 to 11.7 MiB |
| Private memory | 10.9 to 11.1 MiB | 10.3 to 10.4 MiB |
| Wakeups in 3 s at rest | 0 | 0 |
| The stripped program | 6.35 MB | 6.35 MB |

- One hour earlier it was 10.4 and 9.7 MiB. The fonts that other programs have open make that difference, and the change
  saves 0.7 MiB either way.

- Looking for another font reads the rules again, which takes 3.3 to 3.6 ms. That happens once for each script
  and each family.
- In random use with three seeds, nine rounds of 15 s, 16.6 to 21.0 MiB were left instead of 17.3 to 30.5. In most
  rounds the difference was 0.1 to 1 MiB.
- One hour of random use passed: 33 rounds, 12.9 MiB in use at first and 13.7 MiB in the end, 4 threads, 14 files and no
  wakeup. The eight hours without this change went from 12.7 to 14.2 MiB in as many rounds, and stayed level then.
- One changed text takes 27.7 to 27.9 us instead of 27.5 to 27.7.
- `--test system_fonts` counts how often files are read: 174 times for a new script, and 4 times for a known one.
