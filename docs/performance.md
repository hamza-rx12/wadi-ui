# Performance

Measured on one machine: AMD Ryzen AI 9 HX 370, Rust 1.97.1, on battery, power profile
"quiet". Release build, one thread. Compare only numbers from the same machine and setup.

## Boxes

`taskset -c 0 cargo bench --bench boxes`, median of 7 rounds with 300 runs each. The picture
has 1440x899 pixels. Every box has round corners and a border, which is the slow case.

| Milestone | Boxes | Create | First layout | One colour | One size | Paint all | Tree | Painter | Process PSS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| U01 | 100 | 5.4 us | 40 us | 2.4 us | 6.4 us | 0.53 ms | 72 KiB | 0.36 MiB | 6.6 MiB |
| U01 | 2000 | 280 us | 792 us | 59 us | 59 us | 8.3 ms | 1.13 MiB | 4.8 MiB | 12.9 MiB |

- **First layout**, **One colour** and **One size** end with the list of commands and include
  no painting. A colour runs no layout.
- **Process PSS** includes the picture itself, which takes 4.9 MiB. Private memory was 0.3 MiB
  less.
- One of the 7 rounds was up to four times slower, probably because the processor slowed
  down. The median ignores it. Memory never varied by more than 0.1 MiB.

What this says:

- For one changed colour, painting is over 99% of the time. Among 100 boxes that change takes
  0.53 ms. The limit is 0.2 ms, so it needs partial drawing (U04).
- With 2000 boxes the working memory of `vello_cpu` is as large as the picture. It grows with
  what is drawn at once, so partial drawing should help here too. Not tested.

## Counters

These decide pass or fail in the tests.

| Change | Layouts | Frames | Allocations in the core |
| --- | --- | --- | --- |
| Nothing, or the same value again | 0 | 0 | 0 |
| Colour of an element outside of the window | 0 | 0 | not measured |
| Colour | 0 | 1 | 0 |
| Size or scale of the window | 1 | 1 | not measured |

`vello_cpu` allocates 4 times for each frame, with 100 boxes as well as with 2000.
