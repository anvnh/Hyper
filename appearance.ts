import { Channel, invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import type { Options } from "./types";

export type Appearance = { theme: Options["theme"]; dialog: boolean; revision: number };
const system = matchMedia("(prefers-color-scheme: dark)");
const listeners = new Set<() => void>();
let current: Appearance = { theme: "system", dialog: true, revision: 0 };

function apply() {
  document.documentElement.dataset.theme = current.theme === "system"
    ? system.matches ? "dark" : "light"
    : current.theme;
}

// One subscription per document, independent of React renders. The backend
// removes its channel on window destruction and replaces it on reload.
const events = new Channel<Appearance>();
events.onmessage = next => {
  if (next.revision <= current.revision) return;
  current = next;
  apply();
  listeners.forEach(listener => listener());
};
system.addEventListener("change", apply);
void invoke("subscribe_appearance", { events }).catch(apply);

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
export const useShowDialog = () => useSyncExternalStore(subscribe, () => current.dialog);
export const useAppearance = () => useSyncExternalStore(subscribe, () => current);
export const getAppearance = () => current;
