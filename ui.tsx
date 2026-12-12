import React, { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import {
  Download,
  Inbox,
  Clock,
  Pause,
  Play,
  CheckCircle2,
  Clipboard,
  Folder,
  Plus,
  Search,
  ArrowDownToLine,
  ListFilter,
  Gauge,
  Settings2,
  X,
  ChevronDown,
  AlertCircle,
  ListOrdered,
  MoreHorizontal,
  RotateCw,
  Loader2,
} from "lucide-react";
import { Button } from "./button";
// @ts-ignore CSS is loaded by the bundler; TypeScript has no declaration for it.
import "./style.css";
const hyperIcon = new URL("./icons/hyper.svg", import.meta.url).href;
type Job = {
  directory: string;
  id: number;
  url: string;
  name: string;
  status: string;
  done: number;
  size: number;
  queue: string;
  at: number;
};
type Options = {
  origin: number;
  connections: number;
  maximum: number;
  concurrent: number;
  retries: number;
  backoff: number;
  connect: number;
  read: number;
};
type Model = {
  nativeStatus?: string;
  settings?: Options;
  speeds: Record<number, number>;
  jobs: Job[];
  rate: number;
  folder: string;
  shot: boolean;
};
const speedText = (n: number) =>
  n >= 2 ** 30
    ? (n / 2 ** 30).toFixed(2) + " GB/s"
    : n >= 2 ** 20
      ? (n / 2 ** 20).toFixed(2) + " MB/s"
      : (n / 1024).toFixed(1) + " KB/s";
function eta(seconds: number) {
  const n = Math.ceil(seconds);
  if (n < 60) return n + "s";
  if (n < 3600) return Math.floor(n / 60) + "m " + (n % 60) + "s";
  return Math.floor(n / 3600) + "h " + Math.floor((n % 3600) / 60) + "m";
}
const fmt = (n: number) =>
  n >= 2 ** 30
    ? (n / 2 ** 30).toFixed(2) + " GB"
    : n >= 1048576
      ? (n / 1048576).toFixed(1) + " MB"
      : n >= 1024
        ? (n / 1024).toFixed(1) + " KB"
        : n + " B";
const tabs = [
  "All downloads",
  "Active",
  "Scheduled",
  "Paused",
  "Completed",
  "Failed",
  "Queued",
];
const match = (j: Job, i: number) =>
  [
    true,
    ["Downloading", "Finalizing"].includes(j.status),
    j.status === "Queued" && j.at > Date.now() / 1000,
    ["Paused", "Held"].includes(j.status),
    j.status === "Complete",
    j.status.startsWith("Failed"),
    j.status === "Queued" && j.at <= Date.now() / 1000,
  ][i];
let shooting = false;
function Directory({
  value,
  change,
  placeholder,
}: {
  value: string;
  change: (v: string) => void;
  placeholder: string;
}) {
  const [error, fail] = useState("");
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-2">
        <input
          aria-label="Destination folder"
          className="w-full text-sm"
          value={value}
          placeholder={placeholder}
          onChange={(e) => change(e.target.value)}
        />
        <Button
          type="button"
          variant="outline"
          className="px-3"
          title="Choose folder"
          onClick={async () => {
            try {
              const folder = await invoke<string | null>("choose_directory");
              if (folder) change(folder);
              fail("");
            } catch (e) {
              fail(String(e));
            }
          }}
        >
          <Folder />
        </Button>
      </div>
      {error && <p className="text-red-700">{error}</p>}
    </div>
  );
}
const busy = (j: Job) =>
  ["Finalizing", "Removing", "Cancelling"].includes(j.status);
const canPause = (j: Job) => ["Downloading", "Queued"].includes(j.status);
const canResume = (j: Job) => ["Paused", "Held", "Review"].includes(j.status);
const canCancel = (j: Job) =>
  !busy(j) && !["Complete", "Deleted", "Cancelled"].includes(j.status);
function explain(status: string) {
  const message = status.replace(/^Failed · /, "");
  const detail: Record<string, string> = {
    "401": "Sign in or request a new link",
    "403": "Access denied or link expired",
    "404": "File not found",
    "410": "File no longer available",
    "429": "Too many requests. Retry later",
    "503": "Server temporarily unavailable",
  };
  const code = message.match(/^HTTP (\d+)/)?.[1];
  if (code && detail[code]) return detail[code] + " (" + code + ")";
  if (/timed out|timeout/i.test(message))
    return "Connection timed out. Check your network and retry.";
  if (/error sending request/.test(message))
    return "Could not reach the server. Check the link and your connection.";
  return message;
}
type Menu = { x: number; y: number; id: number };
function Confirm({
  job,
  accept,
  close,
}: {
  job: Job;
  accept: () => Promise<void>;
  close: () => void;
}) {
  const ref = React.useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState(false);
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  return (
    <dialog
      ref={ref}
      onCancel={close}
      className="w-[430px] rounded-xl p-6 shadow-xl backdrop:bg-slate-900/30"
    >
      <h2 className="font-semibold text-lg">Permanently delete this file?</h2>
      <p className="my-3 font-medium break-all">{job.name}</p>
      <p className="break-all text-slate-600 text-sm">{job.directory}</p>
      <p className="my-3 text-slate-600 text-sm">
        This cannot be undone. The history entry will stay in Hyper.
      </p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" disabled={pending} onClick={close}>
          Keep file
        </Button>
        <Button
          disabled={pending}
          className="bg-red-700 hover:bg-red-800"
          onClick={async () => {
            setPending(true);
            await accept();
          }}
        >
          Delete file
        </Button>
      </div>
    </dialog>
  );
}
function Preferences({
  nativeStatus,
  initial,
  folder,
  close,
  save,
  error,
}: {
  nativeStatus?: string;
  initial: Options;
  folder: string;
  close: () => void;
  save: (o: Options & { directory: string }) => Promise<boolean>;
  error: string;
}) {
  const [directory, choose] = useState(folder);
  const [draft, edit] = useState(initial);
  const dialog = React.useRef<HTMLDialogElement>(null);
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  function field(key: keyof Options, title: string, min: number, max: number) {
    return (
      <label className="flex items-center justify-between gap-3 text-sm">
        {title}
        <input
          className="w-20 py-1.5 text-right tabular-nums"
          type="number"
          required
          min={min}
          max={max}
          step="1"
          value={Number.isNaN(draft[key]) ? "" : draft[key]}
          onChange={(e) => edit({ ...draft, [key]: e.target.valueAsNumber })}
        />
      </label>
    );
  }
  const waits = Array.from(
    { length: Math.min(5, draft.retries || 0) },
    (_, i) => draft.backoff * 2 ** i,
  );
  return (
    <dialog
      ref={dialog}
      onCancel={close}
      aria-label="Download settings"
      className="w-[460px] max-h-[92vh] rounded-2xl p-0 text-slate-800 shadow-xl backdrop:bg-slate-900/30"
    >
      <form
        className="p-6 space-y-3"
        onSubmit={async (e) => {
          e.preventDefault();
          if (await save({ ...draft, directory })) close();
        }}
      >
        <div className="flex justify-between items-center">
          <h2 className="font-semibold text-xl">Download settings</h2>
          <button type="button" aria-label="Close" onClick={close}>
            <X />
          </button>
        </div>
        <p className="text-xs text-slate-500">
          Changes apply when a download starts or resumes.
        </p>
        <p className="text-xs text-teal-700">
          Browser integration · {nativeStatus || "Checking host registration…"}
          <span className="block text-slate-500">Use the extension toolbar to check the connection and set interception rules.</span>
        </p>
        <div>
          <div className="text-sm mb-1">Default download folder</div>
          <Directory value={directory} change={choose} placeholder={folder} />
        </div>
        {field("connections", "Connections per file", 1, draft.maximum || 32)}
        {field("maximum", "Connection ceiling per file (up to 32)", 1, 32)}
        {field("origin", "Connections per origin (up to 32)", 1, 32)}
        {field("concurrent", "Simultaneous downloads", 1, 32)}
        <div className="border-t pt-3">
          {field("retries", "Retry attempts (0–5)", 0, 5)}
        </div>
        {field("backoff", "First retry delay (seconds)", 1, 60)}
        <p className="text-xs text-teal-700">
          {waits.length
            ? "Retry delays in seconds · " + waits.join(" → ")
            : "Automatic retries off"}
        </p>
        {field("connect", "Connection timeout (seconds)", 1, 3600)}
        {field("read", "Read timeout (seconds)", 1, 3600)}
        <p className="text-xs text-slate-500">
          Hyper respects longer server delays and uses fewer connections after
          errors.
        </p>
        {error && (
          <p role="alert" className="text-sm text-red-700">
            {error}
          </p>
        )}
        <div className="flex justify-end gap-2 pt-2">
          <Button type="button" variant="outline" onClick={close}>
            Cancel
          </Button>
          <Button type="submit">Save settings</Button>
        </div>
      </form>
    </dialog>
  );
}
function RefreshLink({job,close,save,error}:{job:Job,close:()=>void,save:(arg:unknown)=>Promise<boolean>,error:string}){
  const ref=React.useRef<HTMLDialogElement>(null)
  const [url,change]=useState(""),[referer,source]=useState(""),[cookie,secret]=useState(""),[authorized,authorize]=useState(false)
  useEffect(()=>{ref.current?.showModal()},[])
  return <dialog ref={ref} onCancel={close} className="w-[470px] max-h-[90vh] rounded-2xl p-6 shadow-xl backdrop:bg-slate-900/30">
    <form className="space-y-3" autoComplete="off" onSubmit={async e=>{
      e.preventDefault()
      if(await save({id:job.id,url,meta:{referer,authorized,cookie:authorized?cookie:""}}))close()
    }}>
      <h2 className="text-xl font-semibold">Refresh download link</h2>
      <p className="break-all text-sm">{job.name} · {job.url}</p>
      <label className="block">New download URL<input className="w-full mt-1" type="password" autoComplete="new-password" required value={url} onChange={e=>change(e.target.value)}/></label>
      <label className="block">Same-origin referrer (optional)<input className="w-full mt-1" type="url" value={referer} onChange={e=>source(e.target.value)}/></label>
      <label className="block text-sm"><input type="checkbox" checked={authorized} onChange={e=>{authorize(e.target.checked);secret("")}}/> Authorize one download cookie for this HTTPS link for up to one hour</label>
      {authorized&&<input className="w-full" placeholder="download_ticket=value" autoComplete="new-password" type="password" required value={cookie} onChange={e=>secret(e.target.value)}/>}
      <p className="text-xs text-slate-600">Replaces previous request details. Use only a download-specific ticket. Hyper checks the file version on resume and restarts if it cannot verify the saved parts.</p>
      {error&&<p role="alert" className="text-red-700">{error}</p>}
      <div className="flex gap-2 justify-end"><Button type="button" variant="outline" onClick={close}>Cancel</Button><Button type="submit">Save as paused</Button></div>
    </form>
  </dialog>
}
function App() {
  const [refresh,editLink]=useState<Job|null>(null);
  const [expanded, expand] = useState(false);
  const [rename, setRename] = useState(""),
    [directory, setDirectory] = useState("");
  const [selected, mark] = useState<number[]>([]),
    [menu, popup] = useState<Menu | null>(null);
  const [confirm, ask] = useState<Job | null>(null),
    [notice, tell] = useState("");
  useEffect(() => {
    if (!menu) return;
    const hide = () => popup(null);
    const key = (e: KeyboardEvent) => {
      if (e.key === "Escape") hide();
    };
    window.addEventListener("click", hide);
    window.addEventListener("scroll", hide, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("click", hide);
      window.removeEventListener("scroll", hide, true);
      window.removeEventListener("keydown", key);
    };
  }, [menu]);
  useEffect(() => {
    if (notice) {
      const id = setTimeout(() => tell(""), 2500);
      return () => clearTimeout(id);
    }
  }, [notice]);
  const [preferences, showPreferences] = useState(false);
  const [data, set] = useState<Model>({
      speeds: {},
      jobs: [],
      folder: "",
      rate: 0,
      shot: false,
    }),
    [tab, select] = useState(0),
    [url, link] = useState(""),
    [query, search] = useState(""),
    [at, date] = useState(""),
    [queue, group] = useState("Main"),
    [error, warn] = useState(""),
    [clip, monitor] = useState(false);
  async function call(op = "list", arg: unknown = null) {
    try {
      if (op !== "list") warn("");
      const d = await invoke<Model>("action", { op, arg });
      set(d);
      if (d.shot && !shooting) {
        shooting = true;
        const { default: snap } = await import("html2canvas");
        for (let i = 0; i < 120; i++)
          await new Promise<void>((r) => setTimeout(r, 16));
        const canvas = await snap(document.body, {
          scale: 1,
          onclone(doc) {
            doc
              .querySelectorAll<HTMLInputElement>("input:not([type=checkbox])")
              .forEach((input: HTMLInputElement) => {
                const rect = input.getBoundingClientRect();
                const label = doc.createElement("div");
                label.className = input.className;
                label.style.cssText =
                  "display:flex;align-items:center;padding:0 10px;border:1px solid #dae4e8;border-radius:8px;width:" +
                  rect.width +
                  "px;height:" +
                  rect.height +
                  "px;color:#526676";
                label.textContent =
                  input.value || input.placeholder || "Choose date and time";
                input.replaceWith(label);
              });
          },
        });
        await invoke("action", {
          op: "shot",
          arg: canvas.toDataURL().split(",")[1],
        });
      }
      return true;
    } catch (e) {
      warn(String(e));
      return false;
    }
  }
  useEffect(() => {
    call();
    let id = setInterval(() => {
      if (!shooting) call();
    }, 800);
    return () => clearInterval(id);
  }, []);
  useEffect(() => {
    if (!clip) return;
    let prev = "";
    const id = setInterval(async () => {
      try {
        let x = await invoke<string>("action", { op: "clip", arg: null });
        if (x && x !== prev) link((old) => old || x);
        prev = x;
      } catch {}
    }, 1600);
    return () => clearInterval(id);
  }, [clip]);
  const rows = data.jobs.filter(
    (j) =>
      match(j, tab) &&
      (j.name + " " + j.queue).toLowerCase().includes(query.toLowerCase()),
  );
  const chosen = rows.filter((j) => selected.includes(j.id));
  const focus = menu && rows.find((j) => j.id === menu.id);
  const groupMenu = focus && chosen.length > 1 && selected.includes(focus.id);
  const all = rows.length > 0 && chosen.length === rows.length;
  function toggle(id: number) {
    mark((ids) =>
      ids.includes(id) ? ids.filter((v) => v !== id) : [...ids, id],
    );
  }
  async function act(op: string, list: Job[]) {
    popup(null);
    if (!list.length) return;
    const one = list[0];
    if(op==="refresh"){warn("");editLink(one);return}
    if (op === "delete") {
      ask(one);
      return;
    }
    const arg = ["folder", "open", "copy", "retry"].includes(op)
      ? one.id
      : list.map((j) => j.id);
    if (await call(op, arg)) {
      if (op === "copy") tell("Download URL copied");
      if (op === "remove") tell("Removed from history. Completed files kept.");
      if (list.length > 1 || op === "remove") mark([]);
    }
  }
  function actions(list: Job[], compact = false) {
    const single = !compact && list.length === 1;
    function option(
      op: string,
      title: string,
      allowed: (j: Job) => boolean,
      destructive = false,
    ) {
      const valid = list.filter(allowed);
      if (!valid.length) return null;
      return (
        <button
          type="button"
          key={op}
          onClick={() => act(op, valid)}
          className={
            "rounded-md px-3 py-2 text-left hover:bg-slate-100 " +
            (destructive ? "text-red-700" : "text-slate-700")
          }
        >
          {title}
        </button>
      );
    }
    return (
      <>
        {single && option("open", "Open file", (j) => j.status === "Complete")}
        {single && option("folder", "Open containing folder", () => true)}
        {single && option("refresh", "Refresh download link…", j=>canResume(j)||j.status.startsWith("Failed"))}
        {single && option("copy", "Copy download URL", () => true)}
        {option("pause", "Pause", canPause)}
        {option("resume", "Resume", canResume)}
        {single &&
          option("retry", "Retry download", (j) =>
            j.status.startsWith("Failed"),
          )}
        {option(
          "cancel",
          compact ? "Cancel" : "Cancel download",
          canCancel,
          true,
        )}
        {option(
          "remove",
          compact ? "Remove" : "Remove from history",
          (j) => !busy(j),
        )}
        {single &&
          option(
            "delete",
            "Delete downloaded file…",
            (j) => j.status === "Complete",
            true,
          )}
      </>
    );
  }
  return (
    <div className="flex min-h-screen">
      {refresh&&<RefreshLink job={refresh} error={error} save={arg=>call("refresh",arg)} close={()=>{editLink(null);warn("")}}/>}
      {confirm && (
        <Confirm
          job={confirm}
          close={() => ask(null)}
          accept={async () => {
            await call("delete", { id: confirm.id, confirmed: true });
            ask(null);
          }}
        />
      )}
      {menu && focus && (
        <div
          role="menu"
          onContextMenu={(e) => e.preventDefault()}
          style={{
            left: Math.max(6, Math.min(menu.x, window.innerWidth - 250)),
            top: Math.max(6, Math.min(menu.y, window.innerHeight - 328)),
          }}
          className="fixed z-50 w-60 flex flex-col p-2 bg-white border rounded-xl shadow-xl"
        >
          <span className="px-3 py-2 truncate text-xs font-semibold text-slate-500">
            {groupMenu ? chosen.length + " selected" : focus.name}
          </span>
          {actions(groupMenu ? chosen : [focus])}
        </div>
      )}
      {notice && (
        <div
          role="status"
          className="fixed bottom-6 right-6 bg-slate-800 text-white px-4 py-3 rounded-lg z-40"
        >
          {notice}
        </div>
      )}
      {preferences && data.settings && (
        <Preferences
          nativeStatus={data.nativeStatus}
          initial={data.settings}
          folder={data.folder}
          error={error}
          close={() => {
            showPreferences(false);
            warn("");
          }}
          save={(options) => call("settings", options)}
        />
      )}
      <aside className="w-52 shrink-0 bg-white border-r flex flex-col p-4">
        <div className="flex items-center gap-3 text-2xl font-bold tracking-tight px-2 my-4">
          <img
            src={hyperIcon}
            width="40"
            height="40"
            alt=""
            title="Solar · Download Square Bold by 480 Design · CC BY 4.0"
          />
          Hyper
        </div>
        <small className="mt-5 mb-2 px-3 font-bold tracking-widest">
          LIBRARY
        </small>
        {tabs.map((x, i) => {
          const Icon = [
            Inbox,
            ArrowDownToLine,
            Clock,
            Pause,
            CheckCircle2,
            AlertCircle,
            ListOrdered,
          ][i];
          return (
            <Button
              key={x}
              variant="ghost"
              onClick={() => {
                select(i);
                mark([]);
              }}
              className={
                "justify-start px-3 gap-3 mb-1 " +
                (i === tab ? "bg-teal-50 text-teal-800" : "text-slate-600")
              }
            >
              <Icon />
              {x}
              <span className="ml-auto text-xs">
                {data.jobs.filter((j) => match(j, i)).length}
              </span>
            </Button>
          );
        })}
        <small className="mt-3 px-3 font-bold tracking-widest">QUEUES</small>
        {Array.from(
          new Set(data.jobs.filter(canCancel).map((j) => j.queue)),
        ).map((q) => (
          <div key={q} className="flex items-center">
            <button
              className="flex-1 truncate text-left pl-3"
              onClick={() => {
                search(q);
                select(0);
              }}
            >
              {q}
            </button>
            <Button
              variant="ghost"
              className="px-1"
              title="Hold queue"
              onClick={() => call("hold", q)}
            >
              <Pause />
            </Button>
            <Button
              variant="ghost"
              className="px-1"
              title="Release queue"
              onClick={() => call("release", q)}
            >
              <Play />
            </Button>
          </div>
        ))}
        <div className="mt-auto pt-3">
          <Button
            variant="ghost"
            className="w-full justify-start gap-2 mb-3 px-0"
            onClick={() => {
              warn("");
              showPreferences(true);
            }}
          >
            <Settings2 />
            Settings
          </Button>
          <label className="flex items-center gap-2 mb-5">
            <Clipboard />
            Clipboard
            <input
              className="ml-auto accent-teal-700"
              type="checkbox"
              checked={clip}
              onChange={(e) => monitor(e.target.checked)}
            />
          </label>
          <label className="flex gap-2 items-center mb-4">
            <Gauge />
            Speed limit
          </label>
          <input
            aria-label="KiB per second"
            className="w-full"
            type="number"
            min="0"
            key={data.rate}
            defaultValue={data.rate}
            onBlur={(e) => call("rate", Number(e.target.value))}
          />
          <small>KiB/s · 0 is unlimited</small>
        </div>
      </aside>
      <main className="flex-1 min-w-0 p-7">
        <div className="flex items-center justify-between mb-6">
          <h1 className="font-semibold text-2xl tracking-tight">{tabs[tab]}</h1>
          <span className="flex gap-2 items-center text-teal-700 font-semibold">
            <Download />
            {speedText(
              Object.values(data.speeds).reduce((sum, n) => sum + n, 0),
            )}
          </span>
        </div>
        <form
          className="bg-white rounded-xl border shadow-sm p-4 mb-7"
          onSubmit={async (e) => {
            e.preventDefault();
            warn("");
            if (
              await call("add", {
                url,
                queue,
                name: rename,
                directory,
                at: at ? Math.floor(new Date(at).getTime() / 1000) : 0,
              })
            ) {
              link("");
              date("");
              setDirectory("");
              setRename("");
              expand(false);
              select(0);
              search("");
              mark([]);
            }
          }}
        >
          <div className="flex gap-3">
            <input
              className="flex-1"
              placeholder="Paste a download link"
              type="url"
              required
              value={url}
              onChange={(e) => link(e.target.value)}
            />
            <Button>
              <Plus />
              {at ? "Schedule" : "Add download"}
            </Button>
          </div>
          <div className="mt-3 flex flex-wrap gap-2 items-center text-slate-500 text-xs">
            <ListFilter />
            Queue
            <input
              className="w-24 p-2"
              required
              value={queue}
              onChange={(e) => group(e.target.value)}
            />
            <Clock />
            Start
            <input
              className="p-2"
              type="datetime-local"
              value={at}
              onChange={(e) => date(e.target.value)}
            />
            {!at && "Now"}
          </div>
          <div className="mt-3 text-xs text-slate-600">
            <button
              type="button"
              aria-expanded={expanded}
              onClick={() => expand(!expanded)}
              className="flex items-center gap-1 font-medium text-teal-700"
            >
              <ChevronDown className={expanded ? "rotate-180" : ""} />
              File name and destination
              {!expanded && (rename || directory) ? " · Custom" : ""}
            </button>
            {expanded && (
              <div className="grid gap-3 mt-3">
                <label>
                  Save as
                  <input
                    className="mt-1 block w-full text-sm"
                    placeholder="Use the original file name"
                    value={rename}
                    onChange={(e) => setRename(e.target.value)}
                  />
                </label>
                <div>
                  Save in
                  <Directory
                    value={directory}
                    change={setDirectory}
                    placeholder={data.folder}
                  />
                </div>
              </div>
            )}
          </div>
          {error && <p className="text-red-700 mt-3">{error}</p>}
        </form>
        <div className="flex items-center justify-between mb-3">
          <h2 className="font-semibold text-base">Transfers · {rows.length}</h2>
          <label className="flex items-center gap-2">
            <Search />
            <input
              className="w-44 p-2 text-xs"
              placeholder="Find file or queue"
              value={query}
              onChange={(e) => search(e.target.value)}
            />
          </label>
        </div>
        {chosen.length > 0 && (
          <div className="flex flex-wrap items-center px-3 py-1 mb-2 bg-teal-50 rounded-lg text-xs">
            <b className="mr-auto text-teal-800">{chosen.length} selected</b>
            {actions(chosen, true)}
            <button title="Clear selection" onClick={() => mark([])}>
              <X />
            </button>
          </div>
        )}
        <section className="bg-white border rounded-xl overflow-hidden">
          <div className="flex px-5 py-3 border-b bg-slate-50 text-xs font-semibold text-slate-500">
            <input
              aria-label="Select all visible downloads"
              className="mr-3 accent-teal-700"
              type="checkbox"
              checked={all}
              disabled={!rows.length}
              onChange={() => mark(all ? [] : rows.map((j) => j.id))}
            />
            <span className="flex-1">File & queue</span>
            <span className="w-[46%]">Progress</span>
            <span className="w-20 text-right">Action</span>
          </div>
          {!rows.length && (
            <div className="flex flex-col items-center justify-center h-60 gap-2">
              <span className="rounded-full p-4 bg-teal-50 text-teal-700 mb-2">
                <ArrowDownToLine className="h-8 w-8" />
              </span>
              <b>
                {query || tab
                  ? "No matching transfers"
                  : "Ready for your first download"}
              </b>
              <small>
                {query || tab
                  ? "Try another view or search."
                  : "Paste a link above to start now or schedule it."}
              </small>
            </div>
          )}
          {rows.map((j) => {
            const finalizing = j.status === "Finalizing",
              active = j.status === "Downloading",
              complete = j.status === "Complete";
            const failed = j.status.startsWith("Failed"),
              paused = ["Paused", "Held"].includes(j.status);
            const scheduled = match(j, 2),
              running = active || j.status === "Queued";
            const label = complete
              ? "Completed"
              : failed
                ? "Failed"
                : paused
                  ? "Paused"
                  : scheduled
                    ? "Scheduled"
                    : j.status;
            const color = complete
              ? "text-green-700"
              : failed
                ? "text-red-700"
                : paused
                  ? "text-amber-700"
                  : active || finalizing
                    ? "text-teal-700"
                    : "text-slate-500";
            const fill = complete
              ? "bg-green-600"
              : failed
                ? "bg-red-600"
                : paused
                  ? "bg-amber-500"
                  : active || finalizing
                    ? "bg-teal-600"
                    : "bg-slate-300";
            const percent =
              complete || finalizing || j.status === "Deleted"
                ? 100
                : j.size
                  ? Math.min(99, Math.floor((100 * j.done) / j.size))
                  : null;
            const rate = data.speeds[j.id] || 0;
            return (
              <div
                key={j.id}
                onContextMenu={(e) => {
                  e.preventDefault();
                  popup({ x: e.clientX, y: e.clientY, id: j.id });
                }}
                onClick={(e) => {
                  if (!(e.target as Element).closest("button,input"))
                    toggle(j.id);
                }}
                className={
                  "flex items-center border-b last:border-0 p-5 " +
                  (selected.includes(j.id) ? "bg-teal-50" : "hover:bg-slate-50")
                }
              >
                <input
                  aria-label={"Select " + j.name}
                  type="checkbox"
                  className="mr-3 accent-teal-700"
                  checked={selected.includes(j.id)}
                  onChange={() => toggle(j.id)}
                />
                <div className="min-w-0 flex-1 pr-4">
                  <div className="truncate font-semibold" title={j.url}>
                    {j.name}
                  </div>
                  <div className="flex items-center flex-wrap gap-1 mt-1 text-xs">
                    <span
                      title={j.status}
                      className={
                        "inline-flex gap-1 items-center font-semibold " + color
                      }
                    >
                      {finalizing && (
                        <Loader2 className="w-4 h-4 animate-spin" />
                      )}
                      {complete && <CheckCircle2 className="w-4 h-4" />}
                      {label}
                    </span>
                    <span className="truncate text-slate-500">· {j.queue}</span>
                  </div>
                  {j.status === "Review" && (
                    <div className="truncate text-teal-700" title={j.url}>
                      {new URL(j.url).hostname}
                    </div>
                  )}
                  {scheduled && (
                    <small>{new Date(j.at * 1000).toLocaleString()}</small>
                  )}
                  {failed && (
                    <div
                      className="text-xs break-words text-red-700"
                      title={j.status}
                    >
                      {explain(j.status)}
                    </div>
                  )}
                </div>
                <div className="w-[46%] text-xs tabular-nums">
                  <div className="flex justify-between gap-1 flex-wrap">
                    <span className="text-slate-600">
                      {fmt(j.done)} / {j.size || complete ? fmt(j.size) : "—"}
                    </span>
                    <strong className={color}>
                      {percent === null ? "—" : percent + "%"}
                    </strong>
                  </div>
                  <div
                    role="progressbar"
                    aria-label={j.name}
                    aria-valuenow={percent ?? undefined}
                    className="h-1.5 overflow-hidden rounded bg-slate-100 mt-2"
                  >
                    <div
                      className={"h-full rounded " + fill}
                      style={{ width: (percent ?? 0) + "%" }}
                    />
                  </div>
                  {active && (
                    <div className="mt-2 flex flex-wrap justify-between gap-1">
                      <span className="font-medium text-teal-700">
                        {speedText(rate)}
                      </span>
                      <span className="text-slate-500">
                        ETA{" "}
                        {rate > 0 && j.size > j.done
                          ? eta((j.size - j.done) / rate)
                          : "—"}
                      </span>
                    </div>
                  )}
                </div>
                <div className="w-20 flex justify-end gap-1">
                  {(running || canResume(j) || failed) && (
                    <Button
                      variant="outline"
                      className="w-8 h-8 p-0"
                      title={failed ? "Retry" : running ? "Pause" : "Resume"}
                      onClick={() =>
                        act(failed ? "retry" : running ? "pause" : "resume", [
                          j,
                        ])
                      }
                    >
                      {failed ? <RotateCw /> : running ? <Pause /> : <Play />}
                    </Button>
                  )}
                  <Button
                    variant="ghost"
                    className="w-8 h-8 p-0"
                    title="Download actions"
                    onClick={(e) => {
                      e.stopPropagation();
                      const rect = e.currentTarget.getBoundingClientRect();
                      popup({
                        x: rect.right - 240,
                        y: rect.bottom + 4,
                        id: j.id,
                      });
                    }}
                  >
                    <MoreHorizontal />
                  </Button>
                </div>
              </div>
            );
          })}
        </section>
        <small className="flex items-center gap-2 mt-4">
          <Folder />
          {data.folder}
        </small>
      </main>
    </div>
  );
}
createRoot(document.getElementById("root")!).render(<App />);
