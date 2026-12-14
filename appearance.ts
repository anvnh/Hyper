import { Channel, invoke } from "@tauri-apps/api/core";
import { useSyncExternalStore } from "react";
import type { Options } from "./types";

type Appearance = { theme: Options["theme"]; dialog: boolean };
const system = matchMedia("(prefers-color-scheme: dark)");
const listeners = new Set<() => void>();
let current: Appearance = { theme: "system", dialog: true };
let version = 0;

function apply() {
  document.documentElement.dataset.theme = current.theme === "system"
    ? system.matches ? "dark" : "light"
    : current.theme;
}

// One subscription per document, independent of React renders. The backend
// removes its channel on window destruction and replaces it on reload.
const events = new Channel<Appearance>();
events.onmessage = next => {
  version += 1;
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
export const appearanceState = () => ({ dialog: current.dialog, version });
export { subscribe as subscribeAppearance };
