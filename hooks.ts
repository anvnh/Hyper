import { useCallback, useEffect, useRef, useState } from "react";
import { action, capture, subscribe, subscribeProgress } from "./api";
import type { Model, Progress } from "./types";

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

export type Sample = { time: number; speed: number };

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
