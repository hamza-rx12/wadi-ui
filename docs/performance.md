# Performance

Measured on one machine: AMD Ryzen AI 9 HX 370, Rust 1.97.1, on battery, power profile
"quiet". Release build, one thread. Compare only numbers from the same machine and setup.

## Boxes

`taskset -c 0 cargo bench --bench boxes`, median of 7 rounds with 300 runs each. The picture
has 1440x899 pixels. Every box has round corners and a border, which is the slow case.

| Milestone | Boxes | Create | First layout | One colour | One size | Paint all | Tree | Painter | Process PSS |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| U01 | 100 | 5.2 us | 41 us | 3.0 us | 7.0 us | 0.39 ms | 72 KiB | 0.36 MiB | 6.5 MiB |
| U01 | 2000 | 270 us | 814 us | 55 us | 71 us | 5.3 ms | 1.13 MiB | 4.8 MiB | 12.3 MiB |

- **First layout**, **One colour** and **One size** end with the list of commands and include
  no painting. A colour runs no layout.
- **Process PSS** includes the picture itself, which takes 4.9 MiB. Private memory was 0.3 MiB
  less.
- The 7 rounds differed by less than 10%.

What this says:

- For one changed colour, painting is about 99% of the time. Among 100 boxes that change takes
  0.39 ms. The limit is 0.2 ms, so it needs partial drawing (U04).
- With 2000 boxes the working memory of `vello_cpu` is about as large as the picture. It grows
  with what is drawn at once, so partial drawing should help here too. Not tested.

The review of U01 changed these numbers:

| Change | 100 boxes | 2000 boxes |
| --- | --- | --- |
| Opaque boxes are two plain shapes instead of a shape and a ring | Paint all 0.53 to 0.39 ms | 8.3 to 5.3 ms |
| Every child is compared with the one before it | One size 6.4 to 7.0 us | 59 to 71 us |

## Counters

These decide pass or fail in the tests.

| Change | Layouts | Frames | Allocations in the core |
| --- | --- | --- | --- |
| Nothing, or the same value again | 0 | 0 | 0 |
| Colour of an element outside of the window | 0 | 0 | not measured |
| Colour | 0 | 1 | 0 |
| Size or scale of the window | 1 | 1 | not measured |

`vello_cpu` allocates 4 times for each frame, with 100 boxes as well as with 2000.
