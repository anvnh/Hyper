# Stable Core verification

The v0.2.0 milestone covers the existing transfer engine, batch workflow, browser handoff and build checks. The application remains at 0.1.0. No history migration, extension update or dependency change is required.

## Baseline

The starting tree was clean on main at `2f79be9`. Windows used Rust and Cargo 1.100.1, Node 26.15.0 and npm 11.21.3. PowerShell blocked npm.ps1, so the checks used npm.cmd.

Installation, simulated browser tests and formatting exited 0. The sandbox denied esbuild access to a parent directory during Vite configuration. Cargo check, Clippy, tests and release build each exited 101 at build.rs. Repeating the same locked commands outside the sandbox succeeded, with 32 tests passing and two opt-in benchmarks ignored. npm reported one moderate and one high advisory. Dependency updates were outside this pass.

## Findings and changes

* Strict checking was missing. The Tauri declaration for Symbol.asyncDispose needs the ESNext.Disposable library alongside ES2022. Checking all frontend entries with declarations enabled required no application edits.
* With one open response and a second request already waiting, raising the origin limit from one to two timed out after five seconds in `smoke::live_origin_limit` before the fix. Settings only notified the scheduler. A committed increase now notifies existing origins after releasing the database and configuration locks. Each waiter creates its notification before checking capacity. Tokio 1.54.2 tracks notify_waiters from creation, including before the first poll. The waiter still checks both ceilings and the cooldown.
* Inspection also found a timing window between two clock reads at cooldown expiry. A deadline passing between them could leave a request awaiting an unrelated notification. The decision to sleep until a deadline now uses one clock check. This boundary was identified by inspection and was not separately reproduced.
* Batch review stays local and uses the last preview's folder snapshot. Tests exercise superseded and reused tickets, occupied destinations, changes during review, clipboard limits, clearing overrides and reopening. Existing tests inject insertion and deferred commit failures. Neither failure should wake the scheduler or add jobs. Created directories may remain. After a lost response, inspect history before creating another review.
* Loopback and temporary database tests cover stalled TLS setup, read stalls, retry limits, weak or changed validators, effective resource changes, missing or altered partial data, cancellation and cleanup. Recovery checks require an independent matching digest and durable Finalizing before publication. Browser simulations distinguish rejection of cancellation from interruption with no acknowledgment. Ambiguous accepted jobs stay in Review.

## Automation

Use the [README verification sequence](../README.md#verification). The CI workflow runs on main pushes, pull requests to main and manual dispatch. It caches dependencies only. The frontend job checks TypeScript and runs the simulated APIs and Vite. Each platform runs formatting, compilation, strict Clippy, headless tests and a release build. A separate debug step exercises confirmation, progress, completion, batch and settings windows. The Cargo test named progress_windows exercises state and feeds without a real desktop.

## Local results

The Windows strict frontend check, simulations and production build passed. The expanded Rust suite passed 37 tests with the same two benchmarks ignored. The injected Finalizing failure retained the staged file for a successful retry. The isolated debug window check and screenshot command both exited 0 using temporary application and WebView2 folders. The capture confirmed embedded assets and recovery after abrupt child process exit. No comparative performance run was made.

The workflow passed local YAML parsing. GitHub Actions and Linux execution remain unverified. The tests skip live browser registration and do not establish real browser compatibility.

## Manual acceptance matrix

Use disposable OS accounts, fresh browser profiles, temporary destinations and authorized local fixtures. For every successful transfer verify exactly one copy and compare SHA-256 to the fixture. For a rejected or uncertain offer verify ownership in both applications before retrying.

| Browser | Windows | Ubuntu | Additional checks |
| --- | --- | --- | --- |
| Chrome | Unverified | Unverified | Manifest V3 filename callback, service worker restart, Native Messaging registration |
| Chromium | Unverified | Unverified | Separate browser identity and host discovery, delayed filename decision |
| Firefox | Unverified | Unverified | Blocking response interception, repeated navigation and download fallback |

For each row follow [BROWSERS.md](../BROWSERS.md). Exercise GET, POST, redirects, changed identity, private and session-dependent downloads, offline host, expiration, keep, cancel, later, duplicate offers, lost replies, failed cancellation and restarts before and after approval. Simulations cannot establish real event timing.

On each OS check the manual batch sequence in README, interactive progress windows, folder selection, notification delivery and activation, tray exit and restart. Exercise physical disk exhaustion, permissions, unsupported no-replace moves and interrupted writes on disposable volumes. Verify Windows Zone.Identifier and failure on volumes without alternate streams. Check Linux file permissions, D-Bus and the actual desktop compositor. Benchmarks remain optional.

## Release gate

Require green Windows and Linux workflow runs including release builds and graphical checks, then record live browser and physical filesystem results before advancing to queue management. Local results alone do not close the milestone.
