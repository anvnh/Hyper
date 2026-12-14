import React from "react";
import { CheckCircle2, Loader2, RotateCw, Pause, Play, MoreHorizontal } from "lucide-react";
import { Button } from "./button";
import { canResume, eta, explain, fmt, match, percentDone, percentText, restartNotice, speedText } from "./utils";
import type { Job, Menu } from "./types";

export const TransferRow = React.memo(function TransferRow({
  j, rate, selected, act, popup, toggle
}: {
  j: Job; rate: number; selected: boolean;
  act: (op: string, jobs: Job[]) => void;
  popup: (menu: Menu) => void;
  toggle: (id: number) => void;
}) {
  // Selecting a row inserts the bulk toolbar, which can move it out from
  // under the pointer before the second click arrives.
  const selection = React.useRef<ReturnType<typeof setTimeout>>();
  React.useEffect(() => () => clearTimeout(selection.current), []);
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
    ? "text-success"
    : failed
      ? "text-error"
      : paused
        ? "text-warning"
        : active || finalizing
          ? "text-accent"
          : "text-muted";
  const fill = complete
    ? "bg-success"
    : failed
      ? "bg-error"
      : paused
        ? "bg-warning"
        : active || finalizing
          ? "bg-progress"
          : "bg-inactive";
  const percent = percentDone(j);
  return (
    <div
      key={j.id}
      onDoubleClick={e => {
        clearTimeout(selection.current);
        if (!(e.target as Element).closest("button,input")) act("progress", [j]);
      }}
      onContextMenu={(e) => {
        e.preventDefault();
        popup({ x: e.clientX, y: e.clientY, id: j.id });
      }}
      onClick={(e) => {
        if ((e.target as Element).closest("button,input")) return;
        clearTimeout(selection.current);
        if (e.detail < 2) selection.current = setTimeout(() => toggle(j.id), 320);
      }}
      className={
        "flex items-center border-b last:border-0 p-5 " +
        (selected ? "bg-selected" : "hover:bg-hover")
      }
    >
      <input
        aria-label={"Select " + j.name}
        type="checkbox"
        className="mr-3 accent-accent"
        checked={selected}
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
            {(finalizing || j.status === "Pausing") && (
              <Loader2 className="w-4 h-4 animate-spin" />
            )}
            {complete && <CheckCircle2 className="w-4 h-4" />}
            {label}
          </span>
          <span className="truncate text-muted">· {j.queue}</span>
        </div>
        {j.status === "Review" && (
          <div className="truncate text-accent" title={j.url}>
            {new URL(j.url).hostname}
          </div>
        )}
        {scheduled && (
          <small>{new Date(j.at * 1000).toLocaleString()}</small>
        )}
        {j.resumable === false && (
          <p className="text-xs text-warning mt-1">{restartNotice(j)}</p>
        )}
        {failed && (
          <div
            className="text-xs break-words text-error"
            title={j.status}
          >
            {explain(j.status)}
          </div>
        )}
      </div>
      <div className="w-[46%] text-xs tabular-nums">
        <div className="flex justify-between gap-1 flex-wrap">
          <span className="text-muted">
            {fmt(j.done)} / {j.size || complete ? fmt(j.size) : "—"}
          </span>
          <strong className={color}>
            {percentText(percent)}
          </strong>
        </div>
        <div
          role="progressbar"
          aria-label={j.name}
          aria-valuenow={percent ?? undefined}
          className="h-1.5 overflow-hidden rounded bg-track mt-2"
        >
          <div
            className={"h-full rounded " + fill + (percent === null && active ? " indeterminate" : "")}
            style={{ width: percent === null ? (active ? undefined : "0%") : percent + "%" }}
          />
        </div>
        {active && (
          <div className="mt-2 flex flex-wrap justify-between gap-1">
            <span className="font-medium text-accent">
              {speedText(rate)}
            </span>
            <span className="text-muted">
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
            title={failed ? "Retry" : running ? "Pause" : j.resumable === false ? "Restart" : "Resume"}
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
});
