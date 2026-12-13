# Hyper

Hyper is a Tauri 2 desktop download manager for Windows and Linux. Rust handles HTTP, scheduling, crash recovery and SQLite. The React and TypeScript interface runs in the system webview.

## Build and launch

Install stable Rust with Cargo, Node.js with npm and the Tauri 2 system prerequisites. Windows needs MSVC C++ build tools, a Windows SDK and WebView2. Linux needs a C/C++ toolchain, pkg-config, GTK 3, WebKitGTK 4.1, OpenSSL, librsvg and AppIndicator development packages.

From this directory run

```sh
npm ci
cargo build --release
```

Run `target/release/hyper-manager.exe` on Windows or `./target/release/hyper-manager` on Linux. Cargo runs the browser tests and bundles the frontend automatically. No development server is needed. Keep the binary in its permanent location and launch once to register the Native Messaging host for that user.

## Download and recover

Paste an HTTP(S) link. Choose a queue and optional start time. Expand File name and destination to customize the target. Settings controls the default folder, parallelism, timeouts and retry policy. A speed limit of zero is unlimited. Right-click a transfer to manage it. Selection applies to the displayed page of up to 50 records. Use search to find names and queues across pages.

A restart rechecks saved segments before reuse. Failed publication can be retried after fixing permissions or freeing space. If neither staged nor final file survives, retry needs a fresh download. A destination must support no-replace publication and, on Windows, the internet safety label. A failed integrity check is never a successful download. Keep the profile and its encryption key together when backing up. Exit through the tray before copying the entire profile, including any SQLite sidecar files. The legacy .brook directory is intentional.

## Browser integration

Load the chrome directory as an unpacked extension in Chrome or Chromium. Firefox developers can load firefox/manifest.json temporarily from about:debugging. Distribution may require signing. Open the extension toolbar to check connectivity, configure exclusions or bypass a transfer. Manual Send link to Hyper works without automatic interception.

Automatic offers are opt-in and require optional site access to observe responses. They require a recent matching GET with a strong ETag and known size, plus an independent anonymous check. Hyper shows its native prompt first and verifies access once before accepting handoff. Cancel stops the download in both applications. To keep the next download in the browser, enable the one-time bypass before clicking the link. Firefox holds eligible attachment and binary download responses at headers, before a download entry exists. Chromium creates an entry first. Hyper holds filename determination during the handoff, and the canceled entry can remain visible. See BROWSERS.md for automatic mode and fallback details. A public GET redirect chain can qualify when the extension observes the same request through to the HTTPS mirror and Hyper verifies that mirror directly. The extension briefly waits for the browser to populate an unknown file size. Open the toolbar popup after a download to see the last decision without storing its URL. Unrecognized or sensitive query parameters, private browsing, POST, unverified redirects, responses showing session dependence and ambiguous or missing response evidence are left in the browser. The browser APIs do not expose a universal download-to-request identifier. Correlation is conservative but imperfect. Servers that change after acceptance can cause a visible failure. Never supply account passwords or general session cookies. Use only a single, explicitly authorized download-specific ticket with a manual HTTPS request.

After interruption check the browser and Hyper's Review entries before restarting. If Hyper accepted a handoff and the browser confirmed cancellation, a pending commit can replay on startup. If ownership is ambiguous Hyper leaves the staged job for review. The extension cannot recover storage cleared by the user.

## Verification

Run `npm run test:browser` for simulated extension APIs, then `cargo fmt --check`, `cargo check`, `cargo clippy`, `cargo test` and `cargo build --release`. Run the debug binary with `--screenshot check.png` for isolated loopback checks, migration tests and a window capture. See BENCHMARK.md for measurement details and limitations.

For live acceptance tests use separate browser profiles and an authorized test site. Check successful GET, POST, redirects, session and one-use downloads, an offline host, duplicate offers and browser restarts before and after approval. Verify exactly one saved file and compare its SHA-256 against the source on each platform. Simulated tests cannot verify real browser event timing or OS registration.
