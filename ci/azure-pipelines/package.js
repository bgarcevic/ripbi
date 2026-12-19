"use strict";

// Package the exact locked runtime dependencies. tfx and tests stay outside
// the agent payload. Every tfx invocation uses a fresh staging directory.
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { execFileSync } = require("node:child_process");

const manifest = require("./vss-extension.json");
const task = require("./RipbiScan/task.json");
const lock = require("./package-lock.json");

function build(destination, patch) {
  if (!Number.isSafeInteger(patch) || patch < 0 || patch > 65535) throw new Error("Invalid task patch version.");
  task.version.Patch = patch;
  manifest.version = [task.version.Major, task.version.Minor, patch].join(".");
  const stage = fs.mkdtempSync(path.join(os.tmpdir(), "ripbi-tfx-"));
  const payload = path.join(stage, "RipbiScan");
  try {
    fs.copyFileSync(path.join(__dirname, "README.md"), path.join(stage, "README.md"));
    fs.copyFileSync(path.resolve(__dirname, "../../LICENSE-MIT"), path.join(stage, "LICENSE-MIT"));
    fs.copyFileSync(path.resolve(__dirname, "../../desktop-egui/assets/ripbi.png"), path.join(stage, "ripbi.png"));
    fs.writeFileSync(path.join(stage, "vss-extension.json"), JSON.stringify(manifest, null, 2));
    fs.mkdirSync(payload);
    fs.writeFileSync(path.join(payload, "task.json"), JSON.stringify(task, null, 2));
    for (const name of ["index.js", "install.js", "compare.js", "scan.js"]) {
      fs.copyFileSync(path.join(__dirname, "RipbiScan", name), path.join(payload, name));
    }
    for (const [dir, pkg] of Object.entries(lock.packages)) {
      if (!dir || pkg.dev) continue;
      if (!dir.startsWith("node_modules/") || dir.split("/").includes("..")) throw new Error("Invalid dependency path");
      const source = path.join(__dirname, dir);
      fs.cpSync(source, path.join(payload, dir), {
        recursive: true,
        filter: file => file === source || (
          !["node_modules", "test", "tests", "__tests__", ".github", "examples"].includes(path.basename(file)) &&
          !/\.(?:map|ts)$/.test(file)
        ),
      });
    }
    fs.mkdirSync(path.dirname(destination), { recursive: true });
    execFileSync(process.execPath, [require.resolve("tfx-cli"), "extension", "create",
      "--manifest-globs", "vss-extension.json", "--output-path", destination, "--no-prompt", "--no-color"],
      { cwd: stage, stdio: "inherit" });
    if (!fs.statSync(destination).size) throw new Error("Missing packaged extension.");
  } finally {
    fs.rmSync(stage, { recursive: true, force: true, maxRetries: 3 });
  }
}

build(path.join(__dirname, "dist/ripbi-azure.vsix"), Number(process.env.RIPBI_TASK_PATCH || 0));
