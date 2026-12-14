const api = globalThis.browser || chrome;
const token = location.hash.slice(1),
  el = (id) => document.getElementById(id);
const send = (m) => api.runtime.sendMessage({ ...m, token });
async function init() {
  const p = await send({ op: "preview" });
  if (!p.site) throw Error();
  el("status").textContent = !p.connected
    ? "Hyper unavailable. Open Hyper and try again."
    : p.running
      ? "Connected to Hyper"
      : "Hyper is closed. Save for later or keep in browser.";
  el("site").textContent = p.site;
  el("size").textContent = p.size
    ? Number(p.size).toLocaleString() + " bytes"
    : "Size not reported by the browser";
  el("name").value = p.name || "";
  el("folder").textContent = p.folder || "Hyper default folder";
  el("now").disabled = !p.running;
  el("later").disabled = !p.connected;
  el("ref").disabled = !p.ref;
  el("auth").disabled = !p.secure;
}
el("auth").onchange = () => {
  el("cookie").hidden = !el("auth").checked;
  el("cookie").value = "";
};
for (const choice of ["cancel", "now", "later"])
  el(choice).onclick = async () => {
    const authorized = el("auth").checked,
      cookie = el("cookie").value;
    if (
      choice !== "cancel" &&
      authorized &&
      !/^[\w.-]+=[^;,\s]+$/.test(cookie)
    ) {
      el("notice").textContent =
        "Provide one download cookie or uncheck authorization.";
      return;
    }
    for (const b of document.querySelectorAll("button")) b.disabled = true;
    el("cookie").value = "";
    const options = {
      name: el("name").value.trim(),
      ref: el("ref").checked,
      authorized,
      cookie,
    };
    const r = await send({ op: "choose", choice, options }).catch(() => ({
      error: "Connection lost. Check your browser and Hyper.",
    }));
    if (r.ok && !r.note) {
      window.close();
      return;
    }
    el("notice").textContent =
      r.note || r.error || "Check your browser downloads.";
    el("cancel").textContent = "Close";
    el("cancel").disabled = false;
    el("cancel").onclick = () => window.close();
  };
init().catch(() => {
  el("status").textContent = "This download is no longer available.";
});
