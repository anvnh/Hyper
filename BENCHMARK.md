# Download management measurements

Windows debug build, five sequential 8 MiB HTTP downloads over loopback per run. Each transfer used eight ranges, a new file and SQLite checkpoints. The timer starts immediately before the transfer and stops after finalization. The fixture verifies the expected SHA-256 and reads the saved output again outside the timer.

| Run | Elapsed milliseconds | Median |
| --- | --- | --- |
| Before | 659, 658, 653, 633, 641 | 653 ms |
| After, first build | 495, 487, 490, 489, 494 | 490 ms |
| After, final build | 465, 463, 461, 464, 466 | 464 ms |

The final median elapsed time fell by 29% on this local workload. Network latency, disk cache, platform and release optimization can change these results.

Writes accumulate in roughly 256 KiB batches per connection. Each segment still flushes and syncs before recording its digest in SQLite. Segment validation and whole-file verification remain separate. Passes that previously computed two copies of the same digest now compute one.

The debug desktop capture runs the benchmark and isolated management tests in src/smoke.rs. Tests verify the intended OS targets for opening a file or directory and copying a URL. They do not launch external applications or modify the user's clipboard. Interactive folder selection and Linux were not tested. Standalone Cargo commands were unavailable in the build session.
