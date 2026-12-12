import { useCallback, useEffect, useRef, useState } from "react";
import { action, capture, subscribe } from "./api";
import type { Model } from "./types";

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
