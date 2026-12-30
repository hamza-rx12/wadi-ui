# Trying a window on GNOME and KDE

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
