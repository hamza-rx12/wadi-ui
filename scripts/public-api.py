"""Fails when a type or trait of another library shows in the public API of a crate.

Takes the JSON file that rustdoc wrote for the crate. Used by check-boundaries.sh.
"""

import json
import sys

# A new entry is a decision about the API. See docs/architecture.md.
ALLOWED = {
    "wadi_ui_core": set(),
    "wadi_ui_render": {"wadi_ui_core"},
    # `SurfaceRole` hands the connection, the surface and its popups to code that makes a panel of
    # it.
    "wadi_ui_wayland": {"wadi_ui_core", "wayland_client", "wayland_protocols"},
    "wadi_ui": {
        "wadi_ui_core",
        "wadi_ui_render",
        "wadi_ui_wayland",
        "wayland_client",
        "wayland_protocols",
    },
}
STANDARD = {"std", "core", "alloc"}


def references(value):
    """Every id and every re-exported path inside of an item."""
    if isinstance(value, dict):
        if "id" in value:
            yield value["id"]
        if "source" in value:
            yield value["source"].split("::")[0]
        value = value.values()
    elif not isinstance(value, list):
        return
    for part in value:
        yield from references(part)


def main(path):
    with open(path, encoding="utf-8") as file:
        doc = json.load(file)
    index, paths = doc["index"], doc["paths"]
    crate = index[str(doc["root"])]["name"]
    others = {int(key): value["name"] for key, value in doc["external_crates"].items()}
    allowed = STANDARD | ALLOWED.get(crate, set())

    # Libraries can implement their traits for all types. We do not offer those.
    skipped = set()
    for key, item in index.items():
        implementation = item["inner"].get("impl")
        if implementation and (implementation["blanket_impl"] or implementation["is_synthetic"]):
            skipped.update([key, *map(str, implementation["items"])])

    found, checked = set(), 0
    for key, item in index.items():
        if item["crate_id"] != 0 or key in skipped:
            continue
        checked += 1
        for reference in references(item["inner"]):
            known = paths.get(str(reference))
            if known and known["crate_id"] != 0:
                library, name = others[known["crate_id"]], "::".join(known["path"])
            elif reference in others.values():
                library = name = reference
            else:
                continue
            if library not in allowed:
                place = item["name"] or next(iter(item["inner"]))
                found.add(f"{crate} shows {name} in its public API ({place})")
    if not checked or "crate_id" not in next(iter(paths.values())):
        sys.exit(f"{path}: this rustdoc writes a format that the script does not know")
    if found:
        sys.exit("\n".join(sorted(found)))


main(sys.argv[1])
