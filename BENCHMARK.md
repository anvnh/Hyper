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


## Stabilization measurements

Windows debug build, embedded frontend. These are observations from one machine, not release or internet throughput claims. The app crate has development optimization enabled. Both samples used the same loopback fixtures. The after sample was taken after introducing paging and disk checks, before adding the separate file-backed WAL reader and search-label cache. The timing fixture uses in-memory history and an empty search.

| Measurement | Before | After |
|---|---:|---:|
| Main entry to capture setup, ms | 977 | 925 |
| Recovery and App initialization, 1,000 completed jobs, ms | 89.074 | 0.741 |
| History response rows | 1,000 | 50 |
| JSON response bytes | 316,001 | 7,127 |
| Median history request including serialization, ms | 66.466 | 0.994 |
| 100 MB wall time, 8 connections, ms | 6,057 | 5,819 |
| Throughput, decimal MB/s | 16.51 | 17.18 |
| Combined process CPU, ms | 8,578 | 8,046 |
| Working set before transfer, bytes | 26,828,800 | 26,775,552 |
| Working set after transfer, bytes | 31,141,888 | 30,425,088 |
| Process read bytes | 200,000,496 | 200,000,496 |
| Process write bytes | 100,761,946 | 101,024,372 |
| Payload disk reads / writes, MB | 200 / 100 | 200 / 100 |
| 8 MiB smoke median, ms | 479 | 541 |

Five history samples in microseconds were 66279, 66466, 66293, 69505, 69075 before and 4484, 1014, 961, 953, 994 after. The page timing includes a cold request and four warm requests. It measures the cost of returning the first screen. The scheduler checks a small SQLite change counter and scheduled time at most 500 ms apart when idle. It pushes changes and active counters to the webview. No full-list timer remains.

## Repeated history searches

Run `cargo test history_search -- --ignored --nocapture`. The Windows debug test creates encrypted completed jobs in an in-memory database, opens the first page five times, then runs the three searches below in order. It checks the result counts. Each cell measures one backend list call in milliseconds, excluding setup, UI debounce and rendering.

| Rows | Cache | file9 | file99 | file999 |
| ---: | --- | ---: | ---: | ---: |
| 10,000 | Before | 735 | 746 | 815 |
| 10,000 | After | 557 | 15 | 12 |
| 50,000 | Before | 3,543 | 3,547 | 3,543 |
| 50,000 | After | 2,773 | 56 | 52 |

The previous cache cleared all 8,192 labels when full. The current cache holds up to 65,536 labels in memory and evicts the lowest job ID first. It builds labels directly from decrypted jobs and stores up to 512 display rows separately. A first search still decrypts uncached jobs. Histories beyond the label limit can require repeated decryption of older records.

The 100 MB run used one generated 100,000,000-byte payload, with an independent expected SHA-256, real requests, file writes, synchronization, verification and publication. Process counters include the loopback server and may include other work. RSS endpoints are not peak memory. Process I/O includes non-disk operations. Payload counters measure logical reads and writes, not physical device traffic. Startup excludes paint. The 8 MiB runs were 479,482,477,479,490 ms before and 549,541,541,527,540 ms after. The intermediate run regressed. The final rebuild, with a separate reader on WAL databases, recorded 445,451,454,448,444 ms (median 448 ms). The variation and single larger sample cannot establish a general speedup.

Repeat the debug sample by adding `--benchmark` to a debug `--screenshot check.png` invocation. Results go to target/sample.json. For the opt-in release matrix use `cargo test --release metrics::release_matrix -- --ignored`. Allow more than 3 GB free space and approximately 20.5 GB of writes. The fixture requests 1, 4, 8, 16 and 32 connections at 100 MB, 1 GB and 3 GB. Actual simultaneous connections may vary. Results go to target/release-matrix.json. Run on both revisions with the same instrumentation and machine before drawing conclusions.

### Verification limits

The Windows debug rebuild ran the Node simulated browser suite and the embedded loopback suite. Standalone Cargo formatting, check, Clippy, test and release build commands were blocked by unavailable interactive approval. The release matrix, real Chrome, Chromium and Firefox profiles, Linux, physical-device I/O, real low-space and unsupported volumes, and runtime comparison against reference mechanics were not verified. The separate npm command was blocked too, but the build script ran the same npm browser tests.

## Download progress windows

Windows debug build with the embedded React UI and WebView2, two concurrent 32 MiB loopback files, up to eight requests per file. The server sent 32 KiB chunks per request with a 220 ms delay until the completion check. Samples cover Hyper and its WebView2 subprocesses, excluding the test server and controller. Private memory is the sum of private bytes at the start of the sample. CPU is the change in total process CPU time over four seconds divided by elapsed time, expressed as a fraction of one core.

| Run and order | Windows open | Processes | Private memory | CPU, one core |
|---|---|---:|---:|---:|
| 1, first sample | Main only | 7 | 201.2 MiB | 21.70% |
| 1, second sample | Main and two progress windows | 7 | 231.2 MiB | 12.61% |
| 2, first sample | Main and two progress windows | 7 | 275.7 MiB | 7.69% |
| 2, second sample | Main only, both transfers still running | 7 | 261.1 MiB | 12.78% |

Opening two windows added 30.0 MiB in the first run. Closing both released 14.6 MiB in the second. These short samples include WebView2 caching and different stages of the downloads. CPU varied with the workload and the results do not establish a speedup. An earlier build using default renderer allocation added two processes and showed a 65.6 MiB difference between open and closed windows in one run. The current Windows configuration requests same-site renderer reuse for the embedded Hyper pages. Results may differ on another runtime or operating system.

For a manual check, use a debug build with `--test-progress-windows` and a fresh WebView2 data folder. Compare the process tree with automatic opening disabled, then double-click both active rows and expand transfer details. Repeat in the reverse order. Verify that the main list continues to advance while the progress windows are closed and that reopening them does not repeat the initial range probe.
