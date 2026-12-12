# Development roadmap
1. Trace response parsing and saved settings.
2. Implement streaming, range validation, checkpoints and retries.
3. Connect queues, scheduling, browser input and tray.
4. Test locally and compare the window. Verify Linux separately.

# Observations and implementation choices
- Range header = Content-Range: (0x5851f0)
- Save speed setting = true (0x5be4c0)
- Save queue = true (0x49eb60)
- Connections per download = 8 (requested)
- Maximum connections = 32 (requested)
- Active jobs = 3 (requested)
- Retry count = 5 (requested)
- Initial backoff seconds = 1 (requested)
- Retry delays in seconds = 1, 2, 4, 8, 16 (requested)
- Connection timeout seconds = 15 (requested)
- Read timeout seconds = 30 (requested)
- Range response status = 206 (requested)
- Minimum segment bytes = 1048576 (estimated)
- Maximum segment bytes = 16777216 (estimated)
- Segment divisor = 8 (estimated)

Hyper's independent settings replace earlier estimates. SQLite persists validated limits. The scheduler snapshots preferences at the start of each job. After failure the next attempt uses half as many connections, with a minimum of one. Delays double from the selected base. A shared origin deadline enforces longer Retry-After values in seconds or HTTP dates.

The reference compares a 14-character header at 0x5851f0 and checks the bytes unit at 0x585da0. Hyper requires a 206 probe with bytes 0-0 and a positive total. Every segment must match the requested endpoints and total. A full 200 stream or invalid range switches to one stream. Only a matching strong ETag permits checkpoint reuse. Segment length uses remaining bytes divided by eight and clamped to the estimated bounds, further limited for wider parallelism. Only contiguous flushed segments advance the saved prefix.

The reference stores speed settings at 0x5be4c0, opens scheduler settings at 0x52a1b0 and builds queue storage names at 0x49eb60. Hyper uses SQLite. The loopback checks in src/smoke.rs exercise Hyper independently of the reference.
