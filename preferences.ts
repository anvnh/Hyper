import type { Options } from "./types";

export type Preferences = Options & { rate: number; directory: string };
export type Snapshot = {
  current: Preferences;
  defaults: Preferences;
  rules: [string, string][];
  registration: string;
  version: string;
  os: string;
  arch: string;
};

export const limits = {
  rate: [0, 10_000_000],
  concurrent: [1, 32],
  connections: [1, 32],
  maximum: [1, 32],
  origin: [1, 32],
  connect: [1, 3600],
  read: [1, 3600],
  retries: [0, 5],
  backoff: [1, 60],
} as const;
export const timeouts = [30, 60, 120, 300, 0];

export function changes(base: Preferences, draft: Preferences) {
  const patch: Record<string, unknown> = {};
  for (const key of Object.keys(draft) as (keyof Preferences)[]) {
    if (key === "categories" || key === "notifications" || key === "progress") {
      const before: Record<string, string | boolean> = base[key];
      const after: Record<string, string | boolean> = draft[key];
      const edits: typeof before = {};
      for (const name of Object.keys({ ...before, ...after })) {
        if ((before[name] ?? "") !== (after[name] ?? "")) edits[name] = after[name] ?? "";
      }
      if (Object.keys(edits).length) patch[key] = edits;
    } else if (draft[key] !== base[key]) patch[key] = draft[key];
  }
  return patch;
}

export function validate(draft: Preferences, os: string) {
  const errors: Record<string, string> = {};
  const absolute = (path: string) => os === "windows"
    ? /^(?:[a-z]:[\\/]|[\\/]{2}[^\\/]+[\\/][^\\/]+)/i.test(path.trim())
    : path.trim().startsWith("/");
  if (!absolute(draft.directory)) errors.directory = "Enter an absolute folder path.";
  for (const key of Object.keys(limits) as (keyof typeof limits)[]) {
    const [min, max] = limits[key];
    const value = draft[key];
    if (!Number.isInteger(value) || value < min || value > max)
      errors[key] = "Enter a whole number from " + min + " to " + max + ".";
    else if (key === "connections" && value > draft.maximum)
      errors[key] = "Connections per file exceed the per-file maximum.";
  }
  if (!timeouts.includes(draft.confirmation_timeout))
    errors.confirmation_timeout = "Choose a listed timeout.";
  for (const [key, path] of Object.entries(draft.categories))
    if (path.trim() && !absolute(path)) errors["categories." + key] = "Enter an absolute folder path or leave blank.";
  return errors;
}
