type Link = { line: number; url: string; origin: string; repeats: number };
export type BatchRow = Link & { selected: boolean; suggestion: string; name: string };
export type BatchPreview = {
  ticket: string; names: string[]; folder: string;
  categories: Record<string, string>; rules: [string, string][];
};

const bytes = (value: string) => new TextEncoder().encode(value).length;
export function oversized(value: string) {
  return value.length > 1048576 || bytes(value) > 1048576;
}

function source(url: string) {
  if (!/^https?:\/\/[^/?#\\]/i.test(url) || /[\\\x00-\x1f\x7f-\x9f]/.test(url))
    return { error: "Enter an HTTP or HTTPS link without control characters." };
  try {
    const parsed = new URL(url);
    if (parsed.username || parsed.password || /^https?:\/\/[^/?#]*@/i.test(url))
      return { error: "Remove the username and password." };
    if (parsed.hostname) return { origin: parsed.origin };
  } catch {}
  return { error: "Enter a valid link with a host." };
}

export function parseLinks(text: string) {
  const links = new Map<string, Link>();
  const issues: { line: number; error: string }[] = [];
  let invalid = 0, duplicates = 0, error = "";
  if (oversized(text)) error = "Enter at most 1 MiB of links.";
  // Bound diagnostics even when the input consists entirely of short invalid lines.
  for (let start = 0, line = 1; !error && start < text.length; line++) {
    const end = text.indexOf("\n", start);
    const url = text.slice(start, end < 0 ? text.length : end).trim();
    start = end < 0 ? text.length : end + 1;
    if (!url) continue;
    const first = links.get(url);
    if (first) {
      first.repeats++;
      duplicates++;
      continue;
    }
    const result = source(url);
    if (result.origin !== undefined) {
      links.set(url, { line, url, origin: result.origin, repeats: 0 });
      if (links.size > 500) error = "Enter at most 500 different valid links.";
    } else {
      invalid++;
      if (issues.length < 500) issues.push({ line, error: result.error });
    }
  }
  return { text, links: [...links.values()], issues, invalid, duplicates, error };
}

export function batchTime(local: string) {
  const date = new Date(local);
  const stamp = date.getTime();
  if (!(stamp > Date.now()) || new Date(stamp - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16) !== local)
    return 0;
  return Math.floor(stamp / 1000);
}

export function queueValid(queue: string) {
  return !!queue.trim() && bytes(queue.trim()) <= 128 && !/[\x00-\x1f\x7f-\x9f]/.test(queue.trim());
}

export function route(name: string, preview: BatchPreview) {
  const clean = name.length > 245 ? "" : name.trim().replace(/[. ]+$/, "");
  const ext = clean.includes(".") ? clean.slice(clean.lastIndexOf(".") + 1).toLowerCase() : "";
  const category = preview.rules.find(([, list]) => list.split(" ").includes(ext))?.[0] ?? "General";
  return { category, folder: preview.categories[category] ?? preview.folder };
}
