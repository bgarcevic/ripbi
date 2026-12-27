"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { spawnSync } = require("node:child_process");

function extraArgs(value) {
  const tokens = value.trim() ? value.trim().split(/\s+/) : [];
  // The task owns comparison, output paths and logging commands. Keep
  // whitespace splitting consistent with the no-extension steps template.
  const managed = /^--(?:compare-root|compare-label|sarif-file|markdown-file|json-file|html-file|azure-devops|emit|json|plain|sarif|quiet|help|version)(?:=|$)/;
  if (tokens.some(token => managed.test(token) || ["--", "-q", "-h"].includes(token))) {
    throw new Error("Use task inputs for comparison and outputs. Pass scan filters in args.");
  }
  return tokens;
}

function verdict(failOn, comparing, code, existing) {
  if (!["new", "any", "never", "auto"].includes(failOn)) throw new Error("Invalid failOn setting.");
  if (code !== 0 && code !== 1) return "error";
  if (failOn === "auto") failOn = comparing ? "new" : "any";
  if (failOn === "never") return "pass";
  return code === 1 || (failOn === "any" && existing > 0) ? "fail" : "pass";
}

function issueLines(stdout) {
  // The CLI's Azure renderer escapes properties and multiline data. Pass
  // through only the finding records, never arbitrary process output.
  return stdout.split(/\r?\n/).filter(line =>
    /^##vso\[task\.logissue type=(?:error|warning);(?:sourcepath=[^;\]\r\n]*;)?(?:linenumber=\d+;)?code=RIPBI-[A-Z0-9-]+;\]/.test(line));
}

function scan(binary, options, comparison, pipeline) {
  const out = fs.mkdtempSync(path.join(options.temp, "ripbi-scan-"));
  const file = suffix => path.join(out, "ripbi." + suffix);
  const files = { sarifFile: file("sarif"), jsonFile: file("json"), markdownFile: file("md") };
  if (options.path.startsWith("-")) throw new Error("Use a relative or absolute project path.");
  const args = ["scan", "--no-input", "--no-color"];
  if (options.path) args.push(options.path);
  args.push(...comparison, "--json-file", files.jsonFile, "--sarif-file", files.sarifFile,
    "--markdown-file", files.markdownFile, options.logIssues ? "--azure-devops" : "--quiet",
    ...extraArgs(options.args));
  const result = spawnSync(binary, args, {
    cwd: options.cwd, encoding: "utf8", windowsHide: true, maxBuffer: 64 * 1024 * 1024,
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (result.error) throw result.error;
  if (!fs.existsSync(files.jsonFile)) {
    const reason = result.stderr?.trim().split(/\r?\n/).slice(-3).join(" ");
    throw new Error(reason || "No scan report was produced. Check the project and ripbi version.");
  }
  const data = JSON.parse(fs.readFileSync(files.jsonFile, "utf8"));
  const counts = {
    newFindings: data.summary?.findings,
    fixedFindings: data.compare?.fixed?.length ?? 0,
    existingFindings: data.compare?.existing ?? 0,
  };
  if (data.schema_version !== 1 || Object.values(counts).some(n => !Number.isSafeInteger(n) || n < 0)) {
    throw new Error("Unexpected scan JSON. Verify the selected ripbi release.");
  }
  if (options.logIssues) {
    for (const line of issueLines(result.stdout)) pipeline.issue(line);
  }
  for (const [key, value] of Object.entries({ ...counts, ...files })) {
    pipeline.setVariable(key, String(value), false, true);
  }
  pipeline.uploadSummary(files.markdownFile);
  if (options.publishSarif) pipeline.uploadArtifact("CodeAnalysisLogs", files.sarifFile, "CodeAnalysisLogs");
  return verdict(options.failOn, comparison.length > 0, result.status, counts.existingFindings);
}

module.exports = { extraArgs, issueLines, verdict, scan };
