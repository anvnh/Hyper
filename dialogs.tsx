import React, { useEffect, useState } from "react";
import { Folder, X } from "lucide-react";
import { Button } from "./button";
import { chooseDirectory } from "./api";
import type { Job, Options, ProgressSettings } from "./types";
export function Directory({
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
              const folder = await chooseDirectory();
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
export function Confirm({
  job,
  cancelDownload = false,
  accept,
  close,
}: {
  job: Job;
  cancelDownload?: boolean;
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
      <h2 className="font-semibold text-lg">{cancelDownload ? "Cancel this download?" : "Permanently delete this file?"}</h2>
      <p className="my-3 font-medium break-all">{job.name}</p>
      <p className="break-all text-slate-600 text-sm">{job.directory}</p>
      <p className="my-3 text-slate-600 text-sm">
        {cancelDownload ? "Hyper will discard the partial file. To continue later, pause instead." :
          "This cannot be undone. The history entry will stay in Hyper."}
      </p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" disabled={pending} onClick={close}>
          {cancelDownload ? "Go back" : "Keep file"}
        </Button>
        <Button
          disabled={pending}
          className="bg-red-700 hover:bg-red-800"
          onClick={async () => {
            setPending(true);
            await accept();
          }}
        >
          {cancelDownload ? "Cancel download" : "Delete file"}
        </Button>
      </div>
    </dialog>
  );
}
export function Preferences({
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
  function field(key: Exclude<keyof Options, "progress" | "categories">, title: string, min: number, max: number) {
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
        <label className="flex justify-between gap-2 items-center text-sm">
          Confirmation timeout
          <select value={draft.confirmation_timeout} onChange={e => edit({ ...draft, confirmation_timeout: Number(e.target.value) })}>
            {[30, 60, 120, 300, 0].map(n => <option key={n} value={n}>{n ? n + " seconds" : "No timeout"}</option>)}
          </select>
        </label>
        <p className="text-xs text-slate-500">No timeout applies to manual links. Intercepted downloads return to the browser after 60 seconds with this option.</p>
        <div>
          <div className="text-sm mb-1">Default download folder</div>
          <Directory value={directory} change={choose} placeholder={folder} />
        </div>
        <details className="text-sm">
          <summary className="cursor-pointer font-semibold text-teal-700">Category folders</summary>
          <p className="mt-2 text-xs text-slate-500">Leave a folder blank to use the default download folder.</p>
          {["General", "Programs", "Compressed", "Disk Images", "Documents", "Music", "Video", "Images"].map(key => (
            <div key={key} className="mt-2 grid grid-cols-[94px_1fr] items-center gap-2" role="group" aria-label={key}>
              <span>{key}</span>
              <Directory value={draft.categories[key] ?? ""} placeholder={directory || folder}
                change={path => edit({ ...draft, categories: { ...draft.categories, [key]: path } })} />
            </div>
          ))}
        </details>
        <fieldset className="border-t pt-3 space-y-2">
          <legend className="pr-3 font-semibold">Progress windows</legend>
          {([
            ["show", "Show when a download starts or resumes"],
            ["alwaysOnTop", "Always on top"],
            ["closeOnComplete", "Close automatically after completion"],
            ["rememberBounds", "Remember window size and position"],
          ] as [keyof ProgressSettings, string][]).map(([key, text]) => (
            <label className="flex items-center gap-2 text-sm" key={key}>
              <input type="checkbox" className="accent-teal-700" checked={draft.progress[key]}
                onChange={e => edit({ ...draft, progress: { ...draft.progress, [key]: e.target.checked } })} />
              {text}
            </label>
          ))}
        </fieldset>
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
export function RefreshLink({job,close,save,error}:{job:Job,close:()=>void,save:(arg:unknown)=>Promise<boolean>,error:string}){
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
