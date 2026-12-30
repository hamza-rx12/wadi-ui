# Code of others that we had to change

## fontique 0.14.0

It finds the fonts of the system, and `parley` uses it. It comes from <https://github.com/linebender/parley>, with the
licence "Apache-2.0 OR MIT". This is the package from crates.io without its example.

The commit that added this folder has the code unchanged, so `git log -p vendor/fontique/src` shows what is ours.

When a version of `fontique` can do the same, delete this folder, `[patch.crates-io]` in `Cargo.toml`, and the lines
about it in `docs/guide.md`. Until then, look here too for known security problems, because `cargo audit` does not.
