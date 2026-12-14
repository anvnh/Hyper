import React, { useEffect, useRef } from "react";
import { createRoot } from "react-dom/client";
import {
  Settings2, Download, Network, Globe, FolderTree, PanelsTopLeft, Bell, Palette, Info,
  Folder, Package, FileArchive, Disc, FileText, Music, Film, Image, RotateCcw, ExternalLink,
  Monitor, Sun, Moon,
} from "lucide-react";
import { action } from "./api";
import { Button } from "./button";
import { Directory } from "./dialogs";
import { useSettings } from "./hooks";
import { limits, timeouts } from "./preferences";
import attribution from "./icons/ATTRIBUTION.txt?raw";
import "./style.css";

const sections = [
  ["General", Settings2, "A summary of your download preferences."],
  ["Downloads", Download, "Choose where new downloads go and how they share bandwidth."],
  ["Connection", Network, "Per-file settings, timeouts and retries apply when a download starts or resumes."],
  ["Browser Integration", Globe, "Manage download offers from your browser."],
  ["Categories", FolderTree, "Route new downloads by file extension. A destination you choose for a file takes priority."],
  ["Progress Windows", PanelsTopLeft, "Control individual download windows without interrupting transfers."],
  ["Notifications", Bell, "Choose which events need your attention."],
  ["Appearance", Palette, "Choose the theme for all Hyper windows."],
  ["About", Info, "Application information and credits."],
] as const;
type Section = typeof sections[number][0];
const icons: Record<string, typeof Folder> = {
  Programs: Package, Compressed: FileArchive, "Disk Images": Disc, Documents: FileText,
  Music, Video: Film, Images: Image,
};
const logo = new URL("./icons/hyper.svg", import.meta.url).href;

function SettingsWindow() {
  const { data, draft, edit, dirty, pending, load, errors, error, warn, prompt, ask, close, save } = useSettings();
  const [page, select] = React.useState<Section>("General");
  const modal = useRef<HTMLDialogElement>(null);
  useEffect(() => { if (prompt) modal.current?.showModal(); }, [prompt]);
  if (!data || !draft) return <main className="p-6 space-y-4">
    {error ? <><p role="alert" className="text-error">{error}</p>
      <Button onClick={load}>Retry</Button> <Button variant="outline" onClick={close}>Cancel</Button>
    </> : <p role="status">Loading settings…</p>}
  </main>;

  function focus(key: string) {
    select(key.startsWith("categories.") ? "Categories" : key === "confirmation_timeout"
      ? "Browser Integration" : ["directory", "rate", "concurrent"].includes(key) ? "Downloads" : "Connection");
    requestAnimationFrame(() => document.querySelector<HTMLElement>(
      '[data-setting="' + key + '"] :is(input,select)')?.focus());
  }
  const issue = (key: string) => errors[key] &&
    <p role="alert" className="text-error text-xs mt-1">{errors[key]}</p>;
  const number = (key: keyof typeof limits, label: string, hint = "", unit = "") => {
    const [min, max] = limits[key];
    return <div data-setting={key}>
      <label className="setting-row">
        <span>{label}{hint && <small>{hint}</small>}</span>
        <span className="flex gap-2 items-center">
          <input aria-label={label} aria-invalid={!!errors[key]} type="number" min={min} max={max} required
            className="w-28 text-right tabular-nums" value={Number.isNaN(draft[key]) ? "" : draft[key]}
            onChange={e => { const value = e.target.valueAsNumber; edit(d => ({ ...d, [key]: value })); }} />
          {unit && <span className="text-muted">{unit}</span>}
        </span>
      </label>
      {issue(key)}
    </div>;
  };
  const check = <G extends "progress" | "notifications">(group: G, key: keyof typeof draft[G], label: string, hint: string) => {
    const values = draft[group];
    return <label className="flex gap-3 items-start cursor-pointer">
      <input type="checkbox" className="mt-1 w-4 h-4 shrink-0" checked={Boolean(values[key])}
        onChange={e => { const checked = e.target.checked; edit(d => ({ ...d, [group]: { ...d[group], [key]: checked } })); }} />
      <span>{label}<small>{hint}</small></span>
    </label>;
  };
  const categoryCount = Object.values(draft.categories).filter(v => v.trim()).length;
  const reset = () => edit(data.defaults);
  const waits = errors.retries || errors.backoff ? [] :
    Array.from({ length: draft.retries }, (_, i) => draft.backoff * 2 ** i);

  return <div className="settings h-screen flex flex-col overflow-hidden">
    <div className="flex flex-1 min-h-0">
      <nav aria-label="Settings" className="w-56 shrink-0 overflow-y-auto border-r bg-sidebar p-3">
        <div className="flex gap-2.5 items-center px-3 pt-2 pb-5 text-lg font-semibold">
          <img src={logo} width="30" height="30" className="brand-icon rounded-lg" alt="" />Settings
        </div>
        {sections.map(([name, Icon]) => <Button key={name} variant="ghost"
          aria-current={page === name ? "page" : undefined} onClick={() => select(name)}
          className={"w-full justify-start gap-3 px-3 mb-1 " + (page === name ? "bg-selected text-accent" : "text-muted")}>
          <Icon />{name}
        </Button>)}
      </nav>
      <main key={page} className="min-w-0 flex-1 overflow-y-auto px-6 py-6">
        <h1 className="text-xl font-semibold tracking-tight">{page}</h1>
        <p className="text-muted mt-1 mb-5">{sections.find(([name]) => name === page)?.[2]}</p>
        <fieldset disabled={pending} className="min-w-0 space-y-5">
          {page === "General" && <>
            <section>
              <h2>Download defaults</h2>
              <div><small>Save new files in</small><p className="break-all mt-1">{draft.directory}</p></div>
              <div className="setting-row">Global speed limit <b>{draft.rate ? draft.rate + " KiB/s" : "Unlimited"}</b></div>
              <div className="setting-row">Concurrent downloads <b>{draft.concurrent}</b></div>
              <div className="setting-row">Custom category folders <b>{categoryCount} of {data.rules.length}</b></div>
              <Button variant="outline" onClick={() => select("Downloads")}>Edit download settings</Button>
            </section>
            <section>
              <h2>Window behavior</h2>
              <p>Closing a progress window keeps the download running. Reopen it by double-clicking the transfer.</p>
              <p className="text-muted">Use Progress Windows and Notifications to choose what appears when downloads start or finish.</p>
            </section>
          </>}
          {page === "Downloads" && <>
            <section data-setting="directory">
              <h2>Default download folder</h2>
              <Directory label="Default download folder" value={draft.directory} placeholder={data.defaults.directory}
                change={directory => edit(d => ({ ...d, directory }))} />
              {issue("directory")}
              <small>Applies to new downloads without a custom or category folder. Existing files and queued destinations stay where they are.</small>
            </section>
            <section>
              <h2>Transfer limits</h2>
              {number("rate", "Global speed limit", "Shared across active downloads. Use 0 for unlimited speed.", "KiB/s")}
              {number("concurrent", "Concurrent downloads", "Run 1–32 downloads at a time. Lowering this limit lets active transfers finish.")}
            </section>
          </>}
          {page === "Connection" && <>
            <section>
              <h2>Parallel connections</h2>
              {number("connections", "Connections per file", "Parallel requests for a single download. More connections may not increase speed.")}
              {number("maximum", "Maximum per file", "The ceiling for one file, from 1 to 32.")}
              {number("origin", "Maximum per origin", "New requests share this limit across downloads from the same server origin (1–32).")}
              <small>Set the number of simultaneous downloads in Downloads.</small>
            </section>
            <section>
              <h2>Timeouts</h2>
              {number("connect", "Connection timeout", "", "seconds")}
              {number("read", "Read timeout", "", "seconds")}
            </section>
            <section>
              <h2>Retries</h2>
              {number("retries", "Retry attempts", "Use 0 to disable retries, or choose up to 5.")}
              {number("backoff", "Initial retry delay", "", "seconds")}
              <p className="text-accent text-sm" aria-live="polite">{waits.length ? "Delays in seconds · " + waits.join(" → ")
                : draft.retries === 0 ? "Automatic retries off" : ""}</p>
              <small>Hyper respects longer delays requested by servers and may reduce parallel connections after errors.</small>
            </section>
          </>}
          {page === "Browser Integration" && <>
            <section>
              <h2>Native Messaging</h2>
              <div className="setting-row">Registration at startup <strong>{data.registration || "Unknown"}</strong></div>
              <small>Registration alone does not confirm a live connection. Check the extension toolbar in Chrome, Chromium or Firefox.</small>
            </section>
            <section data-setting="confirmation_timeout">
              <label className="setting-row">Confirmation timeout
                <select value={draft.confirmation_timeout} onChange={e => { const value = Number(e.target.value); edit(d => ({ ...d, confirmation_timeout: value })); }}>
                  {timeouts.map(t => <option key={t} value={t}>{t ? t + " seconds" : "No timeout"}</option>)}
                </select>
              </label>
              {issue("confirmation_timeout")}
              <p>No timeout keeps manual offers open. Intercepted downloads still have a 60-second fallback.</p>
              <small>When time expires, the browser takes over. Hyper does not start or cancel the transfer. Browser limits may release a request sooner.</small>
            </section>
            <section><h2>Extension preferences</h2>
              <p>Manage interception rules, site permissions, bypass settings and automatic approval in your browser extension.</p>
            </section>
          </>}
          {page === "Categories" && <section>
            {data.rules.map(([name, extensions]) => {
              const Icon = icons[name] ?? Folder;
              const path = draft.categories[name] ?? "";
              const change = (value: string) => edit(d => ({ ...d, categories: { ...d.categories, [name]: value } }));
              return <div key={name} data-setting={"categories." + name} className="category-path">
                <div className="flex items-center gap-2"><Icon className="text-accent" /><b>{name}</b>
                  <span className="ml-auto text-xs text-muted">{path.trim() ? "Custom folder" : "Inherits default"}</span></div>
                <small>{extensions || "All other file types"}</small>
                <div className="grid grid-cols-[minmax(0,1fr)_auto] gap-2 mt-2">
                  <Directory label={name + " folder"} value={path} placeholder={draft.directory} change={change} />
                  <Button variant="outline" disabled={!path} onClick={() => change("")} aria-label={"Use default for " + name}
                    title="Use default folder" className="px-3"><RotateCcw /></Button>
                </div>
                {issue("categories." + name)}
              </div>;
            })}
          </section>}
          {page === "Progress Windows" && <>
            <section>
              {check("progress", "show", "Show progress automatically", "Open a window when a download starts or resumes.")}
              {check("progress", "alwaysOnTop", "Always on top", "Keep progress windows above other windows.")}
              {check("progress", "closeOnComplete", "Close automatically after completion", "Applies when completion dialogs are disabled or cannot open.")}
              {check("progress", "rememberBounds", "Remember window size and position", "Restore each download’s window when you reopen it.")}
            </section>
            <section><h2>After a successful download</h2>
              <p>A completion dialog closes its matching progress window when it appears. Manually reopened completed windows stay open.</p>
              <small>Failed, paused, cancelled and finalizing transfers stay open.</small>
            </section>
          </>}
          {page === "Notifications" && <>
            <section><h2>Completion dialog</h2>
              {check("notifications", "dialog", "Show the download completion dialog", "Open the file or reveal it in its folder. Turning this off also clears waiting dialogs.")}
            </section>
            <section><h2>Desktop notifications</h2>
              {check("notifications", "completed", "Notify when a download completes", "Send a notification after the file is verified and saved.")}
              {check("notifications", "failed", "Notify when a download fails", "Send a notification if the transfer fails.")}
              <small>Delivery and appearance depend on your operating system’s notification settings.</small>
            </section>
          </>}
          {page === "Appearance" && <section>
            <h2>Theme</h2>
            <div className="grid grid-cols-3 gap-3" role="radiogroup" aria-label="Theme">
              {([["system", Monitor], ["light", Sun], ["dark", Moon]] as const).map(([theme, Icon]) =>
                <label key={theme} className={"cursor-pointer rounded-lg border py-5 flex flex-col items-center gap-3 " +
                  (draft.theme === theme ? "bg-selected text-accent" : "bg-app")}>
                  <Icon className="w-7 h-7" />
                  <span className="capitalize flex items-center gap-2">
                    <input type="radio" name="theme" value={theme} checked={draft.theme === theme}
                      onChange={() => edit(d => ({ ...d, theme }))} />{theme}
                  </span>
                </label>)}
            </div>
            <small>System follows your desktop’s light or dark appearance. Apply or OK updates all open windows.</small>
          </section>}
          {page === "About" && <>
            <section>
              <div className="flex items-center gap-3">
                <img src={logo} width="48" height="48" className="brand-icon rounded-xl" alt="" />
                <div><h2>Hyper</h2><small>Download Manager</small></div>
              </div>
              <div className="setting-row">Version <b>{data.version}</b></div>
              <div className="setting-row">Platform <span>{data.os === "windows" ? "Windows" : data.os === "linux" ? "Linux" : data.os} · {data.arch}</span></div>
              <Button variant="outline" onClick={() => action("repository").catch(e => warn(String(e)))}>
                <ExternalLink />View project on GitHub
              </Button>
            </section>
            <section><h2>Third-party notices</h2>
              <p className="whitespace-pre-wrap text-muted text-xs leading-5 break-words">{attribution}</p>
            </section>
          </>}
        </fieldset>
      </main>
    </div>
    <footer className="shrink-0 border-t bg-surface px-5 py-3">
      {error && <p role="alert" className="text-error mb-2 max-h-16 overflow-auto break-all">{error}</p>}
      <div className="flex gap-2 items-center">
        <Button variant="ghost" disabled={pending} onClick={() => categoryCount ? ask("restore") : reset()}>
          <RotateCcw />Restore defaults
        </Button>
        <span className="ml-auto text-xs text-muted" role="status">{pending ? "Saving…" : dirty ? "Unsaved changes" : ""}</span>
        <Button disabled={pending} onClick={() => save(true, focus)}>OK</Button>
        <Button variant="outline" disabled={pending} onClick={close}>Cancel</Button>
        <Button variant="outline" disabled={pending || !dirty} onClick={() => save(false, focus)}>Apply</Button>
      </div>
    </footer>
    {prompt && <dialog ref={modal} aria-labelledby="prompt-title" onCancel={() => ask(undefined)}
      className="rounded-xl p-6 shadow-xl w-[420px]">
      <h2 id="prompt-title">{prompt === "restore" ? "Restore defaults?" : "Discard unsaved changes?"}</h2>
      <p className="text-muted my-4">{prompt === "restore"
        ? "This clears custom category folders in your draft. Apply or OK saves the defaults. Existing downloads keep their destinations."
        : "Changes you already applied will be kept."}</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" onClick={() => ask(undefined)}>Go back</Button>
        <Button onClick={() => { ask(undefined); if (prompt === "restore") reset(); else void close(); }}>
          {prompt === "restore" ? "Restore defaults" : "Discard"}
        </Button>
      </div>
    </dialog>}
  </div>;
}

createRoot(document.getElementById("root")!).render(<SettingsWindow />);
