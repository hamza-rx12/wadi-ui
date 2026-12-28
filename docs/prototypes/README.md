# Research prototypes

Throwaway programs behind the numbers in [stack-research.md](../stack-research.md) and
[ui-model.md](../ui-model.md). They are dense and take shortcuts. Read them for the ideas,
do not copy them into the library. Delete them when the milestones no longer refer to them.

| Folder | Shows |
| --- | --- |
| `boundary` | A generic library, panels as an outside crate, and two apps |
| `reactive` | Handles, signals and rebuilding, in Rust and in Lua |
| `redraw` | One changed label, drawn completely and partially, with a pixel comparison |
| `painters` | One client that draws the same scene with `vello_cpu` or `vello_gpu` |
| `measure` | Private Sway session, memory and wakeups of a program, and power |

Each folder is its own Cargo project. Build with `--release`. The two graphical ones need a
session:

```sh
cd painters && cargo build --release
../measure/session.sh 1 target/release/pw 900 600 cpu panel cont 5 0
PAINTERS=target/release/pw ../measure/session.sh 1 python3 ../measure/power.py 4
```

`session.sh SCALE command` starts a hidden Sway, so nothing appears on the desktop. It
expects a GPU at `/dev/dri/renderD128`. `power.py` reads the AMD package sensor, and its
path is written in the script.
