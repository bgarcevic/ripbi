import { execFile } from "node:child_process";
import * as path from "node:path";
import { readGraph, readScan } from "./results";

export interface Project { model: string; cwd: string; executable: string }

export function binary(value: string): string {
  if (!["rib", "ripbi"].includes(value) && !path.isAbsolute(value)) {
    throw new Error("Set ripbi.executable to rib, ripbi, or an absolute executable path.");
  }
  return value;
}

function invoke(project: Project, args: string[], signal: AbortSignal): Promise<unknown> {
  const executable = binary(project.executable);
  return new Promise((resolve, reject) => {
    const { model, cwd } = project;
    // Keep CLI discovery and scope consistent for scan and deps. Never pass
    // object names, project paths or user settings through a command shell.
    execFile(executable, [...args, "--model", model, "--report", cwd, "--json", "--no-input"],
      { cwd, windowsHide: true, signal, encoding: "utf8", maxBuffer: 64 * 1024 * 1024, timeout: 120000 },
      (error, stdout, stderr) => {
        if (error && !(error.code === 1 && args[0] === "scan")) {
          if (error.code === "ENOENT") {
            reject(new Error("Install the ripbi CLI or set ripbi.executable to its absolute path."));
          } else {
            const detail = stderr.trim().split("\n").slice(-4).join(" ").slice(0, 600);
            reject(new Error(detail || error.message.slice(0, 600)));
          }
          return;
        }
        try {
          resolve(JSON.parse(stdout));
        } catch {
          reject(new Error("ripbi returned invalid JSON. Verify the CLI version and project inputs."));
        }
      });
  });
}

export async function scan(project: Project, signal: AbortSignal) {
  return readScan(await invoke(project, ["scan", "--declarations"], signal));
}

export async function visualBindings(project: Project, signal: AbortSignal) {
  // One grouped request replaces a separate process for each declaration.
  return readGraph(await invoke(project, ["deps", "--type", "measure,column",
    "--impact", "--depth", "1", "--consumer", "visual"], signal));
}

export async function graph(project: Project, object: string, signal: AbortSignal) {
  return readGraph(await invoke(project, ["deps", object], signal));
}
