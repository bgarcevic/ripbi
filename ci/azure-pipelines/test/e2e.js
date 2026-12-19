"use strict";

// Invoke the real Node entry point with agent-style environment variables,
// using the built CLI in an isolated tool cache. In action.yml the working
// tree is exactly the one just scanned by the Azure steps template.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { execFileSync } = require("node:child_process");
const { pathToFileURL } = require("node:url");
const { platform } = require("../RipbiScan/install");

const root = path.resolve(__dirname, "../../..");
const hostedScenario = Boolean(process.argv[2] && process.env.RUNNER_TEMP);
const binary = process.env.RIPBI_TEST_BINARY || path.join(root, "target", hostedScenario ? "release" : "debug", platform().exe);
const entry = process.env.RIPBI_TASK_ENTRY || (hostedScenario
  ? path.join(process.env.RUNNER_TEMP, "ado-task/RipbiScan/index.js")
  : path.join(__dirname, "../RipbiScan/index.js"));
const version = execFileSync(binary, ["--version"], { encoding: "utf8" }).trim().split(" ")[1];
const sandbox = fs.mkdtempSync(path.join(os.tmpdir(), "ripbi agent "));
const temp = path.join(sandbox, "temp");
const tools = path.join(sandbox, "tools");

function seedCache() {
  const { exe, target } = platform();
  const folder = path.join(tools, "ripbi", version, target);
  fs.mkdirSync(folder, { recursive: true });
  fs.copyFileSync(binary, path.join(folder, exe));
  fs.writeFileSync(folder + ".complete", "");
  fs.mkdirSync(temp);
}

function exercise(repository, scenario) {
  const branch = scenario === "branch";
  const overrides = {
    branch: { INPUT_FAILON: "never" },
    clean: { SYSTEM_PULLREQUEST_TARGETBRANCH: "main" },
    orphan: {},
    any: { INPUT_FAILON: "any", INPUT_LOGISSUES: "false", INPUT_PUBLISHSARIF: "false" },
    invalid: { INPUT_FAILON: "never", INPUT_PATH: "missing.pbip" },
    filtered: { INPUT_COMPARE: "none", INPUT_ARGS: "--type measure --strict", INPUT_FAILON: "never" },
  };
  if (!Object.hasOwn(overrides, scenario)) throw new Error("Unknown scenario");
  const env = {
    ...process.env, AGENT_VERSION: "4.265.1", AGENT_TEMPDIRECTORY: temp, AGENT_TOOLSDIRECTORY: tools,
    SYSTEM_DEFAULTWORKINGDIRECTORY: repository, BUILD_REPOSITORY_PROVIDER: "GitHub",
    BUILD_REASON: branch ? "IndividualCI" : "PullRequest", SYSTEM_PULLREQUEST_TARGETBRANCH: "refs/heads/main",
    INPUT_PATH: "Mini.pbip", INPUT_VERSION: version, ...overrides[scenario],
  };
  const stdout = execFileSync(process.execPath, [entry], { env, cwd: repository, encoding: "utf8" });
  const variables = Object.fromEntries([...stdout.matchAll(/##vso\[task\.setvariable variable=(\w+);isOutput=true;[^\]]*\]([^\r\n]*)/g)]
    .map(match => [match[1], match[2].replaceAll("%AZP25", "%")]));
  const failed = ["orphan", "any", "invalid"].includes(scenario);
  assert.ok(stdout.includes("task.complete result=" + (failed ? "Failed" : "Succeeded")), stdout);
  assert.equal(variables.verdict, scenario === "invalid" ? "error" : failed ? "fail" : "pass", stdout);
  assert.ok(!fs.readdirSync(temp).some(n => n.startsWith("ripbi-base-")), "checkout leaked");
  if (scenario === "invalid") return;
  const count = { orphan: 1, clean: 0, any: 0, branch: 2, filtered: 1 }[scenario];
  assert.equal(variables.newFindings, String(count), stdout);
  assert.equal(variables.fixedFindings, "0");
  assert.equal(variables.existingFindings, branch || scenario === "filtered" ? "0" : "2");
  assert.equal(JSON.parse(fs.readFileSync(variables.jsonFile)).summary.findings, count);
  assert.equal(JSON.parse(fs.readFileSync(variables.sarifFile)).version, "2.1.0");
  assert.ok(stdout.includes("##vso[task.uploadsummary]"));
  if (scenario === "orphan") {
    assert.match(fs.readFileSync(variables.markdownFile, "utf8"), /2 already in .main./);
    assert.equal((stdout.match(/code=RIPBI-UNUSED-MEASURE;/g) || []).length, 1);
  }
  if (scenario === "any") {
    assert.ok(!stdout.includes("artifact.upload") && !stdout.includes("code=RIPBI-"));
  } else {
    assert.equal((stdout.match(/code=RIPBI-UNUSED-/g) || []).length, count);
    assert.ok(stdout.includes("artifactname=CodeAnalysisLogs;"));
    assert.ok(stdout.indexOf("artifact.upload") < stdout.indexOf("task.complete"));
  }
  console.log(`RipbiScan@1 ${scenario}: ${variables.verdict}, ${count} findings`);
}

function local() {
  const origin = path.join(sandbox, "seed");
  const git = (cwd, ...args) => execFileSync("git", args, { cwd, stdio: "pipe" });
  fs.cpSync(path.join(root, "crates/ripbi-cli/tests/fixtures/mini-pbip"), origin, { recursive: true });
  git(origin, "init", "-q", "-b", "main");
  git(origin, "config", "user.name", "Integration test");
  git(origin, "config", "user.email", "test@example.invalid");
  git(origin, "config", "commit.gpgsign", "false");
  git(origin, "add", ".");
  git(origin, "commit", "-qm", "Base");
  git(origin, "switch", "-qc", "orphan");
  const table = path.join(origin, "Mini.SemanticModel/definition/tables/Sales.tmdl");
  fs.writeFileSync(table, fs.readFileSync(table, "utf8").replace("\tcolumn Amount",
    "\tmeasure 'Draft KPI' = 1\n\n\tcolumn Amount"));
  git(origin, "commit", "-qam", "Orphan");
  git(origin, "switch", "-qc", "clean", "main");
  fs.writeFileSync(path.join(origin, "README.md"), "# Test\n");
  git(origin, "add", ".");
  git(origin, "commit", "-qm", "Unrelated");
  for (const branch of ["orphan", "clean"]) {
    const repo = path.join(sandbox, branch);
    git(sandbox, "clone", "-q", "--depth=1", "--branch", branch, pathToFileURL(origin).href, repo);
    exercise(repo, branch);
    if (branch === "clean") {
      for (const name of ["branch", "any", "invalid", "filtered"]) exercise(repo, name);
    }
    const trees = execFileSync("git", ["worktree", "list", "--porcelain"], { cwd: repo, encoding: "utf8" });
    assert.equal((trees.match(/^worktree /gm) || []).length, 1);
  }
}

try {
  seedCache();
  if (process.argv[2]) exercise(process.cwd(), process.argv[2]);
  else local();
} finally {
  fs.rmSync(sandbox, { recursive: true, force: true, maxRetries: 3 });
}
