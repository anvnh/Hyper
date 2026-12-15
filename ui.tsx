import React, { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { action } from "./api";
import { useHistory } from "./hooks";
import type { Job, Menu } from "./types";
import { Directory, Confirm, RefreshLink } from "./dialogs";
import { BatchDialog } from "./BatchDialog";
import { TransferRow } from "./TransferRow";
import { speedText, busy, canPause, canResume, canCancel, needsConfirmation, tabs } from "./utils";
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
  ListPlus,
} from "lucide-react";
import { Button } from "./button";
// @ts-ignore CSS is loaded by the bundler; TypeScript has no declaration for it.
import "./style.css";
const hyperIcon = new URL("./icons/hyper.svg", import.meta.url).href;
function App() {
  const [batch, showBatch] = useState(false);
  const [refresh,editLink]=useState<Job|null>(null);
  const [expanded, expand] = useState(false);
  const [rename, setRename] = useState(""),
    [directory, setDirectory] = useState("");
  const [selected, mark] = useState<number[]>([]),
    [menu, popup] = useState<Menu | null>(null);
  const [confirm, ask] = useState<{ op: "delete" | "cancel" | "remove"; jobs: Job[] } | null>(null),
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
  const [tab, select] = useState(0),
    [url, link] = useState(""),
    [query, search] = useState(""),
    [at, date] = useState(""),
    [queue, group] = useState("Main"),
    [error, warn] = useState(""),
    [clip, monitor] = useState(false);
  const { data, call, navigate } = useHistory(tab, query, warn);
  useEffect(() => { navigate(0); mark([]); }, [tab, query, navigate]);
  useEffect(() => {
    if (!clip) return;
    let prev = "";
    const id = setInterval(async () => {
      try {
        let x = await action<string>("clip");
        if (x && x !== prev) link((old) => old || x);
        prev = x;
      } catch {}
    }, 1600);
    return () => clearInterval(id);
  }, [clip]);
  const rows = data.jobs;
  const chosen = rows.filter((j) => selected.includes(j.id));
  const focus = menu && rows.find((j) => j.id === menu.id);
  const groupMenu = focus && chosen.length > 1 && selected.includes(focus.id);
  const all = rows.length > 0 && chosen.length === rows.length;
  const toggle = React.useCallback((id: number) => {
    mark((ids) =>
      ids.includes(id) ? ids.filter((v) => v !== id) : [...ids, id],
    );
  }, []);
  const act = React.useCallback(async (op: string, list: Job[], confirmed = false) => {
    popup(null);
    if (!list.length) return;
    const one = list[0];
    if (op === "progress") {
      try { await action("progress", one.id); } catch (error) { warn(String(error)); }
      return;
    }
    if(op==="refresh"){warn("");editLink(one);return}
    if (!confirmed && needsConfirmation(op, list)) {
      ask({ op, jobs: list });
      return;
    }
    if (op === "delete") {
      await call("delete", { id: one.id, confirmed });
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
  }, [call]);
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
            "rounded-md px-3 py-2 text-left hover:bg-hover " +
            (destructive ? "text-error" : "text-primary")
          }
        >
          {title}
        </button>
      );
    }
    return (
      <>
        {single && option("progress", "Show progress", () => true)}
        {single && option("open", "Open file", (j) => j.status === "Complete")}
        {single && option("folder", "Open containing folder", () => true)}
        {single && option("refresh", "Refresh download link…", j=>canResume(j)||j.status.startsWith("Failed"))}
        {single && option("copy", "Copy download URL", () => true)}
        {option("pause", "Pause", canPause)}
        {option("resume", list.some(j => canResume(j) && j.resumable === false)
          ? list.some(j => canResume(j) && j.resumable !== false) ? "Resume or restart" : "Restart"
          : "Resume", canResume)}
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
      {batch && <BatchDialog queues={data.queues} close={() => showBatch(false)} added={count => {
        showBatch(false);
        select(0);
        search("");
        mark([]);
        navigate(0);
        warn("");
        tell(count === 1 ? "1 download added" : count + " downloads added");
        void call();
      }} />}
      {refresh&&<RefreshLink job={refresh} error={error} save={arg=>call("refresh",arg)} close={()=>{editLink(null);warn("")}}/>}
      {confirm && (
        <Confirm
          {...confirm}
          close={() => ask(null)}
          accept={async () => {
            await act(confirm.op, confirm.jobs, true);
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
            top: Math.max(6, Math.min(menu.y, window.innerHeight - 370)),
          }}
          className="fixed z-50 w-60 flex flex-col p-2 bg-elevated border rounded-xl shadow-xl"
        >
          <span className="px-3 py-2 truncate text-xs font-semibold text-muted">
            {groupMenu ? chosen.length + " selected" : focus.name}
          </span>
          {actions(groupMenu ? chosen : [focus])}
        </div>
      )}
      {notice && (
        <div
          role="status"
          className="fixed bottom-6 right-6 bg-notice text-on-notice px-4 py-3 rounded-lg z-40"
        >
          {notice}
        </div>
      )}
      <aside className="w-52 shrink-0 bg-sidebar border-r flex flex-col p-4">
        <div className="flex items-center gap-3 text-2xl font-bold tracking-tight px-2 my-4">
          <img
            src={hyperIcon}
            className="brand-icon rounded-xl"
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
                (i === tab ? "bg-selected text-accent" : "text-muted")
              }
            >
              <Icon />
              {x}
              <span className="ml-auto text-xs">
                {data.counts[i] ?? 0}
              </span>
            </Button>
          );
        })}
        <small className="mt-3 px-3 font-bold tracking-widest">QUEUES</small>
        {data.queues.map((q) => (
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
              void action("openSettings").catch(e => warn(String(e)));
            }}
          >
            <Settings2 />
            Settings
          </Button>
          <label className="flex items-center gap-2 mb-5">
            <Clipboard />
            Clipboard
            <input
              className="ml-auto accent-accent"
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
          <span className="flex gap-2 items-center text-accent font-semibold">
            <Download />
            {speedText(
              Object.values(data.speeds).reduce((sum, n) => sum + n, 0),
            )}
          </span>
        </div>
        <form
          className="bg-surface rounded-xl border shadow-sm p-4 mb-7"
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
          <div className="flex flex-wrap gap-2">
            <input
              className="flex-1 min-w-[145px]"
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
            <Button type="button" variant="outline" onClick={() => {
              if (batch) document.getElementById("batch-title")?.focus();
              else showBatch(true);
            }}>
              <ListPlus />Batch downloads
            </Button>
          </div>
          <div className="mt-3 flex flex-wrap gap-2 items-center text-muted text-xs">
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
          <div className="mt-3 text-xs text-muted">
            <button
              type="button"
              aria-expanded={expanded}
              onClick={() => expand(!expanded)}
              className="flex items-center gap-1 font-medium text-accent"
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
          {error && <p className="text-error mt-3">{error}</p>}
        </form>
        <div className="flex items-center justify-between mb-3">
          <h2 className="font-semibold text-base">Transfers · {data.total}</h2>
          {data.pages > 1 && <div className="flex items-center gap-2 text-xs">
            <Button variant="ghost" disabled={!data.page} onClick={() => { mark([]); navigate(data.page - 1); }}>Previous</Button>
            {data.page + 1} / {data.pages}
            <Button variant="ghost" disabled={data.page + 1 >= data.pages} onClick={() => { mark([]); navigate(data.page + 1); }}>Next</Button>
          </div>}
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
          <div className="flex flex-wrap items-center px-3 py-1 mb-2 bg-selected rounded-lg text-xs">
            <b className="mr-auto text-accent">{chosen.length} selected</b>
            {actions(chosen, true)}
            <button title="Clear selection" onClick={() => mark([])}>
              <X />
            </button>
          </div>
        )}
        <section className="bg-surface border rounded-xl overflow-hidden">
          <div className="flex px-5 py-3 border-b bg-app text-xs font-semibold text-muted">
            <input
              aria-label="Select all visible downloads"
              className="mr-3 accent-accent"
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
              <span className="rounded-full p-4 bg-selected text-accent mb-2">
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
          {rows.map(j => (
            <TransferRow key={j.id} j={j} rate={data.speeds[j.id] || 0}
              selected={selected.includes(j.id)} toggle={toggle} popup={popup} act={act} />
          ))}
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

