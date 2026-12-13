# Hyper browser integration

Open Hyper once under the account that uses the browser. Settings reports per-user native host registration. Keep the executable in a stable location. Reopen Hyper after moving it. The browser toolbar button checks both installation and desktop availability.

## Install and use

- Chrome or Chromium: enable developer mode in Extensions and load the chrome folder unpacked. Use the supplied manifest key unchanged.
- Firefox: load firefox/manifest.json temporarily through about:debugging for local testing. Normal permanent installations require a signed add-on. The existing Firefox extension ID remains stable.
- Enable interception in the toolbar and save the rules. Excluded sites include subdomains. Enable automatic downloading separately to skip confirmation while Hyper is running. Both settings default to off.
- The native Hyper prompt times out for handoff after 60 seconds. Choose Download now, Download later or Cancel. If Hyper is closed, a confirmed file can queue for next launch. Cancel stops the download in both Hyper and the browser, without creating a Hyper job. Closing the native dialog has the same effect. To let the browser download a file instead, save the one-time bypass in the toolbar before clicking the link. Hyper verifies the anonymous resource once after approval and records it before cancellation. A missing or unexpected cancellation acknowledgement can leave a Review entry. Check both applications before retrying after a crash.
- Send link to Hyper uses the native dialog. Advanced link options opens the separate extension form for manual renaming and explicitly authorized metadata. Public query parameters such as download, version, arch and filename are supported. Authentication parameters, ambiguous requests and unverified redirects stay in the browser.
- The picker shows the current default destination. Change the default in Hyper settings. Context links may not have a known size until a server responds.

## When the browser creates a download entry

Firefox uses [blocking onHeadersReceived](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/API/webRequest/onHeadersReceived) with webRequestBlocking. On an eligible top-level HTTP(S) navigation, Firefox waits for the extension's promise before handing the response to its downloader. Hyper can recognize an explicit attachment or a binary archive or disk image, including an ISO served as application/octet-stream with no Content-Disposition. A URL suffix alone is insufficient. Inline documents, subframes and unknown file types do not trigger an early prompt.

While the response is held, there is **no Firefox download entry**. The server may already have sent data to the network stack. If the user chooses Hyper, the host checks the final URL anonymously against the strong ETag and exact length and durably accepts the job. For a handoff, the extension cancels the request only after that acceptance. A matching Firefox cancellation event releases the job from Review. Choosing Cancel drops the held response immediately without preparing a job. A bypass, missing native reply, timeout or failed check lets Firefox use the original response. The extension consumes the response evidence once so the resulting download does not trigger another prompt.

For other responses Firefox can still offer a verified download when a DownloadItem is created. That path can show an entry and receive bytes first. If the extension cannot establish a public GET, the browser keeps control.

Chrome, Chromium and Edge running ordinary Manifest V3 extensions [cannot wait for an asynchronous webRequest decision](https://developer.chrome.com/docs/extensions/reference/api/webRequest). A [declarative rule](https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#once_a_response_is_received) that blocked or redirected a response would discard the original response before Hyper confirmed acceptance. Hyper instead classifies headers as they arrive and uses the first of [onCreated and onDeterminingFilename](https://developer.chrome.com/docs/extensions/reference/api/downloads#event-onDeterminingFilename) to start a single handoff. It pauses the item and holds filename determination to prevent completion while the prompt and verification run. Cancel stops the matching browser item. If the host is unavailable or verification fails, Hyper releases the original filename and resumes the browser. **A Chromium download entry already exists** and can remain marked canceled. Bytes may arrive before the pause.

## Check the timing

Use a clean profile with interception enabled and automatic approval off. Serve a public, uncached ISO over HTTP(S) with a strong ETag, Content-Length and application/octet-stream. Try both a plain link and a link with the download attribute, then repeat with an explicit attachment. Monitor downloads.onCreated and downloads.search while the prompt is open and after choosing Download later. Check for one paused job in Hyper and no browser file. Repeat with Cancel and check that neither a browser file nor a Hyper job is created. Firefox should have no download entry on the early path. Chromium can show a canceled entry. Repeat with a mismatched ETag on the verification request and check for one complete browser file matching the source hash and no second prompt.

## Privacy and recovery

Hyper requests no access to the browser cookie store, page contents or saved passwords. For authenticated GET links, use a signed URL or explicitly provide a site-issued, download-only cookie for one exact HTTPS URL. Do not supply login credentials. Authorization expires within an hour. The optional same-origin referrer excludes query parameters and fragments. Headers are dropped on redirects. Sessions, POST requests, private browsing, blob URLs, streaming media and DRM workflows should stay in the browser.

Use Refresh download link on a stopped job, save the new URL and optional authorization, then resume. The original link remains in encrypted history. Reuse requires the same effective resource URL, strong ETag, file length and verified checkpoint hashes. A change of signed URL may require a full restart. Copy URL deliberately places the current full URL on the system clipboard.

The dev.hyper host is installed alongside previous registrations, without removing other applications' files or settings. Reload the new extension after upgrading. Windows protects the local history key with DPAPI. Linux uses a private user key file. Keep the history database and its adjacent key together. These do not protect against another process running as the same user.
