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

Cancelling a download or removing unfinished downloads from history asks for confirmation before discarding partial files. Removing history keeps completed files. Deleting a completed file requires a matching saved SHA-256 checksum. For older entries without a checksum, inspect the file and delete it manually if appropriate.

Hyper limits each segmented download to 65,536 segments to bound memory use. This also applies when reopening saved segments. If a plan exceeds that limit, the download fails and Hyper keeps its partial file.

## Batch downloads

1. Choose **Batch downloads** beside **Add download**. Paste one HTTP or HTTPS URL per line or click **Paste from clipboard** to append links. The limit is 500 unique valid links and 1 MiB of UTF-8 input. Blank lines and surrounding whitespace are ignored. Correct invalid lines or choose **Remove invalid**. The first copy of each exact link wins. Different query strings remain separate, even for identical filenames. History is never merged.
2. Choose **Review downloads**. Select, deselect or remove files. The line number and source site identify each entry without showing private query parameters. Type an override to fix a filename or leave it blank to allow the server to supply one. Review makes no network requests. Size and type remain unknown until transfer.
3. Choose **Configure**. **Category folders** uses the proposed or edited extension and falls back to the default folder. **Common destination** overrides every folder. Check the displayed paths, which stay assigned even if Settings changes. Pick or type a queue (initially **Main**). **Start now** uses the normal concurrency limits. **Download later** saves paused jobs for Resume. **Schedule** takes a future local date and time and survives restart.

Choose **Add** with the selected count to confirm. Hyper saves all selected jobs in one encrypted history transaction. A failed submission adds no jobs, although newly created folders may remain. If the reply is lost, check history before submitting another batch. Existing files are kept and colliding names receive numbered suffixes.

## Settings

Choose **Settings** in the sidebar to open the resizable Settings window. Choosing it again brings the same window forward. **General** summarizes the draft. **Downloads** controls the default folder, global speed and simultaneous transfers. **Connection** covers parallel requests, timeouts and retries. **Browser Integration** shows host registration at startup and the offer timeout. **Categories** routes new files by extension. **Progress Windows**, **Notifications** and **Appearance** control window behavior, alerts and theme. **About** lists the version, platform, project link and icon credits.

**Apply** saves your edits and keeps Settings open. **OK** saves and closes. **Cancel** discards only unapplied edits. Escape and the window close button ask before discarding edits. **Restore defaults** updates the draft and asks before clearing custom category folders. Apply or OK commits the reset. History, queues, files and individual transfer settings stay intact.

Only edited fields are saved. If two windows edit the same field, the last saved edit wins. The completion dialog checkbox stays synchronized with Settings. Theme, global speed and always-on-top changes take effect on save. The scheduler uses the new concurrency limit when starting work and checks the shared origin limit for new requests. Per-file connections, timeouts and retries apply on start or resume. Changing folders affects new downloads only. Explicit destinations take priority over category folders, which inherit the default when blank.

## Progress windows

Hyper opens a native progress window when the scheduler starts or resumes a download. Close the window to keep downloading in the background. Double-click the transfer or choose **Show progress** from its menu to reopen it. Reopening focuses the existing window if it is already open. **Settings → Progress windows** controls automatic opening, always on top, closing after completion, and remembering each window’s size and position. Automatic opening, automatic closing and remembering bounds are enabled by default.

The source shows only the site origin. Expand **Transfer details** for the recent speed graph, active HTTP requests and individual segments. Hover over a segment to see its byte counts. While downloading, received bytes include data still being buffered. During **Pausing**, Hyper flushes each range to disk and saves its byte count and SHA-256 hash. **Paused** means all workers have stopped. Both windows show the saved total. On resume, Hyper checks the effective URL, size, strong ETag and saved hashes before requesting each range’s remaining bytes. If the server cannot support safe resume, both windows explain that you must restart from the beginning.

The gauge controls the limit for this file in KiB/s across all its connections. Zero clears this limit. The global speed limit still applies. **Cancel** asks for confirmation before discarding the partial file. Completed downloads offer **Open file** and **Open folder**.

## Completion and appearance

After Hyper verifies the SHA-256 digest and publishes the file, **Download complete** shows the final name, size and folder. Duration covers a single continuous transfer through publication and is omitted when saved work was reused. Use **Open file** or **Open folder** to open the destination. Closing either window leaves the history entry intact. When the completion dialog appears, it closes the matching progress window. If dialogs are disabled or a dialog cannot open, the progress window closes only when automatic closing is enabled. Manually reopened progress windows stay open. Up to three completion windows appear at once, with additional downloads waiting for a window to close.

**Settings → Notifications** controls completion dialogs, completion notifications and failure notifications separately. By default Hyper shows a dialog for success and sends a desktop notification for failure. **Don’t show this dialog again** disables future dialogs and clears waiting dialogs. Desktop notifications use Windows notifications or the Linux desktop’s freedesktop notification service. When supported, **View download** opens progress while Hyper is running. The operating system controls notification delivery and presentation.

Choose **System**, **Light** or **Dark** in **Settings → Appearance**. Saving updates all Hyper windows. System follows the desktop appearance reported by the webview.

## Browser integration

Reload the unpacked extension when updating Hyper. Eligible browser downloads open a **Download file** window with an editable name, category, destination and queue. Configure **Settings → Categories** to route files by extension. Choose **Download later** for a paused job. Closing the window or choosing **Keep in browser** lets the browser continue. **Cancel** stops the download.

Native host registration does not establish a live browser connection. **No timeout** keeps manual offers open. Intercepted downloads still return to the browser after 60 seconds with this option, and browser APIs may release a held request earlier. Expiry lets the browser continue without Hyper starting or cancelling the transfer.

Load the chrome directory as an unpacked extension in Chrome or Chromium. Firefox developers can load firefox/manifest.json temporarily from about:debugging. Distribution may require signing. Open the extension toolbar to check connectivity, configure exclusions or bypass a transfer. Manual Send link to Hyper works without automatic interception.

Automatic offers are opt-in and require optional site access to observe responses. They require a recent matching GET with a strong ETag and known size, plus an independent anonymous check. Hyper resolves metadata asynchronously and validates the resource at handoff. To keep the next download in the browser, enable the one-time bypass before clicking the link. Firefox holds eligible attachment and binary download responses at headers, before a download entry exists. Chromium creates an entry first. Hyper holds filename determination during the handoff, and the canceled entry can remain visible. See BROWSERS.md for automatic mode and fallback details. A public GET redirect chain can qualify when the extension observes the same request through to the HTTPS mirror and Hyper verifies that mirror directly. The extension briefly waits for the browser to populate an unknown file size. Open the toolbar popup after a download to see the last decision without storing its URL. Unrecognized or sensitive query parameters, private browsing, POST, unverified redirects, responses showing session dependence and ambiguous or missing response evidence are left in the browser. The browser APIs do not expose a universal download-to-request identifier. Correlation is conservative but imperfect. Servers that change after acceptance can cause a visible failure. Never supply account passwords or general session cookies. Use only a single, explicitly authorized download-specific ticket with a manual HTTPS request.

After interruption check the browser and Hyper's Review entries before restarting. If Hyper accepted a handoff and the browser confirmed cancellation, a pending commit can replay on startup. If ownership is ambiguous Hyper leaves the staged job for review. The extension cannot recover storage cleared by the user.

## Verification

Run the debug binary with `--test-confirmation-windows` to exercise simultaneous Tauri windows in a temporary profile. The test closes one offer, submits the other through the embedded page, checks the loopback download, progress and completion windows, switches themes across open windows and verifies the completion opt-out. It checks Settings navigation, validation, Apply, Cancel and OK while a download is active or completing. It also backs out of bulk removal and confirms cancellation of two scheduled downloads.

Run the following checks from the repository root with stable Rust and Node.js 24 LTS.

```sh
npm ci
npm run typecheck
npm run test:browser
npm run build
cargo fmt --check
cargo check --locked
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

The frontend CI job runs the simulations through `npm run build`, which runs them before Vite. Cargo also calls that script from `build.rs`. The Windows and Ubuntu jobs run the Rust checks, then build the debug binary with `cargo build --locked` for a separate automated window check using WebView2 or WebKitGTK under Xvfb with D-Bus.

In a disposable OS account, run the debug binary with `--screenshot check.png` for loopback checks, migration tests and a window capture. This mode creates the profile directory even though its database is in memory. See [stabilization results and manual checks](docs/STABILIZATION.md) for browser, filesystem and desktop requirements and [BENCHMARK.md](BENCHMARK.md) for measurement limits.

To exercise the desktop in isolation, run a debug build with `--test-progress-windows`. It uses a temporary history and download directory and skips the tray and browser registration. On Windows, use a separate `WEBVIEW2_USER_DATA_FOLDER` for a parallel test session to avoid a runtime conflict with an existing instance. Add two test downloads, close and reopen their windows, pause one, and confirm the other continues. Check the speed limit, the cancel confirmation, and the completed-file actions. Use disposable test files only.

The **--test-confirmation-windows** check also submits two loopback downloads through the batch dialog, including validation, selection, back navigation, double submission prevention and simultaneous completions.

### Manual batch check

1. Use a disposable OS account and the normal desktop build so history survives restart. In a temporary directory containing only a large test file named `sample.bin`, run `python -m http.server 8765 --bind 127.0.0.1`. Set concurrency to two, enable progress and completion windows, and set a low speed limit so transfers stay visible.
2. Open **Batch downloads**. Paste `http://127.0.0.1:8765/sample.bin?n=1` twice, then separate lines for the same path with `?n=2`, `?n=3`, `?n=4` and `bad-link`. Expect four distinct links, one duplicate and one invalid line. Remove invalid lines. Check deselect, select all, rename and back navigation. Clear the override. The server should still have no requests.
3. Pick a fresh common folder and a queue, then **Start now**. Check that at most two jobs run together. Clear the speed limit. Verify four distinct files with matching checksums, numbered names and at most three completion windows. Close one to see the waiting completion. Reopen a completed transfer from history.
4. Submit two links with **Download later** and category folders. Resume just one. Schedule another batch several minutes ahead. Change the default folder, quit through the tray and reopen Hyper. Verify the untouched paused job, queue, original destinations and scheduled start. Repeat the dialog review under Light, Dark and System, including keyboard navigation at minimum window size.

For live acceptance tests use separate browser profiles and an authorized test site. Check successful GET, POST, redirects, session and one-use downloads, an offline host, duplicate offers and browser restarts before and after approval. Verify exactly one saved file and compare its SHA-256 against the source on each platform. Simulated tests cannot verify real browser event timing or OS registration.
