"use strict";

const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const { execFileSync } = require("node:child_process");

const REPO = "https://github.com/bgarcevic/ripbi";
const TARGETS = {
  "linux-x64": "x86_64-unknown-linux-gnu",
  "linux-arm64": "aarch64-unknown-linux-gnu",
  "darwin-arm64": "aarch64-apple-darwin",
  "win32-x64": "x86_64-pc-windows-msvc",
};

function platform(os = process.platform, arch = process.arch) {
  const target = TARGETS[os + "-" + arch];
  if (!target) throw new Error(`No ripbi release for ${os}/${arch}. Check the agent architecture.`);
  const win = os === "win32";
  return { target, exe: win ? "rib.exe" : "rib", suffix: win ? "zip" : "tar.gz" };
}

async function release(value, request = fetch) {
  if (value === "latest") {
    // Use the release-page redirect so shared agents avoid GitHub API quotas.
    const response = await request(REPO + "/releases/latest", {
      method: "HEAD", redirect: "manual", signal: AbortSignal.timeout(30000),
    });
    const location = response.headers.get("location");
    const tag = location && new URL(location, REPO);
    const prefix = REPO + "/releases/tag/";
    if (!tag || !tag.href.startsWith(prefix) || response.status < 300 || response.status >= 400) {
      throw new Error("Cannot resolve the latest ripbi release. Pin the version input and retry.");
    }
    value = tag.href.slice(prefix.length);
  }
  if (!/^v?(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/.test(value)) {
    throw new Error("Use latest or a release version like 0.18.2.");
  }
  return value.replace(/^v/, "");
}

async function verify(file, sums, archive) {
  const expected = sums.split(/\r?\n/).flatMap(line => {
    const match = /^([a-fA-F0-9]{64})\s+\*?(.+)$/.exec(line);
    return match && match[2] === archive ? [match[1].toLowerCase()] : [];
  });
  if (expected.length !== 1) throw new Error("Missing or ambiguous checksum for " + archive);
  const hash = createHash("sha256");
  for await (const chunk of fs.createReadStream(file)) hash.update(chunk);
  if (hash.digest("hex") !== expected[0]) throw new Error("Checksum mismatch for " + archive);
}

function validate(bin, version) {
  const actual = execFileSync(bin, ["--version"], {
    encoding: "utf8", windowsHide: true, timeout: 15000, stdio: ["ignore", "pipe", "pipe"],
  }).trim();
  if (actual !== "ripbi " + version) throw new Error("Unexpected ripbi version in " + bin);
  return bin;
}

async function install(value, temp, tools, target = platform(), check = validate) {
  const version = await release(value);
  const cached = tools.findLocalTool("ripbi", version, target.target);
  if (cached) return check(path.join(cached, target.exe), version);
  const folder = fs.mkdtempSync(path.join(temp, "ripbi-install-"));
  try {
    const archive = `ripbi-${version}-${target.target}.${target.suffix}`;
    const base = REPO + "/releases/download/v" + version + "/";
    const download = name => tools.downloadToolWithRetries(base + name, path.join(folder, name));
    const sums = fs.readFileSync(await download("sha256sums.txt"), "utf8");
    const file = await download(archive);
    await verify(file, sums, archive);
    const extract = target.suffix === "zip" ? tools.extractZip : tools.extractTar;
    const unpacked = await extract(file, path.join(folder, "extracted"));
    const binary = path.join(unpacked, "ripbi-" + version, target.exe);
    if (!fs.lstatSync(binary).isFile()) throw new Error("Missing release executable.");
    if (target.suffix !== "zip") fs.chmodSync(binary, 0o755);
    check(binary, version);
    const directory = await tools.cacheFile(binary, target.exe, "ripbi", version, target.target);
    return check(path.join(directory, target.exe), version);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true, maxRetries: 3 });
  }
}

module.exports = { platform, release, verify, install };
