# Hyper browser integration

Open Hyper once under the account that uses the browser. Settings reports per-user native host registration. Keep the executable in a stable location. Reopen Hyper after moving it. The browser toolbar button checks both installation and desktop availability.

## Install and use

- Chrome or Chromium: enable developer mode in Extensions and load the chrome folder unpacked. Use the supplied manifest key unchanged.
- Firefox: load firefox/manifest.json temporarily through about:debugging for local testing. Normal permanent installations require a signed add-on. The existing Firefox extension ID remains stable.
- Select the Hyper toolbar button. Turn on confirmation for matching downloads, save the rules, or use the existing Send link to Hyper menu. An empty inclusion list accepts all eligible extensions. Exclusions take priority. A site rule also excludes its subdomains.
- Automatic handoff is off by default. The browser starts first. If Hyper cannot be reached or the transfer has already finished, leave it in the browser. Closing the offer or choosing Cancel resumes a paused browser transfer. If a browser is forcibly terminated, inspect its download list for a paused transfer.
- Use Download now while Hyper is open or Download later to save a paused job. If the final acknowledgment fails after the browser hands off, check Review in Hyper before retrying.
- The picker shows the current default destination. Change the default in Hyper settings. Context links may not have a known size until a server responds.

## Privacy and recovery

Hyper requests no access to the browser cookie store, page contents or saved passwords. For authenticated GET links, use a signed URL or explicitly provide a site-issued, download-only cookie for one exact HTTPS URL. Do not supply login credentials. Authorization expires within an hour. The optional same-origin referrer excludes query parameters and fragments. Headers are dropped on redirects. Sessions, POST requests, private browsing, blob URLs, streaming media and DRM workflows should stay in the browser.

Use Refresh download link on a stopped job, save the new URL and optional authorization, then resume. The original link remains in encrypted history. Reuse requires the same effective resource URL, strong ETag, file length and verified checkpoint hashes. A change of signed URL may require a full restart. Copy URL deliberately places the current full URL on the system clipboard.

The dev.hyper host is installed alongside previous registrations, without removing other applications' files or settings. Reload the new extension after upgrading. Windows protects the local history key with DPAPI. Linux uses a private user key file. Keep the history database and its adjacent key together. These do not protect against another process running as the same user.
