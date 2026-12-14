import React from "react";
import { createRoot } from "react-dom/client";
import { AlertCircle, CheckCircle2, ExternalLink, Folder, ShieldCheck } from "lucide-react";
import { Button } from "./button";
import { useCompletion } from "./hooks";
import { fileType } from "./fileType";
import { eta, fmt } from "./utils";
import "./style.css";

function CompletionWindow() {
  const { file, show, pending, error, run } = useCompletion();
  const extension = file?.name.split(".").slice(1).at(-1) ?? "";
  return (
    <main className="transfer-window" onKeyDown={e => {
      if (e.key === "Escape") void run("close");
    }}>
      <div className="flex-1 p-5 space-y-4">
        {file ? <>
          <header className="flex items-center gap-3">
            {file.available ? <div className="bg-success-soft text-success rounded-xl p-3">
              <CheckCircle2 className="w-6 h-6" />
            </div> : <AlertCircle className="text-warning w-6 h-6" />}
            <div>
              <h1 className="text-lg font-semibold tracking-tight">{file.available ? "Download complete" : "File unavailable"}</h1>
              {file.available ? <p role="status" className="flex items-center gap-1 text-success text-xs font-medium">
                <ShieldCheck className="w-4 h-4" /> File saved · SHA-256 verified
              </p> : <p role="alert" className="text-warning">The file was moved, deleted or changed.</p>}
            </div>
          </header>
          <section className="bg-surface border rounded-xl shadow-sm p-4 space-y-3">
            <h2 className="text-base font-semibold break-all">{file.name}</h2>
            <dl className="flex gap-5 flex-wrap text-sm">
              <div>
                <dt className="text-xs text-muted">File type</dt>
                <dd>{fileType(extension, null, extension ? extension.toUpperCase() + " file" : "File")}</dd>
              </div>
              <div>
                <dt className="text-xs text-muted">Size</dt>
                <dd title={file.size.toLocaleString() + " bytes"}>{fmt(file.size)}</dd>
              </div>
              {file.seconds !== null && <div>
                <dt className="text-xs text-muted">Duration</dt>
                <dd>{file.seconds < 1 ? "Under 1s" : eta(file.seconds)}</dd>
              </div>}
            </dl>
            <div className="border-t pt-3">
              <div className="text-xs text-muted">Saved in</div>
              <p className="break-all">{file.directory}</p>
            </div>
          </section>
        </> : !error && <p role="status">Loading download…</p>}
      </div>
      <footer className="bg-surface border-t px-5 py-3 space-y-3">
        {error && <p role="alert" className="text-error break-words">{error}</p>}
        <label className="flex items-center gap-2 text-sm">
          <input type="checkbox" disabled={pending} checked={!show}
            onChange={e => run("showDialog", !e.target.checked)} />
          Don’t show this dialog again
        </label>
        <div className="flex flex-wrap justify-end gap-2">
          <Button variant="ghost" autoFocus disabled={pending} onClick={() => run("close")}>Close</Button>
          <Button variant="outline" disabled={!file || pending} onClick={() => run("folder")}><Folder />Open folder</Button>
          <Button disabled={!file?.available || pending} onClick={() => run("open")}><ExternalLink />Open file</Button>
        </div>
      </footer>
    </main>
  );
}

createRoot(document.getElementById("root")!).render(<CompletionWindow />);
