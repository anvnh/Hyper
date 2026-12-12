# Hyper engineering guide

## Boundaries

* The Rust package and Node package share this directory. build.rs runs browser tests and Vite, generates icons from the licensed SVG and invokes Tauri. Ship the embedded custom protocol build.
* main owns process mode, the desktop lock, window, tray and scheduler. ipc is the command boundary. history supplies display-only pages and Tauri Channel events. React state is managed in hooks.ts. Keep transfer logic out of UI components.
* scheduler owns worker claims and joins. engine plans ranges and writes bytes. network owns request policy, limits and retries. publish verifies and moves files. management handles user actions and cleanup.
* database owns the SQLite schema and persisted transitions. vault protects job contents. bridge validates native frames. registration binds browser identities. Keep both browser implementations and manifests in sync.

## Invariants

1. Hold the database lock before the worker registry when both are required. Never hold a blocking mutex across await. Join cancelled workers before reuse. The scheduler is the sole owner of claims.
2. Keep FULL synchronization. Flush and sync bytes before recording segment hashes. Verify exact HTTP ranges and lengths, strong validators, resource identity and stored segment hashes. Preserve the final independent SHA-256 check.
3. Persist Finalizing before the no-replace move, including any collision rename. Apply the Windows internet label before publishing. Never overwrite an existing destination or delete changed user content.
4. Accept only bounded, validated native messages. Do not log URLs, tokens, authorization data or headers. Avoid credential collection. Keep any explicitly authorized metadata scoped to its origin. Never add secrets to the history projection or extension local storage.
5. Browser automation must fail back to the browser on ambiguous eligibility. Never cancel before durable acceptance. Keep crash-ambiguous jobs in Review. Do not treat a missing native reply as success.
6. Keep the existing profile location, browser identities and encrypted envelope compatible. Migrate additively in transactions, use serde defaults for new fields and test re-opening old data. Write job data and its indexed scheduling fields together via save. Increment the row revision on each save. Keep search labels and names out of plaintext indexes.

## Changes and tests

Prefer small Rust modules, explicit errors, idiomatic rustfmt and narrow TypeScript props. Avoid UI polling for history and keep progress payloads bounded by active transfers. Extend smoke.rs for loopback and recovery scenarios and browser-test.cjs for handoff state changes. Use isolated temporary files and synthetic credentials only.

Run npm ci, npm run test:browser, cargo fmt --check, cargo check, cargo clippy, cargo test and cargo build --release. See README.md for desktop testing and BENCHMARK.md for performance methodology. Test both supported platforms and all three real browsers before claiming compatibility. Report blocked tests separately.
