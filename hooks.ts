import { useCallback, useEffect, useRef, useState } from "react";
import { action, capture, subscribe, subscribeProgress } from "./api";
import * as appearance from "./appearance";
import { changes, merge, subtract, validate, type Preferences, type Snapshot } from "./preferences";
import type { Completion } from "./types";
import type { DownloadChoice, DownloadOffer, FileDetails, Model, Progress } from "./types";

export function useHistory(tab: number, query: string, warn: (error: string) => void) {
  const [page, navigate] = useState(0);
  const [data, set] = useState<Model>({
    page: 0, pages: 0, total: 0, queues: [], counts: [],
    jobs: [], speeds: {}, folder: "", shot: false, rate: 0,
  });
  const sequence = useRef(0);
  const current = useRef({ tab, query, page });
  const load = useCallback(async () => {
    const id = ++sequence.current;
    try {
      const result = await action<Model>("list", current.current);
      if (id !== sequence.current) return;
      set(result);
      await capture(result);
    } catch (error) {
      if (id === sequence.current) warn(String(error));
    }
  }, [warn]);
  useEffect(() => {
    current.current = { tab, query, page };
    const timer = setTimeout(load, query ? 160 : 0);
    return () => { ++sequence.current; clearTimeout(timer); };
  }, [tab, query, page, load]);
  useEffect(() => {
    let live = true;
    subscribe(event => {
      if (!live) return;
      if (event.refresh) return void load();
      set(old => ({
        ...old,
        speeds: event.speeds,
        jobs: old.jobs.map(job => {
          const done = event.bytes[job.id];
          return job.status === "Downloading" && done != null && done !== job.done
            ? { ...job, done } : job;
        }),
      }));
    }).then(() => { if (live) void load(); }).catch(e => warn(String(e)));
    return () => { live = false; };
  }, [load, warn]);
  const call = useCallback(async (op = "list", arg: unknown = null) => {
    try {
      if (op !== "list") {
        warn("");
        await action(op, arg);
      }
      await load();
      return true;
    } catch (e) {
      warn(String(e));
      return false;
    }
  }, [load, warn]);
  return { data, call, navigate };
}

const readAppearance = () => (appearance as {
  appearanceState?: () => { dialog: boolean; version: number };
}).appearanceState?.();
const subscribeAppearance = (appearance as {
  subscribeAppearance?: (listener: () => void) => () => void;
}).subscribeAppearance;

export function useSettings() {
  const [state, setState] = useState<{ data?: Snapshot; draft?: Preferences }>({});
  const { data, draft } = state;
  const [error, warn] = useState("");
  const [problem, setProblem] = useState("");
  const [prompt, ask] = useState<"discard" | "restore">();
  const [pending, setPending] = useState(false);
  const busy = useRef(false);
  const dialog = appearance.useShowDialog();
  const live = readAppearance();
  const dialogRef = useRef(live ? live.dialog : dialog);
  const dialogSeq = useRef(live ? live.version : 0);
  const loadSeq = useRef(0);
  if (!live && dialogRef.current !== dialog) {
    dialogRef.current = dialog;
    dialogSeq.current += 1;
  }

  const applyDialog = useCallback((nextDialog: boolean) => {
    setState(prev => {
      if (!prev.data || !prev.draft) return prev;
      const prevDialog = prev.data.current.notifications.dialog;
      if (prevDialog === nextDialog) return prev;
      const keepDraft = prev.draft.notifications.dialog !== prevDialog;
      return {
        data: {
          ...prev.data,
          current: {
            ...prev.data.current,
            notifications: { ...prev.data.current.notifications, dialog: nextDialog },
          },
        },
        draft: keepDraft ? prev.draft : {
          ...prev.draft,
          notifications: { ...prev.draft.notifications, dialog: nextDialog },
        },
      };
    });
  }, []);

  useEffect(() => {
    if (!subscribeAppearance) return;
    const sync = () => {
      const next = readAppearance();
      if (!next || next.version === dialogSeq.current) return;
      dialogRef.current = next.dialog;
      dialogSeq.current = next.version;
      applyDialog(next.dialog);
    };
    sync();
    return subscribeAppearance(sync);
  }, [applyDialog]);

  // Only the dialog checkbox can change in another notification window.
  useEffect(() => {
    if (readAppearance()) return;
    applyDialog(dialog);
  }, [dialog, applyDialog]);

  const load = useCallback(async () => {
    const id = ++loadSeq.current;
    const seqAtStart = dialogSeq.current;
    warn("");
    try {
      const snapshot = await action<Snapshot>("preferences");
      if (id !== loadSeq.current) return;
      const current = dialogSeq.current !== seqAtStart
        ? { ...snapshot.current, notifications: { ...snapshot.current.notifications, dialog: dialogRef.current } }
        : snapshot.current;
      setState({ data: { ...snapshot, current }, draft: current });
    } catch (e) {
      if (id === loadSeq.current) warn(String(e));
    }
  }, []);
  useEffect(() => { void load(); }, [load]);

  const patch = data && draft ? changes(data.current, draft) : {};
  const dirty = Object.keys(patch).length > 0;
  const errors = data && draft ? validate(draft, data.os) : {};
  if (problem) errors[problem] = error;

  function edit(next: Preferences) {
    warn("");
    setProblem("");
    setState(prev => prev.data ? { ...prev, draft: next } : prev);
  }
  const close = useCallback(async () => {
    try { await action("close"); } catch (e) { warn(String(e)); }
  }, []);
  useEffect(() => {
    function dismiss(event: Event) {
      if (event instanceof KeyboardEvent && event.key !== "Escape") return;
      if (busy.current || prompt) return;
      if (dirty) ask("discard");
      else void close();
    }
    window.addEventListener("keydown", dismiss);
    window.addEventListener("settings-close", dismiss);
    return () => {
      window.removeEventListener("keydown", dismiss);
      window.removeEventListener("settings-close", dismiss);
    };
  }, [dirty, prompt, close]);

  async function save(exit: boolean, focus: (key: string) => void) {
    if (!data || !draft || busy.current) return;
    if (!dirty) return exit ? close() : undefined;
    const invalid = Object.keys(errors).find(key => key !== problem);
    if (invalid) return focus(invalid);
    busy.current = true;
    setPending(true);
    warn("");
    setProblem("");
    const seqAtStart = dialogSeq.current;
    const sentPatch = patch;
    try {
      const current = await action<Preferences>("settings", sentPatch);
      const baseline = dialogSeq.current !== seqAtStart
        ? { ...current, notifications: { ...current.notifications, dialog: dialogRef.current } }
        : current;
      setState(prev => {
        if (!prev.data || !prev.draft) return prev;
        const remaining = subtract(changes(prev.data.current, prev.draft), sentPatch);
        return {
          data: { ...prev.data, current: baseline },
          draft: merge(baseline, remaining),
        };
      });
      if (exit) await close();
    } catch (e) {
      const message = String(e);
      const field = /^(directory|categories\.[^:]+|rate): (.*)/.exec(message);
      warn(field ? field[2] : message);
      if (field) {
        setProblem(field[1]);
        focus(field[1]);
      }
    } finally {
      busy.current = false;
      setPending(false);
    }
  }
  return { data, draft, edit, dirty, pending, load, errors, error: problem ? "" : error, warn,
    prompt, ask, close, save };
}

export type Sample = { time: number; speed: number };

export function useCompletion() {
  const [file, setFile] = useState<Completion>();
  const [error, warn] = useState("");
  const [pending, setPending] = useState(false);
  const busy = useRef(false);
  const show = appearance.useShowDialog();
  useEffect(() => {
    let live = true;
    action<Completion>("completion").then(data => {
      if (live) setFile(data);
    }).catch(e => { if (live) warn(String(e)); });
    return () => { live = false; };
  }, []);
  const run = useCallback(async (op: "close" | "open" | "folder" | "showDialog", enabled?: boolean) => {
    if (busy.current) return;
    busy.current = true;
    setPending(true);
    warn("");
    try {
      await action(op, enabled);
      if (op === "open" || op === "folder") await action("close");
      if (op !== "showDialog") return;
    } catch (e) { warn(String(e)); }
    busy.current = false;
    setPending(false);
  }, []);
  useEffect(() => {
    const dismiss = (e: KeyboardEvent) => {
      if (e.key === "Escape") void run("close");
    };
    window.addEventListener("keydown", dismiss);
    return () => window.removeEventListener("keydown", dismiss);
  }, [run]);
  return { file, show, pending, error, run };
}

export function useConfirmation() {
  const [offer, setOffer] = useState<DownloadOffer>();
  const [details, setDetails] = useState<FileDetails | null>();
  const [rename, setName] = useState<string>();
  const [override, setCategory] = useState<string>();
  const [path, setPath] = useState<string>();
  const [queue, setQueue] = useState("Browser");
  const [error, warn] = useState("");
  const [pending, setPending] = useState(false);
  const [showUrl, reveal] = useState(false);
  const [copied, setCopied] = useState(false);
  const copyUrl = async () => {
    try { await action("copyUrl"); setCopied(true); }
    catch { warn("Could not copy the download URL."); }
  };
  const [time, tick] = useState(Date.now);
  const submitting = useRef(false);
  useEffect(() => {
    let live = true;
    const timer = setInterval(() => tick(Date.now()), 200);
    action<DownloadOffer>("preview").then(initial => {
      if (!live) return;
      setOffer(initial);
      action<FileDetails | null>("metadata").then(info => {
        if (live) setDetails(info);
      }).catch(() => { if (live) setDetails(null); });
    }).catch(() => { if (live) warn("This download offer is no longer available."); });
    return () => { live = false; clearInterval(timer); };
  }, []);
  const suggested = offer?.intercepted ? offer.name : details?.name || offer?.name;
  const name = rename ?? suggested ?? "";
  const extension = name.includes(".") ? name.slice(name.lastIndexOf(".") + 1).toLowerCase() : "";
  const detected = offer?.rules.find(([, extensions]) => extensions.split(" ").includes(extension))?.[0] ?? "General";
  const category = override ?? detected;
  const directory = path ?? offer?.categories[category] ?? offer?.folder ?? "";
  const seconds = offer?.expires == null ? null : Math.max(0, Math.ceil((offer.expires - time) / 1000));
  const decide = async (choice: DownloadChoice) => {
    if (!offer || submitting.current || seconds === 0) return;
    submitting.current = true;
    setPending(true);
    warn("");
    try {
      const accept = choice === "now" || choice === "later";
      await action("decide", accept ? { choice, name, category, directory, queue } : { choice });
    } catch (e) {
      warn(String(e));
      submitting.current = false;
      setPending(false);
    }
  };
  return { offer, details, name, setName, extension, category, setCategory, directory, setPath,
    showUrl, reveal, copied, copyUrl, queue, setQueue, error, seconds, pending, decide };
}

export function useProgress() {
  const [job, setJob] = useState<Progress>();
  const [samples, setSamples] = useState<Sample[]>([]);
  const [error, warn] = useState("");
  const [pending, setPending] = useState(false);
  const [expanded, expand] = useState(true);
  const [confirming, confirm] = useState(false);
  const [editing, edit] = useState(false);
  useEffect(() => {
    let live = true;
    let running = false;
    subscribeProgress(next => {
      if (!live) return;
      setJob(next);
      if (next.status === "Downloading") {
        const point = { time: performance.now(), speed: next.speed };
        const continuing = running;
        setSamples(old => continuing
          ? [...old.filter(s => point.time - s.time <= 30000).slice(-89), point]
          : [point]);
      }
      running = next.status === "Downloading";
      if (["Complete", "Cancelled", "Deleted"].includes(next.status)) {
        confirm(false);
        edit(false);
      }
    }).catch(e => { if (live) warn(String(e)); });
    return () => { live = false; };
  }, []);
  const run = async (op: string, arg?: object) => {
    if (!job || pending) return;
    setPending(true);
    warn("");
    try {
      await action(op, arg ? { id: job.id, ...arg } : job.id);
      edit(false);
    } catch (e) {
      warn(String(e));
    } finally {
      confirm(false);
      setPending(false);
    }
  };
  return { job, samples, error, pending, expanded, expand, editing, edit, confirming, confirm, run };
}
