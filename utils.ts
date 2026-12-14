import type { Job } from "./types";
export const speedText = (n: number) =>
  n >= 2 ** 30
    ? (n / 2 ** 30).toFixed(2) + " GB/s"
    : n >= 2 ** 20
      ? (n / 2 ** 20).toFixed(2) + " MB/s"
      : (n / 1024).toFixed(1) + " KB/s";
export function eta(seconds: number) {
  const n = Math.ceil(seconds);
  if (n < 60) return n + "s";
  if (n < 3600) return Math.floor(n / 60) + "m " + (n % 60) + "s";
  return Math.floor(n / 3600) + "h " + Math.floor((n % 3600) / 60) + "m";
}
export const fmt = (n: number) =>
  n >= 2 ** 30
    ? (n / 2 ** 30).toFixed(2) + " GB"
    : n >= 1048576
      ? (n / 1048576).toFixed(1) + " MB"
      : n >= 1024
        ? (n / 1024).toFixed(1) + " KB"
        : n + " B";
export const tabs = [
  "All downloads",
  "Active",
  "Scheduled",
  "Paused",
  "Completed",
  "Failed",
  "Queued",
];
export const match = (j: Job, i: number) =>
  [
    true,
    ["Downloading", "Pausing", "Finalizing"].includes(j.status),
    j.status === "Queued" && j.at > Date.now() / 1000,
    ["Paused", "Held"].includes(j.status),
    j.status === "Complete",
    j.status.startsWith("Failed"),
    j.status === "Queued" && j.at <= Date.now() / 1000,
  ][i];
export const busy = (j: Job) =>
  ["Finalizing", "Removing", "Cancelling"].includes(j.status);
export const canPause = (j: Job) => ["Downloading", "Queued"].includes(j.status);
export const canResume = (j: Job) => ["Paused", "Held", "Review"].includes(j.status);
export const percentDone = (j: Job) =>
  j.status === "Complete"
    ? 100
    : j.size ? Math.min(9999, Math.round(10000 * j.done / j.size)) / 100 : null;
export const percentText = (value: number | null) =>
  value === null ? "—" : value === 100 ? "100%" : value.toFixed(2) + "%";
export const restartNotice = (j: Job) =>
  j.status === "Downloading"
    ? "This download can’t resume. Pausing will require a restart from the beginning."
    : "This download can’t resume. Restart from the beginning.";
export const canCancel = (j: Job) =>
  !busy(j) && !["Complete", "Deleted", "Cancelled"].includes(j.status);
export function needsConfirmation(op: string, jobs: Job[]): op is "cancel" | "remove" | "delete" {
  return op === "delete" || op === "cancel" || (op === "remove" && jobs.some(canCancel));
}
export function explain(status: string) {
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
