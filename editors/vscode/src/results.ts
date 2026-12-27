import * as path from "node:path";

export interface Site { type: string; id: string; path: string; line: number }
export interface Finding {
  id: string;
  type: string;
  used_by: { id: string; also_unused: boolean }[];
}
export interface Scan {
  schema_version: 1;
  target: string;
  declarations: Site[];
  unused: Finding[];
  reports: string[];
  skips: { count: number; notices?: {kind: string; path: string; location?: string}[] };
}
export interface Binding {
  object: string;
  report: string | null;
  page: string | null;
  page_display_name?: string;
  visual: string | null;
  binding?: string;
  kind: string;
}
export interface Graph {
  schema_version: 1;
  edges: { from: string; to: string; kind: string; provenance: string }[];
  bindings: Binding[];
}
export interface Counts { pages: Set<string>; visuals: Set<string> }
export interface Row extends Site { message?: string }

export function within(folder: string, file: string): boolean {
  const relative = path.relative(folder, file);
  return relative !== ".." && !relative.startsWith(".." + path.sep) && !path.isAbsolute(relative);
}

export function fileKey(file: string): string {
  const full = path.resolve(file);
  return process.platform === "win32" ? full.toLowerCase() : full;
}

export function readScan(input: unknown): Scan {
  const data = input as Scan | undefined;
  if (data?.schema_version !== 1 || typeof data.target !== "string" ||
      !Array.isArray(data.declarations) || !Array.isArray(data.unused) ||
      !Array.isArray(data.reports) || !data.reports.every(s => typeof s === "string") ||
      !Number.isInteger(data.skips?.count)) {
    throw new Error("Install a ripbi build that supports scan --json --declarations.");
  }
  return data;
}

export function readGraph(input: unknown): Graph {
  const data = input as Graph | undefined;
  if (data?.schema_version !== 1 || !Array.isArray(data.bindings) || !Array.isArray(data.edges)) {
    throw new Error("Unexpected ripbi dependencies. Check the CLI version.");
  }
  return data;
}

function plural(n: number, noun: string): string {
  return `${n} ${noun}${n === 1 ? "" : "s"}`;
}

function explanation(item: Finding, scan: Scan): string {
  const other = item.used_by?.filter(u => u.also_unused).map(u => u.id) ?? [];
  const reports = plural(scan.reports.length, "consumer");
  let text = `${item.id} is unreachable from the ${reports} checked by ripbi.`;
  if (other.length) {
    text += ` Referenced by unused objects including ${other.slice(0, 3).join(", ")}.`;
  }
  if (scan.skips.count) {
    text += ` Coverage is incomplete (${plural(scan.skips.count, "notice")}).`;
  }
  return text + " Check other consumers before removing it.";
}

// Only attach results to the scanned model. A declaration's file and line
// come from the Rust TMDL reader, including escaped and multi-word names.
export function groupSites(scan: Scan, model: string, cwd: string): Map<string, Row[]> {
  const target = path.resolve(cwd, scan.target);
  if (fileKey(model) !== fileKey(target)) {
    throw new Error("The scan returned a different model.");
  }
  const key = (item: Pick<Site, "type" | "id">) => JSON.stringify([item.type, item.id]);
  const unused = new Map(scan.unused.map(item => [key(item), explanation(item, scan)]));
  const result = new Map<string, Row[]>();
  for (const site of scan.declarations) {
    if (typeof site?.path !== "string" || !/\.tmdl$/i.test(site.path) ||
        typeof site.id !== "string" || typeof site.type !== "string" ||
        !Number.isSafeInteger(site.line) || site.line <= 0) continue;
    const file = path.resolve(cwd, site.path);
    if (!within(model, file)) continue;
    const rows = result.get(fileKey(file)) ?? [];
    rows.push({ ...site, path: file, message: unused.get(key(site)) });
    result.set(fileKey(file), rows);
  }
  for (const rows of result.values()) rows.sort((a, b) => a.line - b.line);
  return result;
}

// Repeated references, roles, bookmarks and mobile layouts of one visual
// count once. Filters with no visual identity never become visuals.
export function countBindings(graph: Graph): Map<string, Counts> {
  const result = new Map<string, Counts>();
  for (const binding of graph.bindings) {
    const { object, report, page, visual } = binding;
    if (!report || !page || !visual || !object) continue;
    const count = result.get(object) ?? { pages: new Set<string>(), visuals: new Set<string>() };
    count.visuals.add(JSON.stringify([report, page, visual]));
    count.pages.add(JSON.stringify([report, page]));
    result.set(object, count);
  }
  return result;
}

export function lensTitle(count: Counts | undefined, partial: boolean): string {
  const visuals = plural(count?.visuals.size ?? 0, "visual");
  const pages = plural(count?.pages.size ?? 0, "page");
  return `Used by ${visuals} on ${pages}${partial ? " · partial coverage" : ""}`;
}

export function escape(text: string): string {
  return String(text).replaceAll("&", "&amp;").replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;").replaceAll('"', "&quot;").replaceAll("'", "&#39;");
}

export function dependencies(id: string, graph: Graph, partial: boolean): string {
  const list = (title: string, rows: string[]) =>
    `<h2>${title} (${rows.length})</h2>` +
    (rows.length ? `<ul>${rows.map(r => "<li>" + r + "</li>").join("")}</ul>` : "<p>None found.</p>");
  const edges = (kind: string) => graph.edges.filter(e => e.kind === kind).map(e =>
    `<code>${escape(e.from)}</code> → <code>${escape(e.to)}</code> · ${escape(e.provenance)}`);
  const uses = new Set(graph.bindings.map(b => [b.report, b.page_display_name || b.page, b.visual,
    b.binding || b.kind, b.object].filter(Boolean).map(s => escape(String(s))).join(" · ")));
  return `<!doctype html><html lang="en"><head><meta charset="utf-8">
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; base-uri 'none'; form-action 'none'">
    <title>ripbi dependencies</title></head><body>
    <h1>${escape(id)}</h1>${partial ? "<p>Coverage is incomplete. Check the scan notices.</p>" : ""}
    ${list("Depends on", edges("dependency"))}
    ${list("Affected objects", edges("impact"))}
    ${list("Report and app bindings", [...uses])}
    </body></html>`;
}
