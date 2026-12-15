import React, { useEffect, useRef } from "react";
import { Clipboard, ListPlus, X } from "lucide-react";
import { Button } from "./button";
import { Directory } from "./dialogs";
import { useBatch } from "./hooks";
import { oversized, route, type BatchPreview, type BatchRow } from "./batch";

const ReviewRow = React.memo(function ReviewRow({ row, preview, common, update, remove, invalid }: {
  row: BatchRow; preview: BatchPreview; common?: string;
  invalid: boolean;
  update: ReturnType<typeof useBatch>["update"]; remove: (url: string) => void;
}) {
  const { category, folder } = route(row.name || row.suggestion, preview);
  return <li className={"flex items-start gap-3 rounded-lg p-3 border " + (row.selected ? "bg-selected" : "bg-surface")}>
    <input className="mt-2" type="checkbox" aria-label={"Select line " + row.line} checked={row.selected}
      onChange={e => update(row.url, { selected: e.target.checked })} />
    <div className="flex-1 min-w-0">
      <div className="flex gap-2 text-xs mb-1">
        <b className="shrink-0">Line {row.line}</b>
        <span className="truncate text-muted" title={row.origin}>{row.origin}</span>
        <span className="ml-auto text-success shrink-0">Valid link</span>
      </div>
      <input className="w-full text-sm" aria-label={"File name for line " + row.line} aria-invalid={invalid}
        value={row.name} placeholder={row.suggestion} title={row.suggestion}
        onChange={e => update(row.url, { name: e.target.value })} />
      {invalid && <div className="text-error text-xs">Correct this file name or clear it to use the suggestion.</div>}
      <div className="mt-1 text-xs break-all">{category} · {common ?? folder}</div>
      {row.repeats > 0 && <small>{row.repeats} later {row.repeats === 1 ? "copy" : "copies"} excluded</small>}
    </div>
    <Button variant="ghost" className="px-2 h-8" aria-label={"Remove line " + row.line}
      onClick={() => remove(row.url)}><X /></Button>
  </li>;
});

export function BatchDialog({ queues, close, added }: {
  queues: string[]; close: () => void; added: (count: number) => void;
}) {
  const b = useBatch(added);
  const { step, input, preview, pending, uncertain } = b;
  const ref = useRef<HTMLDialogElement>(null);
  const title = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  useEffect(() => {
    if (step === 1) ref.current?.querySelector("textarea")?.focus();
    else title.current?.focus();
  }, [step]);
  const count = b.selected.length;
  const invalidLine = Number(/^Line (\d+)\b/.exec(b.error)?.[1]);
  const common = b.common ? b.directory.trim() || "Choose a common folder" : undefined;
  const canContinue = step === 1 ? input.links.length && !input.error : count && !input.invalid;
  return <dialog ref={ref} aria-labelledby="batch-title" aria-busy={pending}
    className="w-[740px] h-[650px] max-w-[95vw] max-h-[94vh] rounded-xl shadow-xl"
    onKeyDown={e => { if (e.repeat && e.key === "Enter" && e.target instanceof HTMLButtonElement) e.preventDefault(); }}
    onCancel={e => { e.preventDefault(); if (!b.busy.current) close(); }}>
    <div className="flex flex-col h-full">
      <header className="px-5 pt-4 pb-3 border-b">
        <div className="flex items-center gap-3">
          <ListPlus className="text-accent w-6 h-6" />
          <h2 id="batch-title" ref={title} tabIndex={-1} className="font-semibold text-lg">Batch downloads</h2>
          <small className="ml-auto">Step {step} of 3</small>
        </div>
        <ol className="flex gap-4 mt-3 text-xs font-semibold">
          {["Add links", "Review downloads", "Configure and submit"].map((label, i) =>
            <li key={label} aria-current={step === i + 1 ? "step" : undefined}
              className={step === i + 1 ? "text-accent" : "text-muted"}>{i + 1}. {label}</li>)}
        </ol>
      </header>
      <div key={step} className="flex-1 overflow-auto bg-app p-5">
        <fieldset disabled={pending || uncertain} className="min-w-0 space-y-3">
          {step === 1 && <>
            <div className="flex items-center justify-between gap-2 flex-wrap">
              <label htmlFor="batch-links" className="font-medium">One HTTP or HTTPS link per line</label>
              <Button variant="outline" className="h-8 px-3 text-xs" onClick={() => b.next(true)}>
                <Clipboard />Paste from clipboard
              </Button>
            </div>
            <textarea id="batch-links" className="w-full h-[30vh] max-h-64 resize-none text-sm"
              spellCheck={false} autoComplete="off" autoCapitalize="off" value={input.text}
              placeholder="Paste up to 500 different links (1 MiB total)"
              onPaste={e => {
                const text = e.clipboardData.getData("text/plain");
                if (oversized(text)) { e.preventDefault(); b.edit(text); }
              }}
              onChange={e => b.edit(e.target.value)} />
            <p className="text-xs text-muted">Up to 500 different links · 1 MiB total. Review makes no network requests.</p>
          </>}
          {step < 3 && !input.error && <>
            <p className="text-xs text-muted">Hyper keeps the first occurrence of each link and excludes exact repeats.</p>
            {!!input.invalid && <div className="rounded-lg p-3 bg-error-soft text-error text-sm">
              <div className="flex items-center justify-between gap-2">
                <b>Correct invalid lines or remove them to continue.</b>
                <Button variant="outline" className="h-8 text-xs shrink-0" onClick={b.removeInvalid}>Remove invalid</Button>
              </div>
              <ul className="mt-2 max-h-28 overflow-auto">
                {input.issues.map(issue => <li key={issue.line}>Line {issue.line} · {issue.error}</li>)}
              </ul>
              {input.invalid > input.issues.length && <p>Showing the first {input.issues.length} errors.</p>}
            </div>}
          </>}
          {step === 2 && preview && <>
            <div className="flex items-center gap-2 text-xs">
              <Button variant="outline" className="h-8 px-3" onClick={() => b.selectAll(true)}>Select all</Button>
              <Button variant="outline" className="h-8 px-3" onClick={() => b.selectAll(false)}>Deselect all</Button>
              <span className="ml-auto text-muted">Size and type unknown</span>
            </div>
            <p className="text-xs text-muted">Type a name to override a suggestion. Leave it blank to allow a server filename. Choose a shared folder in the next step.</p>
            {!b.rows.length && <p>No links left. Return to Add links to enter more.</p>}
            <ul className="space-y-2">{b.rows.map(row =>
              <ReviewRow key={row.url} row={row} preview={preview} common={common} update={b.update}
                invalid={invalidLine === row.line}
                remove={b.remove} />)}
            </ul>
          </>}
          {step === 3 && preview && <>
            <div className="grid grid-cols-2 gap-3">
              <label>Destination
                <select className="mt-1 w-full" value={b.common ? "common" : "category"}
                  onChange={e => b.setCommon(e.target.value === "common")}>
                  <option value="category">Category folders</option>
                  <option value="common">Common destination</option>
                </select>
              </label>
              <label>Queue
                <input className="mt-1 w-full" autoComplete="off" list="batch-queues" value={b.queue}
                  onChange={e => b.setQueue(e.target.value)} />
                <datalist id="batch-queues">{[...new Set(["Main", ...queues])].map(q => <option key={q} value={q} />)}</datalist>
              </label>
            </div>
            {b.common && <Directory value={b.directory} change={b.setDirectory} placeholder="Choose a common destination" />}
            <div className="grid grid-cols-2 gap-3">
              <label>Start
                <select className="mt-1 w-full" value={b.start} onChange={e => b.setStart(e.target.value)}>
                  <option value="now">Start now</option>
                  <option value="later">Download later</option>
                  <option value="schedule">Schedule</option>
                </select>
              </label>
              {b.start === "schedule" ? <label>Local date and time
                <input type="datetime-local" className="mt-1 w-full" value={b.date} onChange={e => b.setDate(e.target.value)} />
              </label> : <small className="self-end pb-2">{b.start === "later"
                ? "Saved as paused until you choose Resume." : "Starts as download slots become available."}</small>}
            </div>
            <ul className="rounded-lg border bg-surface divide-y text-xs break-all">
              {b.selected.map((row, i) => {
                const name = preview.names[i];
                const { category, folder } = route(name, preview);
                return <li key={row.url} className="p-3">
                  <b>Line {row.line} · {name}</b>{!row.name && " (suggested)"}
                  <div className="text-muted mt-1">{category} · {b.common ? "Common destination" : folder}</div>
                </li>;
              })}
            </ul>
          </>}
        </fieldset>
      </div>
      <footer className="border-t px-5 py-3 space-y-2">
        {(input.error || b.error) && <p role="alert" className="text-error break-words text-sm">{input.error || b.error}</p>}
        <div className="text-xs text-muted" role="status">
          {step === 1 ? input.links.length + " valid" : count + " selected"} · {input.invalid} invalid · {input.duplicates} {input.duplicates === 1 ? "duplicate" : "duplicates"}
        </div>
        <div className="flex items-center gap-2 flex-wrap">
          <Button variant="ghost" disabled={pending} onClick={close}>{uncertain ? "Close" : "Cancel"}</Button>
          {!uncertain && <div className="ml-auto flex gap-2">
            {step > 1 && <Button disabled={pending} variant="outline" onClick={b.back}>
              {step === 2 ? "Edit links" : "Back to review"}
            </Button>}
            <Button disabled={pending || !canContinue} onClick={e => { if (e.detail < 2) void b.next(); }}>
              {pending ? step === 3 ? "Adding…" : "Checking…" : step === 1 ? "Review downloads" :
                step === 2 ? "Configure" : "Add " + count + (count === 1 ? " download" : " downloads")}
            </Button>
          </div>}
        </div>
      </footer>
    </div>
  </dialog>;
}
