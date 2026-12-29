#!/usr/bin/env python3
"""A pointer and a keyboard for a private session, which exist as long as this runs.

Reads one command from each line, and prints "ok" as soon as the compositor has handled it:

    move X Y WIDTH HEIGHT   to a place on a screen of that size
    button 1 | 0            the left one goes down or up
    right 1 | 0             the right one
    wheel STEPS             towards the end of a page
    fingers PIXELS          on a touchpad, and then lifted
    swipe PIXELS            the same, but the fingers stay there
    key CODE 1 | 0          a key goes down or up, as linux/input-event-codes.h counts them
    modifiers MASK LAYOUT   1 is Shift, 4 is Ctrl and 64 is Super, 0 is a Latin layout and 1 an Arabic one

Speaks the protocols itself, because no tool for the pointer is installed everywhere.
"""

import array
import os
import socket
import struct
import subprocess
import sys
import time

# Every new number has to follow the last one.
DISPLAY, REGISTRY, SYNC, SEAT, POINTERS, KEYBOARDS, POINTER, KEYBOARD = range(1, 9)
WANTED = {
    "wl_seat": (SEAT, 1),
    "zwlr_virtual_pointer_manager_v1": (POINTERS, 1),
    "zwp_virtual_keyboard_manager_v1": (KEYBOARDS, 1),
}
VERTICAL, WHEEL, FINGER = 0, 0, 1


class Connection:
    def __init__(self):
        path = os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"])
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(5)
        self.socket.connect(path)

    def send(self, target, request, *words, raw=b"", file=None):
        body = b"".join(struct.pack("=i" if word < 0 else "=I", word) for word in words) + raw
        message = struct.pack("=II", target, (8 + len(body)) << 16 | request) + body
        files = [] if file is None else [file]
        rights = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array("i", files))] if files else []
        self.socket.sendmsg([message], rights)

    def read(self, length):
        data = b""
        while len(data) < length:
            part = self.socket.recv(length - len(data))
            if not part:
                sys.exit("the compositor ended the connection")
            data += part
        return data

    def wait(self):
        """Returns every global that was announced until the compositor has handled everything."""
        # Its answer frees the number, so the same one can be used again.
        self.send(DISPLAY, 0, SYNC)
        found = []
        while True:
            target, word = struct.unpack("=II", self.read(8))
            body = self.read((word >> 16) - 8)
            if target == DISPLAY and word & 0xFFFF == 0:
                sys.exit(f"the compositor refused: {body[12:]}")
            if target == REGISTRY and word & 0xFFFF == 0:
                found.append(body)
            if target == SYNC:
                return found


def fixed(number):
    return round(float(number) * 256)


def main():
    wayland = Connection()
    wayland.send(DISPLAY, 1, REGISTRY)
    offered = {}
    for body in wayland.wait():
        length = struct.unpack("=I", body[4:8])[0]
        offered.setdefault(body[8 : 8 + length - 1].decode(), body[:-4])
    for name, (new, version) in WANTED.items():
        if name not in offered:
            sys.exit(f"the compositor has no {name}")
        wayland.send(REGISTRY, 0, raw=offered[name] + struct.pack("=II", version, new))
    wayland.send(POINTERS, 0, SEAT, POINTER)
    wayland.send(KEYBOARDS, 0, SEAT, KEYBOARD)
    keymap = subprocess.run(
        ["xkbcli", "compile-keymap", "--layout", "us,ara"], check=True, capture_output=True
    ).stdout + b"\0"
    memory = os.memfd_create("keymap")
    os.write(memory, keymap)
    wayland.send(KEYBOARD, 0, 1, len(keymap), file=memory)
    wayland.wait()
    print("ok", flush=True)

    for line in sys.stdin:
        command, *words = line.split()
        now = time.monotonic_ns() // 1_000_000 & 0xFFFFFFFF
        if command == "move":
            wayland.send(POINTER, 1, now, *map(int, words))
        elif command in ("button", "right"):
            number = 0x110 if command == "button" else 0x111
            wayland.send(POINTER, 2, now, number, int(words[0]))
        elif command == "wheel":
            steps = int(words[0])
            wayland.send(POINTER, 5, WHEEL)
            wayland.send(POINTER, 7, now, VERTICAL, fixed(15 * steps), steps)
        elif command in ("fingers", "swipe"):
            wayland.send(POINTER, 5, FINGER)
            wayland.send(POINTER, 3, now, VERTICAL, fixed(words[0]))
            if command == "fingers":
                wayland.send(POINTER, 4)
                wayland.send(POINTER, 5, FINGER)
                wayland.send(POINTER, 6, now, VERTICAL)
        elif command == "key":
            wayland.send(KEYBOARD, 1, now, *map(int, words))
        elif command == "modifiers":
            mask, layout = map(int, words)
            wayland.send(KEYBOARD, 2, mask, 0, 0, layout)
        else:
            sys.exit(f"unknown command: {command}")
        if command in ("move", "button", "right", "wheel", "fingers", "swipe"):
            wayland.send(POINTER, 4)
        wayland.wait()
        print("ok", flush=True)


main()
