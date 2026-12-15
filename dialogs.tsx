import React, { useEffect, useRef, useState } from "react";
import { Folder } from "lucide-react";
import { Button } from "./button";
import { chooseDirectory } from "./api";
import type { Job } from "./types";
export function Directory({
  value,
  change,
  placeholder,
  label = "Destination folder",
}: {
  value: string;
  change: (v: string) => void;
  placeholder: string;
  label?: string;
}) {
  const [error, fail] = useState("");
  const picker = useRef(0);
  useEffect(() => () => { ++picker.current; }, []);
  return (
    <div className="min-w-0">
      <div className="flex items-center gap-2">
        <input
          aria-label={label}
          className="w-full text-sm"
          value={value}
          placeholder={placeholder}
          onChange={(e) => { ++picker.current; change(e.target.value); }}
        />
        <Button
          type="button"
          variant="outline"
          className="px-3"
          title="Choose folder"
          aria-label={"Choose folder for " + label}
          onClick={async () => {
            const id = ++picker.current;
            try {
              const folder = await chooseDirectory();
              if (id !== picker.current) return;
              if (folder) change(folder);
              fail("");
            } catch (e) {
              if (id === picker.current) fail(String(e));
            }
          }}
        >
          <Folder />
        </Button>
      </div>
      {error && <p className="text-error">{error}</p>}
    </div>
  );
}
export function Confirm({
  jobs,
  op,
  accept,
  close,
}: {
  jobs: Job[];
  op: "delete" | "cancel" | "remove";
  accept: () => Promise<void>;
  close: () => void;
}) {
  const ref = React.useRef<HTMLDialogElement>(null);
  const [pending, setPending] = useState(false);
  const target = jobs.length === 1 ? "this download" : `these ${jobs.length} downloads`;
  const [title, message, button] = {
    cancel: [`Cancel ${target}?`, "Any partial files will be discarded. Pause to continue later.", jobs.length === 1 ? "Cancel download" : "Cancel downloads"],
    remove: [`Remove ${target} from history?`, "Unfinished downloads will stop and their partial files will be discarded. Completed files will be kept.", "Remove from history"],
    delete: ["Permanently delete this file?", "This cannot be undone. The history entry will stay in Hyper.", "Delete file"],
  }[op];
  useEffect(() => {
    ref.current?.showModal();
  }, []);
  return (
    <dialog
      ref={ref}
      aria-labelledby="confirm-title"
      onCancel={close}
      className="w-[430px] rounded-xl p-6 shadow-xl"
    >
      <h2 id="confirm-title" className="font-semibold text-lg">{title}</h2>
      <ul className="my-3 max-h-[32vh] overflow-auto break-all">
        {jobs.map(job => <li key={job.id} className="font-medium">{job.name}
          <p className="text-muted text-sm">{job.directory}</p>
        </li>)}
      </ul>
      <p className="my-3 text-muted text-sm">{message}</p>
      <div className="flex justify-end gap-2">
        <Button variant="outline" disabled={pending} onClick={close}>
          {op === "delete" ? "Keep file" : "Go back"}
        </Button>
        <Button
          disabled={pending}
          className="bg-danger hover:bg-danger-hover"
          onClick={async () => {
            setPending(true);
            await accept();
          }}
        >
          {button}
        </Button>
      </div>
    </dialog>
  );
}
export function RefreshLink({job,close,save,error}:{job:Job,close:()=>void,save:(arg:unknown)=>Promise<boolean>,error:string}){
  const ref=React.useRef<HTMLDialogElement>(null)
  const [url,change]=useState(""),[referer,source]=useState(""),[cookie,secret]=useState(""),[authorized,authorize]=useState(false)
  useEffect(()=>{ref.current?.showModal()},[])
  return <dialog ref={ref} onCancel={close} className="w-[470px] max-h-[90vh] rounded-2xl p-6 shadow-xl">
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
      <p className="text-xs text-muted">Replaces previous request details. Use only a download-specific ticket. Hyper checks the file version on resume and restarts if it cannot verify the saved parts.</p>
      {error&&<p role="alert" className="text-error">{error}</p>}
      <div className="flex gap-2 justify-end"><Button type="button" variant="outline" onClick={close}>Cancel</Button><Button type="submit">Save as paused</Button></div>
    </form>
  </dialog>
}
