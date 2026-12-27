import * as fs from "node:fs/promises";
import * as path from "node:path";
import { within } from "./results";

export function ancestor(file: string, suffix: string): string | undefined {
  for (let dir = file; path.dirname(dir) !== dir; dir = path.dirname(dir)) {
    if (path.basename(dir).toLowerCase().endsWith(suffix.toLowerCase())) return dir;
  }
  return undefined;
}

export function relevant(file: string): boolean {
  const name = path.basename(file).toLowerCase();
  if (name.endsWith(".pbip") || name === "ripbi.toml" || name.endsWith(".report")) return true;
  if (ancestor(file, ".Report") && ["pages", "visuals"].includes(path.basename(path.dirname(file)).toLowerCase())) return true;
  return Boolean((ancestor(file, ".SemanticModel") && name.endsWith(".tmdl")) ||
    (ancestor(file, ".Report") && (name.endsWith(".json") || name.endsWith(".pbir"))));
}

// This lookup only routes editor events. The CLI independently discovers
// which reports actually belong to each model before constructing the graph.
export async function modelAt(file: string, root: string): Promise<string | undefined> {
  const model = ancestor(file, ".SemanticModel");
  if (model) return within(root, model) ? model : undefined;

  let report = ancestor(file, ".Report");
  try {
    if (/\.pbip$/i.test(file)) {
      const project = JSON.parse(await fs.readFile(file, "utf8"));
      const target = project.artifacts?.[0]?.report?.path;
      if (typeof target === "string") report = path.resolve(path.dirname(file), target.replaceAll("\\", "/"));
    }
    if (!report || !within(root, report)) return undefined;
    const link = JSON.parse((await fs.readFile(path.join(report, "definition.pbir"), "utf8")).replace(/^\uFEFF/, ""));
    const pointer = link.datasetReference?.byPath?.path;
    if (typeof pointer !== "string") return undefined;
    const target = path.resolve(report, pointer.replaceAll("\\", "/"));
    return within(root, target) && /\.SemanticModel$/i.test(target) ? target : undefined;
  } catch {
    // Moved reports, by-connection reports and partial edits are routed to
    // the active projects. Discovery and any coverage warning belong to rib.
    return undefined;
  }
}
