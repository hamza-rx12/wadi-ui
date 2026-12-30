"""Reads and uses the notes app through the accessibility service, like a screen reader. See test-readers.sh."""

import os
import subprocess
import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)


def someone_listens(does):
    """What a screen reader says when it starts or ends."""
    value = GLib.Variant("(ssv)", ("org.a11y.Status", "IsEnabled", GLib.Variant("b", does)))
    place = ("org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties", "Set")
    bus.call_sync(*place, value, None, Gio.DBusCallFlags.NONE, 5000, None)


def turn(seconds=0.0):
    """Hears events for a while."""
    end = time.monotonic() + seconds
    while GLib.MainContext.default().iteration(False) or time.monotonic() < end:
        time.sleep(0.002)


def wait_for(what, find):
    end = time.monotonic() + 10
    while time.monotonic() < end:
        turn(0.02)
        try:
            found = find()
        except GLib.Error:
            found = None  # It went away meanwhile.
        if found:
            return found
    print("\n".join(outline()))
    sys.exit(f"never: {what}\nheard: {heard}")


def windows():
    desktop = Atspi.get_desktop(0)
    programs = [desktop.get_child_at_index(i) for i in range(desktop.get_child_count())]
    ours = [one for one in programs if one and one.get_process_id() == app.pid]
    return [one.get_child_at_index(i) for one in ours for i in range(one.get_child_count())]


def walk(one, depth=0):
    yield depth, one
    for i in range(one.get_child_count()):
        child = one.get_child_at_index(i)
        if child:
            yield from walk(child, depth + 1)


def says(one):
    field = one.get_text_iface()
    return field and Atspi.Text.get_text(field, 0, Atspi.Text.get_character_count(field))


def has(one, state):
    return one.get_state_set().contains(getattr(Atspi.StateType, state))


def outline():
    lines = []
    for window in windows():
        for depth, one in walk(window):
            marks = [s.lower() for s in ("FOCUSED", "SELECTED", "PRESSED", "ACTIVE") if has(one, s)]
            text = says(one)
            text = f" says {text!r}" if text is not None else ""
            lines.append(f"{'  ' * depth}{one.get_role_name()} {one.get_name()!r}{text} {' '.join(marks)}")
    return lines


def find(role, name):
    for window in windows():
        for _, one in walk(window):
            if one.get_role_name() == role and one.get_name() == name:
                return one


def the(role, name):
    return wait_for(f"{role} {name!r}", lambda: find(role, name))


def click(role, name):
    assert Atspi.Action.do_action(the(role, name).get_action_iface(), 0)


def threads():
    return len(os.listdir(f"/proc/{app.pid}/task"))


def switches(tasks=None):
    """How often its threads began to run."""
    count = 0
    for task in tasks or os.listdir(f"/proc/{app.pid}/task"):
        with open(f"/proc/{app.pid}/task/{task}/status") as status:
            count += sum(int(line.split()[1]) for line in status if "ctxt_switches" in line)
    return count


def private_memory():
    with open(f"/proc/{app.pid}/smaps_rollup") as memory:
        return sum(int(line.split()[1]) for line in memory if line.startswith("Private_")) / 1024


heard = []
listener = Atspi.EventListener.new(lambda event: heard.append((event.type, event.source.get_name())))
# Without a keyboard, no window has the focus.
keyboard = subprocess.Popen(
    [sys.executable, os.path.join(os.path.dirname(__file__), "virtual-input.py")],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    text=True,
)
app = subprocess.Popen(sys.argv[1:])
try:
    # Any key, so that the compositor knows about it.
    for command in ("key 42 1", "key 42 0"):
        print(command, file=keyboard.stdin, flush=True)
        assert keyboard.stdout.readline() == "ok\n"
    # The service runs, but nobody listens.
    someone_listens(False)
    time.sleep(3)
    alone, before = threads(), switches()
    memory = private_memory()
    time.sleep(2)
    assert switches() == before, "it wakes up although nobody listens"
    assert not windows(), "it tells something although nobody listens"

    for event in ("object:state-changed:focused", "object:text-changed", "window:activate"):
        listener.register(event)
    someone_listens(True)
    wait_for("the window", lambda: find("frame", "Notes"))
    the("button", "New note")
    print("\n".join(outline()))
    print(f"threads: {alone} alone, {threads()} with a reader")
    print(f"private memory: {memory:.1f} MiB alone, {private_memory():.1f} MiB with a reader")
    # Its own thread sleeps. One of the adapter looks around twice a second.
    turn(6)  # Until it needs only one picture.
    before = switches([str(app.pid)])
    time.sleep(2)
    assert switches([str(app.pid)]) == before, "it wakes up although nothing happens"

    # Every note is there, and one is chosen.
    notes = [one for _, one in walk(the("list box", "Notes")) if one.get_role_name() == "list item"]
    assert [has(note, "SELECTED") for note in notes] == [False, True, False]
    assert "Leave on Friday" in says(the("entry", "Text"))

    # A new note: the cursor is in its title.
    click("button", "New note")
    wait_for("the focus in the title", lambda: has(the("entry", "Title"), "FOCUSED"))
    wait_for("an event for it", lambda: ("object:state-changed:focused", "Title") in heard)

    # What is on and how much of something, both ways.
    bold = the("toggle button", "Bold")
    assert not has(bold, "PRESSED")
    click("toggle button", "Bold")
    wait_for("bold text", lambda: has(bold, "PRESSED"))
    size = the("slider", "Size").get_value_iface()
    assert Atspi.Value.get_current_value(size) == 14.0
    Atspi.Value.set_current_value(size, 20.0)
    wait_for("a large text", lambda: Atspi.Value.get_current_value(size) == 20.0)

    # A row takes the focus of its list, and the text can be selected.
    trip = notes[1].get_name()
    click("list item", trip)
    text = the("entry", "Text")
    wait_for("the other note", lambda: "Leave on Friday" in (says(text) or ""))
    Atspi.Component.grab_focus(text.get_component_iface())
    wait_for("the focus in the text", lambda: has(text, "FOCUSED"))
    field = text.get_text_iface()
    Atspi.Text.set_caret_offset(field, 6)
    wait_for("the cursor", lambda: Atspi.Text.get_caret_offset(field) == 6)
    word = Atspi.Text.get_string_at_offset(field, 6, Atspi.TextGranularity.WORD)
    assert word.content == "on ", word.content

    # A menu, and a dialog that has to be answered first.
    click("button", "More")
    the("menu item", "Text size")
    click("menu item", "Remove")
    dialog = wait_for("a dialog", lambda: find("dialog", "Remove a note"))
    assert has(dialog, "MODAL")
    wait_for("its focus", lambda: has(the("button", "Keep"), "FOCUSED"))
    click("button", "New note")
    turn(0.5)
    assert find("dialog", "Remove a note"), "the window behind it was used"
    click("button", "Remove")
    wait_for("three notes", lambda: not find("dialog", "Remove a note"))
    wait_for("the end of a note", lambda: not find("list item", trip))

    # Readers come and go.
    someone_listens(False)
    wait_for("silence", lambda: not windows())
    # The cursor blinks for five seconds, and five seconds later the second picture of the window goes.
    time.sleep(11)
    tasks = os.listdir(f"/proc/{app.pid}/task")
    before = {task: switches([task]) for task in tasks}
    time.sleep(10)
    woke = [switches([task]) - count for task, count in before.items()]
    print(f"private memory: {private_memory():.1f} MiB after the reader")
    assert not any(woke), f"its threads wake up after the reader has gone: {woke}"
    someone_listens(True)
    the("entry", "Search")
    assert app.poll() is None
    print("a reader can read and use the notes app")
finally:
    app.kill()
    keyboard.kill()
