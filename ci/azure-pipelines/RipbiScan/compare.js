"use strict";

const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

function reference(compare, reason, branch) {
  if (compare === "auto") compare = reason === "PullRequest" ? "base" : "none";
  if (compare === "none") return undefined;
  if (compare === "base") {
    if (!branch) throw new Error("Comparing to base requires a pull request target branch.");
    compare = branch.startsWith("refs/") ? branch : "refs/heads/" + branch;
  }
  // Accept one name or commit. Disallow fetch options, refspec destinations,
  // wildcards and revision syntax. Git validates the remaining ref syntax.
  if (!compare || compare.startsWith("-") || compare.startsWith("+") || /[\s:*?~^\\\[\0]/.test(compare)) {
    throw new Error("Compare must be one Git branch, tag or commit.");
  }
  return { ref: compare, label: compare.replace(/^refs\/(heads|tags)\//, "") };
}

function git(cwd, args, env = process.env) {
  try {
    return execFileSync("git", args, {
      cwd, env, windowsHide: true, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: 120000,
    }).trim();
  } catch {
    // Git's stderr may quote a remote URL containing credentials.
    throw new Error("Git " + args[0] + " failed. Check the comparison ref and checkout permissions.");
  }
}

function authenticated(env, origin, repository, token) {
  if (!token || !repository) return env;
  const remote = new URL(origin);
  const expected = new URL(repository);
  if (remote.protocol !== "https:" || remote.origin !== expected.origin ||
      remote.pathname !== expected.pathname || remote.password || remote.search || remote.hash) {
    throw new Error("The Azure Repos checkout does not match the build repository.");
  }
  // Never send the job token to an unrelated remote or pass it in argv.
  const key = "http." + remote.origin + remote.pathname + ".extraheader";
  return {
    ...env, GIT_CONFIG_COUNT: "2", GIT_CONFIG_KEY_0: key, GIT_CONFIG_VALUE_0: "AUTHORIZATION: bearer " + token,
    GIT_CONFIG_KEY_1: "http.followRedirects", GIT_CONFIG_VALUE_1: "false",
  };
}

function withBase(cwd, temp, compare, auth, scan) {
  if (!compare) return scan([]);
  git(cwd, ["check-ref-format", "--allow-onelevel", compare.ref]);
  let env = { ...process.env, GIT_TERMINAL_PROMPT: "0" };
  if (auth?.token) {
    env = authenticated(env, git(cwd, ["remote", "get-url", "origin"]), auth.repository, auth.token);
  }
  git(cwd, ["fetch", "--no-tags", "--depth=1", "origin", compare.ref], env);
  const commit = git(cwd, ["rev-parse", "--verify", "FETCH_HEAD^{commit}"]);
  const scratch = fs.mkdtempSync(path.join(temp, "ripbi-base-"));
  const base = path.join(scratch, "checkout");
  let added = false;
  try {
    git(cwd, ["worktree", "add", "--detach", base, commit]);
    added = true;
    return scan(["--compare-root", base, "--compare-label", compare.label]);
  } finally {
    try {
      if (added) git(cwd, ["worktree", "remove", "--force", base]);
    } finally {
      fs.rmSync(scratch, { recursive: true, force: true, maxRetries: 3 });
    }
  }
}

module.exports = { reference, authenticated, withBase };
