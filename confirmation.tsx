import React from "react";
import { createRoot } from "react-dom/client";
import { ArrowDownToLine, Globe, Clock, Download } from "lucide-react";
import { Button } from "./button";
import { Directory } from "./dialogs";
import { useConfirmation } from "./hooks";
import { fileType } from "./fileType";
import { fmt } from "./utils";
import "./style.css";

function ConfirmationWindow() {
  const { offer, details, name, setName, extension, category, setCategory, directory, setPath,
    showUrl, reveal, copied, copyUrl, queue, setQueue, error, seconds, pending, decide } = useConfirmation();
  if (!offer) return <p role="status" className="p-6">{error || "Loading download…"}</p>;
  const size = offer.size ?? details?.size;
  const unknown = details === undefined ? "Checking…" : "Unknown";
  const type = fileType(extension, details?.mime, unknown);
  const resume = details?.resumable == null ? unknown : details.resumable ? "Supported" : "Restart required";
  const disabled = pending || seconds === 0;
  return (
    <form autoComplete="off" className="transfer-window"
      onSubmit={e => { e.preventDefault(); void decide("now"); }}
      onKeyDown={e => {
        if (e.nativeEvent.isComposing || e.repeat) return;
        const key = e.key.toLowerCase();
        const choice = key === "escape" ? "dismiss"
          : e.ctrlKey && key === "enter" ? "now"
          : e.altKey && key === "l" ? "later"
          : e.altKey && key === "b" && offer.intercepted ? "browser"
          : e.altKey && key === "c" ? "cancel" : null;
        if (choice) { e.preventDefault(); void decide(choice); }
      }}>
      <div className="p-5 flex-1 space-y-4">
        <header className="flex items-center gap-3">
          <div className="p-3 bg-teal-50 text-teal-800 rounded-xl"><ArrowDownToLine className="w-6 h-6" /></div>
          <div className="min-w-0 flex-1">
            <h1 className="font-semibold tracking-tight text-lg">Download file</h1>
            <div className="flex items-center gap-1 text-slate-600 text-xs">
              <Globe className="w-3.5 h-3.5" /><span className="truncate" title={offer.site}>From {offer.site}</span>
            </div>
          </div>
          <div className="flex items-center gap-1 text-slate-500 text-xs tabular-nums" title="Time remaining to confirm">
            <Clock className="w-4 h-4" />{seconds === null ? "No timeout" : seconds + "s left"}
          </div>
        </header>
        <section className="rounded-xl border bg-white shadow-sm p-4">
          <div className="flex items-center gap-2 text-xs text-slate-600">
            <span className="mr-auto font-medium">Download URL</span>
            <Button type="button" className="h-7 px-2" variant="ghost" aria-expanded={showUrl}
              onClick={() => reveal(!showUrl)}>{showUrl ? "Show less" : "View URL"}</Button>
            <Button type="button" className="h-7 px-2" variant="outline" onClick={copyUrl}>
              {copied ? "Copied" : "Copy URL"}
            </Button>
          </div>
          <div dir="ltr" tabIndex={0} className={showUrl ? "max-h-28 overflow-auto break-all" : "truncate"}>{offer.url}</div>
          {offer.redacted && <small>Private parameters hidden. Copy URL includes the original link.</small>}
          <dl aria-live="polite" className="mt-3 border-t pt-3 grid grid-cols-[1.3fr_1fr_1fr] gap-3 text-sm">
            {[["File type", type], ["Total size", size == null ? unknown : fmt(size)], ["Resume", resume]].map(([label, value]) =>
              <div className="min-w-0" key={label}>
                <dt className="text-xs text-slate-500">{label}</dt>
                <dd className="font-semibold truncate mt-1" title={value}>{value}</dd>
              </div>)}
          </dl>
        </section>
        <fieldset disabled={disabled} className="space-y-3 text-sm">
          <label className="block">File name
            <input className="w-full mt-1" value={name} onChange={e => setName(e.target.value)}
              autoFocus required placeholder="Enter a file name" />
          </label>
          <div className="grid grid-cols-2 gap-3">
            <label>Category
              <select className="w-full mt-1" value={category} onChange={e => setCategory(e.target.value)}>
                {offer.rules.map(([label]) => <option key={label}>{label}</option>)}
              </select>
            </label>
            <label>Queue
              <input className="w-full mt-1" list="queues" value={queue} required maxLength={128}
                onChange={e => setQueue(e.target.value)} />
              <datalist id="queues">{offer.queues.map(q => <option key={q} value={q} />)}</datalist>
            </label>
          </div>
          <div>
            <div className="mb-1">Save in</div>
            <Directory value={directory} change={setPath} placeholder="Choose a destination folder" />
          </div>
        </fieldset>
        {error && <p role="alert" className="text-red-700 text-sm">{error}</p>}
      </div>
      <footer className="border-t bg-white px-5 py-3">
        <div className="flex gap-2 justify-end flex-wrap">
          {offer.intercepted && <Button type="button" className="mr-auto px-2 text-teal-700" variant="ghost"
            title="Keep in browser (Alt+B)" disabled={disabled} onClick={() => decide("browser")}>Keep in browser</Button>}
          <Button type="button" className="px-2" variant="ghost" disabled={disabled}
            title="Cancel download (Alt+C)" onClick={() => decide("cancel")}>Cancel</Button>
          <Button type="button" className="px-3" variant="outline" disabled={disabled}
            title="Download later (Alt+L)" onClick={() => decide("later")}>Download later</Button>
          <Button type="submit" className="px-3" disabled={disabled} title="Start download (Ctrl+Enter)">
            <Download />Start download
          </Button>
        </div>
        <p className="text-xs text-slate-500 mt-2">
          {offer.intercepted ? "Esc or timeout keeps the file in your browser. Cancel stops the download." :
            "Esc closes this offer. Download later saves a paused download in Hyper."}
        </p>
      </footer>
    </form>
  );
}

createRoot(document.getElementById("root")!).render(<ConfirmationWindow />);
