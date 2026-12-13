import React from "react";
import { createRoot } from "react-dom/client";
import {
  ArrowDownToLine, CheckCircle2, ChevronDown, ChevronLeft, ChevronRight,
  Clock, ExternalLink, Folder, Gauge, Globe, Pause, Play, RotateCw, X,
} from "lucide-react";
import { Button } from "./button";
import { Confirm } from "./dialogs";
import { useProgress, type Sample } from "./hooks";
import type { Progress } from "./types";
import { canCancel, canPause, canResume, eta, explain, fmt, percentDone, percentText, restartNotice, speedText } from "./utils";
import "./style.css";

function SpeedGraph({ samples }: { samples: Sample[] }) {
  const peak = Math.max(0, ...samples.map(s => s.speed));
  const end = samples.at(-1)?.time ?? 0;
  const points = samples.map(s => ({
    x: 480 - (end - s.time) * 480 / 30000,
    y: 76 - (peak ? s.speed / peak * 70 : 0),
  }));
  const line = points.map(({ x, y }) => x.toFixed(1) + "," + y.toFixed(1)).join(" ");
  return (
    <figure className="mt-3">
      <figcaption className="flex justify-between text-xs text-slate-500 mb-2">
        <span>Transfer speed · Last 30 seconds</span>
        <span className="tabular-nums">Peak {speedText(peak)}</span>
      </figcaption>
      <svg className="w-full h-20" viewBox="0 0 480 80" preserveAspectRatio="none"
        role="img" aria-label="Recent download speed">
        <defs>
          <linearGradient id="area" x1="0" y1="0" x2="0" y2="1">
            <stop stopColor="#14b8a6" stopOpacity=".28" />
            <stop offset="1" stopColor="#14b8a6" stopOpacity=".03" />
          </linearGradient>
        </defs>
        {[6, 29, 52, 76].map(y => <path key={y} d={`M0 ${y}H480`} stroke="#e2e8f0" strokeDasharray={y === 76 ? "" : "3 4"} />)}
        {points.length > 0 && <>
          <polygon points={`${points[0].x},76 ${line} 480,76`} fill="url(#area)" />
          <polyline points={line} stroke="#0d9488" strokeWidth="2" strokeLinejoin="round" fill="none" />
          <circle cx="478" cy={points[points.length - 1].y} r="2.5" fill="#0f766e" />
        </>}
      </svg>
    </figure>
  );
}

function Segments({ job, change }: { job: Progress; change: (page: number) => void }) {
  const start = job.page * 48;
  const cells = Math.max(1, job.segments.length);
  const columns = Math.ceil(cells / Math.ceil(cells / 16));
  return (
    <div className="mt-3">
      <div className="flex items-center justify-between gap-2 text-xs mb-2 text-slate-600">
        <span>{job.count === 1 ? "1 segment" : job.count + " segments"}</span>
        {job.pages > 1 && <div className="flex items-center gap-1 tabular-nums">
          <Button className="h-6 px-1" variant="ghost" aria-label="Previous segments"
            disabled={!job.page} onClick={() => change(job.page - 1)}><ChevronLeft /></Button>
          {start + 1}–{start + job.segments.length}
          <Button className="h-6 px-1" variant="ghost" aria-label="Next segments"
            disabled={job.page + 1 >= job.pages} onClick={() => change(job.page + 1)}><ChevronRight /></Button>
        </div>}
        <span>{job.connections} active {job.connections === 1 ? "connection" : "connections"}</span>
      </div>
      <div className="grid gap-1" style={{ gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }}>
        {job.segments.map(([done, size, saved], i) => {
          const label = `Segment ${start + i + 1} · ${fmt(done)} / ${size ? fmt(size) : "Unknown"}${saved ? " · Verified" : ""}`;
          return <div key={i} role="progressbar" title={label} aria-label={label}
            aria-valuenow={size ? Math.floor(done * 100 / size) : undefined}
            className="h-3 overflow-hidden rounded-sm bg-slate-100">
            <div className={saved ? "h-full bg-teal-700" : "h-full bg-teal-400"}
              style={{ width: (size ? Math.min(100, done * 100 / size) : 0) + "%" }} />
          </div>;
        })}
      </div>
      {job.segments.length > 0 && <div className="flex gap-4 mt-2 text-xs text-slate-500">
        <span><i className="inline-block h-2 w-2 rounded-sm bg-teal-700 mr-1" />Verified</span>
        <span><i className="inline-block h-2 w-2 rounded-sm bg-teal-400 mr-1" />Received</span>
        <span><i className="inline-block h-2 w-2 rounded-sm bg-slate-200 mr-1" />Remaining</span>
      </div>}
    </div>
  );
}

function DownloadWindow() {
  const { job, run, error, pending, samples, expanded, expand, confirming, confirm, editing, edit } = useProgress();
  if (!job) return <p role="status" className="p-6">{error || "Loading download…"}</p>;
  const complete = job.status === "Complete";
  const active = job.status === "Downloading";
  const failed = job.status.startsWith("Failed");
  const paused = ["Paused", "Held"].includes(job.status);
  const percent = percentDone(job);
  const remaining = active && job.speed > 0 && job.size > job.done
    ? eta((job.size - job.done) / job.speed) : "—";
  const resume = job.resumable === true ? "Supported" : job.resumable === false ? "Unavailable" : "Unknown";
  const Icon = complete ? CheckCircle2 : paused ? Pause : ArrowDownToLine;
  const ink = failed ? "text-red-700" : paused ? "text-amber-800" : "text-teal-800";
  const tint = failed ? "bg-red-50" : paused ? "bg-amber-50" : "bg-teal-50";
  const limit = job.limit ? job.limit.toLocaleString() + " KiB/s" : "Unlimited";
  return (
    <main className="transfer-window">
      {confirming && <Confirm job={job} cancelDownload close={() => confirm(false)} accept={() => run("cancel")} />}
      <div className="flex-1 p-5 space-y-3">
        <header className="flex items-center gap-3">
          <div className={"rounded-xl p-3 " + tint + " " + ink}><Icon className="w-6 h-6" /></div>
          <div className="min-w-0 flex-1">
            <h1 className="text-lg font-semibold truncate tracking-tight" title={job.name}>{job.name}</h1>
            <p role="status" className={"font-medium text-xs " + ink}>
              {failed ? "Failed" : complete ? "Completed" : job.status}
            </p>
          </div>
          <strong className="text-3xl tracking-tight font-semibold tabular-nums">{percentText(percent)}</strong>
        </header>
        <section className="bg-white border rounded-xl shadow-sm p-4">
          <div className="flex items-center justify-between gap-2 tabular-nums">
            <span className="font-semibold">{fmt(job.done)} <span className="font-normal text-slate-500">of {job.size || complete ? fmt(job.size) : "unknown size"}</span></span>
            <span className="flex items-center gap-1.5 text-xs text-slate-500"><Clock /> ETA {remaining}</span>
          </div>
          <div role="progressbar" aria-label="Download progress" aria-valuenow={percent ?? undefined}
            className="h-2.5 overflow-hidden rounded-full bg-slate-100 mt-3">
            <div className={"h-full rounded-full " + (percent === null && active ? "indeterminate " : "") + (failed ? "bg-red-500" : paused ? "bg-amber-500" : "bg-teal-600")}
              style={{ width: percent === null ? (active ? undefined : "0%") : percent + "%" }} />
          </div>
          <div className="flex items-center justify-between mt-3 tabular-nums">
            <span className="font-semibold text-teal-700">{speedText(job.speed)}</span>
            <span className="text-xs text-slate-500">{complete ? "File saved" : "Resume · " + resume}</span>
          </div>
          {job.resumable === false && <p className="mt-2 text-xs text-amber-800">{restartNotice(job)}</p>}
          {failed && <p className="mt-2 text-sm break-words text-red-700">{explain(job.status)}</p>}
          <div className="mt-3 pt-3 border-t">
            <button className="flex items-center justify-between w-full font-medium text-slate-600"
              aria-expanded={expanded} onClick={() => expand(!expanded)}>
              Transfer details <ChevronDown className={expanded ? "rotate-180" : ""} />
            </button>
            {expanded && <>
              {samples.length > 0 && <SpeedGraph samples={samples} />}
              {complete ? <div className="flex gap-2 text-xs text-teal-700 mt-3"><CheckCircle2 />Transfer complete</div> :
                <Segments job={job} change={page => run("segmentPage", { page })} />}
            </>}
          </div>
        </section>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-xs">
          <dt className="flex gap-2 items-center text-slate-500"><Globe /> Source</dt>
          <dd className="truncate" title={job.url}>{job.url}</dd>
          <dt className="flex gap-2 items-center text-slate-500"><Folder /> Save in</dt>
          <dd className="truncate" title={job.directory}>{job.directory}</dd>
        </dl>
        {error && <p role="alert" className="text-red-700 break-words">{error}</p>}
      </div>
      <footer className="border-t bg-white px-5 py-3">
        {editing && <form className="mb-3 pb-3 border-b" onSubmit={e => {
          e.preventDefault();
          void run("limit", { kib: Number(new FormData(e.currentTarget).get("kib")) });
        }}>
          <label className="text-xs text-slate-600" htmlFor="kib">Speed limit for this file · KiB/s · 0 is unlimited</label>
          <div className="flex gap-2 mt-2">
            <input id="kib" name="kib" className="flex-1" type="number" min="0" max="10000000" step="1"
              autoFocus required defaultValue={job.limit} />
            <Button disabled={pending}>Apply</Button>
            <Button variant="ghost" type="button" aria-label="Close speed limit" onClick={() => edit(false)}><X /></Button>
          </div>
        </form>}
        <div className="flex items-center justify-end gap-2 flex-wrap">
          {complete && <>
            <Button variant="outline" onClick={() => run("folder")}><Folder />Open folder</Button>
            <Button onClick={() => run("open")}><ExternalLink />Open file</Button>
          </>}
          {canCancel(job) && <>
            <Button className="mr-auto px-2 text-slate-600" variant="ghost" title="Speed limit for this download"
              aria-expanded={editing} onClick={() => edit(!editing)}><Gauge /><span className="text-left"><span className="block text-xs text-slate-500">Speed limit</span>{limit}</span></Button>
            <Button variant="outline" disabled={pending} onClick={() => confirm(true)}>Cancel</Button>
          </>}
          {canPause(job) && <Button disabled={pending} onClick={() => run("pause")}><Pause />Pause</Button>}
          {(canResume(job) || failed) && <Button disabled={pending} onClick={() => run(failed ? "retry" : "resume")}>
            {failed ? <RotateCw /> : <Play />}{failed ? "Retry" : job.resumable === false ? "Restart" : "Resume"}
          </Button>}
        </div>
      </footer>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<DownloadWindow />);
