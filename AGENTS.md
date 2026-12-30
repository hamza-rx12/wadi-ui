# Working on wadi-ui

wadi-ui is a general-purpose UI library in Rust for Linux and Wayland. A notes app and a
desktop shell are equal users of it. In order of importance it must be correct and
reliable, use no energy when idle, respond quickly, be small, and stay readable.

Read [docs/architecture.md](docs/architecture.md) for what belongs here,
[docs/ui-model.md](docs/ui-model.md) for how it updates and draws, and
[docs/roadmap.md](docs/roadmap.md) for what exists and what is known to be missing.

## Boundaries

- No bar, launcher, workspace, compositor name, Lua or D-Bus service in the code, the API
  or the dependencies. Mechanism here, policy in the application. Two exceptions use D-Bus:
  `crates/wadi-ui/src/desktop.rs` asks whether the desktop prefers light or dark, more contrast and less
  motion. `crates/wadi-ui/src/readers.rs`, with the feature `accessibility`, asks whether a screen reader
  listens, and only then starts `accesskit_unix`. Without that feature no crate for D-Bus is there.
- `wadi-ui-core` knows no window system and no painter. It takes input, size, scale and
  time, and returns what to draw. It never reads a clock. `scripts/check-boundaries.sh` lists
  the crates it may use.
- Types of other libraries stay out of the public API.
- No global state. Tests run several interfaces side by side.
- Build only what the example app or the next milestone needs.

## Code

- Safe Rust. The library crates forbid `unsafe`. The one exception is the counting
  allocator in `tests/support`.
- `vendor` has a changed copy of a crate, which is not ours to tidy up. See [its README](vendor/README.md).
- No panics on input, fonts, images or compositor behaviour. Return errors.
- All rounding to whole pixels happens in `crates/wadi-ui-core/src/pixels.rs`.
- The table in `crates/wadi-ui-core/src/property.rs` says what each property affects. Nothing
  else decides it.
- Nothing of ours is borrowed while a closure of the application runs, and a panic in one
  leaves everything usable.
- Justify each new dependency by maintenance, licence, size and alternatives.

## Tests

- Work without a display, or in a private session. Never use the owner's desktop.
- Counters decide pass or fail, because they do not vary. Times belong in
  [docs/performance.md](docs/performance.md), measured before and after on one machine.
- Random tests print their seed. `WADI_UI_SEEDS=40000 cargo test --profile checks --test tiling` runs more
  layouts than usual, and `--test random_state`, `--test partial`, `--test popups`, `--test scroll`,
  `--test images`, `--test field` and `--test frames` take it too.
- A partial drawing has exactly the pixels of a complete one. After changing the painter or a
  shape, run `WADI_UI_SEEDS=3000 cargo test --profile checks --all-features --test partial`. It takes about a
  minute, and finds what the few seeds of a normal run miss.
- Tests of the GPU need `--all-features`, and say "not tested" on a computer without one, such as CI.
  After raising `wgpu` or `vello_gpu`, run `WADI_UI_OPENINGS=200 cargo test --profile checks --all-features
  --test openings`.
- `scripts/test-boundaries.sh` shows that the boundary check fails when it should. Run it
  after changing that check.
- Tests use the small fonts in `tests/fonts`, never those of the system. To add characters,
  change `make.py` there and run it as it says.
- `tests/support/compositor.rs` is a compositor inside of a test. It says what a window did wrong.
  After changing windows or the loop, also run `scripts/test-sessions.sh`. It opens windows in hidden
  sessions of three compositors, never on the desktop, and takes half a minute.
- After changing what readers are told, run `scripts/test-readers.sh`. It uses the notes app through the real
  accessibility service, in a hidden session. `WADI_UI_UPDATE=1 cargo test --example notes` stores the
  new outline of that app.
- After a change that can keep memory, files or wakeups, run `scripts/soak.sh`. It uses everything at random for an
  hour, in a hidden session, and wants the program to rest after each round. Before a release, run it once with
  `1 accessibility,gpu` too.
- The programs in `docs/guide.md` and `README.md` are tests. The last step of the guide is `examples/tasks.rs`.
- After a change of `Cargo.lock`, look for known security problems, such as with `cargo audit`. Keep `blocking`
  at 1.6.2, see the roadmap.
- After an intended change of pixels, run `WADI_UI_UPDATE=1 cargo test --test pictures`,
  look at every new picture, and commit them with the change.

## Checks

`rust-toolchain.toml` names the version of Rust, also for CI. Raise it in a commit of its own.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo build --release --locked
scripts/check-boundaries.sh
```

## Workflow

- One milestone at a time, on its own branch. Small Conventional Commits that build.
- No `Co-Authored-By` or other AI attribution. No history rewriting, pushing or releases
  without permission.
- Update the roadmap and the measurements in the same commit as the work.
