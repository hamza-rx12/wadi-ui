# What somebody has to try

## A window on GNOME and KDE

The tests know Sway, River and Wadi. GNOME and KDE need somebody who looks. It takes five minutes for each, for
example in a virtual machine with Wayland. Start `cargo run --release --example notes` there.

| Do this | Expect this |
| --- | --- |
| Look at the window | On GNOME it has round corners, a shadow, and a bar with "Notes" and three buttons that we drew. On KDE the bar is that of KDE, and there is only one |
| Drag the bar, then click a note | The window follows without a jump. Afterwards the click works at once |
| Drag every side and every corner, from just outside of the window | The pointer shows the direction, and the side follows |
| Click the bar twice | The window fills the screen, without round corners and shadow. Twice again brings it back |
| Drag the window to the left side of the screen | It fills that half, without a gap around it |
| Right click on the bar | The menu of the desktop, at the pointer |
| Use the three buttons, one after the other | Hidden, as large as the screen, closed |
| Choose a note and press Delete | A dialog in front of the window. The window below does nothing, and a click on it leaves the dialog in front |
| Switch the desktop between light and dark | The colours change at once, also in an open dialog |
| Write several lines into a note, also in Arabic | The cursor is where the next letter comes. A long text scrolls along |
| Drag a picture and another file from Files or Dolphin onto the note | The page gets darker while they are over it. Then both are listed below the text, the picture with a preview |
| Copy a file in Files or Dolphin, click the text of the note and press Ctrl+V | The file is listed there too |
| Drag one of the files from the note onto the desktop or into a folder | A copy is there |
| Select a word, drag it into a text editor, and drag one back | It lands at the mark that shows the place |
| Drag a link from a browser into the text | The address is there as a text |
| Set the scale to 150 % | Text and lines stay sharp |

## The notes app with a screen reader

The tests read and use the app through the accessibility service, but nobody has listened yet. Install Orca, start
`cargo run --release --features accessibility --example notes`, and then `orca`. Look away from the screen.

| Do this | Hear this |
| --- | --- |
| Go to the window | "Notes", and that it is a frame |
| Press Tab several times | "New note, button", "Search, entry", then the note that is open, with "list item" and its number |
| Press Down and Up in the list | The title and the text of each note |
| Go on to "Title" and "Text" with Tab | The name of the field and what is in it |
| Move through the text with the arrow keys, and with Ctrl | Each letter, word and line. Also an accent, an emoji and Arabic as one letter each |
| Write, and delete a letter | The letters, depending on the settings of Orca |
| Go to "Size" and press Left | The new number |
| Go to "Bold" and press the space bar | That it is pressed |
| Press Enter on "More", then Down | "Make a copy", "Text size", "Remove" |
| Choose "Remove" | "Remove a note", a dialog, and "Keep, button" |
| Press Ctrl+N | "Title", and that it is empty |
| End Orca and start it again | The same as before |

Please write down where it says nothing, says something twice, or says something wrong.
