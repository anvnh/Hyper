import { Channel, invoke } from "@tauri-apps/api/core";
import type { Model, Progress } from "./types";

export const action = <T = void>(op: string, arg: unknown = null) =>
  invoke<T>("action", { op, arg });
export const chooseDirectory = () => invoke<string | null>("choose_directory");
type Update = { refresh: true } | { refresh?: false; speeds: Model["speeds"]; bytes: Record<number, number> };

export function subscribe(receive: (value: Update) => void) {
  const events = new Channel<Update>();
  events.onmessage = receive;
  return invoke("subscribe", { events });
}

export function subscribeProgress(receive: (value: Progress) => void) {
  const events = new Channel<Progress>();
  events.onmessage = receive;
  return invoke("subscribe_progress", { events });
}

let shooting = false;
export async function capture(d: Model) {
      if (d.shot && !shooting) {
        shooting = true;
        const { default: snap } = await import("html2canvas");
        for (let i = 0; i < 120; i++)
          await new Promise<void>((r) => setTimeout(r, 16));
        const canvas = await snap(document.body, {
          scale: 1,
          onclone(doc) {
            doc
              .querySelectorAll<HTMLInputElement>("input:not([type=checkbox])")
              .forEach((input: HTMLInputElement) => {
                const rect = input.getBoundingClientRect();
                const label = doc.createElement("div");
                label.className = input.className;
                label.style.cssText =
                  "display:flex;align-items:center;padding:0 10px;background:var(--input);border:1px solid var(--input-border);border-radius:8px;width:" +
                  rect.width +
                  "px;height:" +
                  rect.height +
                  "px;color:var(--muted)";
                label.textContent =
                  input.value || input.placeholder || "Choose date and time";
                input.replaceWith(label);
              });
          },
        });
        await invoke("action", {
          op: "shot",
          arg: canvas.toDataURL().split(",")[1],
        });
      }
}
