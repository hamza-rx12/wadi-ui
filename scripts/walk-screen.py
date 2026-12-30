#!/usr/bin/env python3
"""Reads everything in all windows, again and again, for some seconds: walk-screen.py SECONDS

Like a screen reader that is always a little too late, because the windows change and close meanwhile. Only for
private sessions, see soak.sh.
"""

import sys
import time

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi, GLib  # noqa: E402

count = 0


def walk(one, depth=0):
    global count
    count += 1
    one.get_name()
    one.get_role_name()
    one.get_state_set()
    if text := one.get_text_iface():
        length = Atspi.Text.get_character_count(text)
        Atspi.Text.get_text(text, 0, length)
        Atspi.Text.get_string_at_offset(text, length // 2, Atspi.TextGranularity.WORD)
    for at in range(min(one.get_child_count(), 50) if depth < 20 else 0):
        if child := one.get_child_at_index(at):
            walk(child, depth + 1)


Atspi.set_timeout(1000, 1000)
end = time.monotonic() + float(sys.argv[1])
while time.monotonic() < end:
    try:
        walk(Atspi.get_desktop(0))
    except GLib.Error:
        pass  # It is gone by now.
    time.sleep(0.05)
print(count)
