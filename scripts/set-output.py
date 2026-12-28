#!/usr/bin/env python3
"""Changes a monitor of a private session: set-output.py NAME scale 1.6 | on | off

Speaks wlr-output-management itself, because no tool for it is installed everywhere. The
compositors of our tests all have it.
"""

import os
import socket
import struct
import sys

DISPLAY, REGISTRY, SYNC, MANAGER, CONFIGURATION, FIRST_HEAD = range(1, 7)


class Connection:
    def __init__(self):
        path = os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ["WAYLAND_DISPLAY"])
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(5)
        self.socket.connect(path)

    def send(self, target, request, *words, raw=b""):
        body = struct.pack(f"={len(words)}I", *words) + raw
        self.socket.sendall(struct.pack("=II", target, (8 + len(body)) << 16 | request) + body)

    def read(self, length):
        data = b""
        while len(data) < length:
            part = self.socket.recv(length - len(data))
            if not part:
                sys.exit("the compositor ended the connection")
            data += part
        return data

    def events(self):
        while True:
            target, word = struct.unpack("=II", self.read(8))
            body = self.read((word >> 16) - 8)
            if target == DISPLAY and word & 0xFFFF == 0:
                sys.exit(f"the compositor refused: {body[12:]}")
            yield target, word & 0xFFFF, body


def text(body):
    length = struct.unpack("=I", body[:4])[0]
    return body[4 : 4 + length - 1].decode()


def main(name, action, value="1"):
    wayland = Connection()
    events = wayland.events()
    wayland.send(DISPLAY, 1, REGISTRY)
    wayland.send(DISPLAY, 0, SYNC)
    for target, event, body in events:
        if target == SYNC:
            sys.exit("the compositor has no zwlr_output_manager_v1")
        if target == REGISTRY and event == 0 and text(body[4:]) == "zwlr_output_manager_v1":
            interface = body[4:-4]
            version = min(4, struct.unpack("=I", body[-4:])[0])
            raw = body[:4] + interface + struct.pack("=II", version, MANAGER)
            wayland.send(REGISTRY, 0, raw=raw)
            break

    names, enabled = {}, {}
    for target, event, body in events:
        if target == MANAGER and event == 0:
            names[struct.unpack("=I", body)[0]] = None
        elif target in names and event == 0:
            names[target] = text(body)
        elif target in names and event == 4:
            enabled[target] = body != bytes(4)
        elif target == MANAGER and event == 1:
            serial = struct.unpack("=I", body)[0]
            break
    if name not in names.values():
        sys.exit(f"there is no {name}, only {sorted(names.values())}")

    # A configuration names every monitor, also those that stay as they are.
    wayland.send(MANAGER, 0, CONFIGURATION, serial)
    for index, (head, known) in enumerate(names.items()):
        is_on = enabled.get(head, False) if known != name or action == "scale" else action == "on"
        if not is_on:
            wayland.send(CONFIGURATION, 1, head)
            continue
        wayland.send(CONFIGURATION, 0, FIRST_HEAD + index, head)
        if known == name and action == "scale":
            wayland.send(FIRST_HEAD + index, 4, round(float(value) * 256))
    wayland.send(CONFIGURATION, 2)
    for target, event, _ in events:
        if target == CONFIGURATION:
            if event != 0:
                sys.exit("the compositor did not accept the change")
            return


main(*sys.argv[1:])
