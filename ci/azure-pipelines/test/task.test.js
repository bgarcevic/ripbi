"use strict";

const assert = require("node:assert/strict");
const test = require("node:test");
const path = require("node:path");
const fs = require("node:fs");
const os = require("node:os");
const crypto = require("node:crypto");
const { platform, release, install, verify } = require("../RipbiScan/install");
const { reference, authenticated } = require("../RipbiScan/compare");
const { verdict, extraArgs, issueLines } = require("../RipbiScan/scan");
const definition = require("../RipbiScan/task.json");

test("the published major, handler, inputs and outputs form the public interface", () => {
  assert.equal(definition.version.Major, 1);
  assert.equal(definition.execution.Node24.target, "index.js");
  assert.deepEqual(definition.inputs.map(i => i.name),
    ["path", "compare", "failOn", "version", "logIssues", "publishSarif", "args"]);
  assert.ok(definition.outputVariables.find(v => v.name === "verdict"));
});

test("only released operating system and architecture pairs are selected", () => {
  assert.equal(platform("linux", "arm64").target, "aarch64-unknown-linux-gnu");
  assert.equal(platform("linux", "x64").target, "x86_64-unknown-linux-gnu");
  assert.equal(platform("darwin", "arm64").target, "aarch64-apple-darwin");
  assert.equal(platform("win32", "x64").target, "x86_64-pc-windows-msvc");
  assert.throws(() => platform("darwin", "x64"), /No ripbi release/);
});

test("version selection follows only the ripbi release tag redirect", async () => {
  const redirect = location => async () => ({ status: 302, headers: new Headers({ location }) });
  assert.equal(await release("v1.2.3"), "1.2.3");
  assert.equal(await release("latest", redirect("/bgarcevic/ripbi/releases/tag/v0.18.2")), "0.18.2");
  await assert.rejects(release("latest", redirect("https://example.invalid/releases/tag/v1.2.3")));
  for (const value of ["../main", "0.1", "v1.0.0/extra", "01.2.3"]) await assert.rejects(release(value));
});

test("checksums must identify exactly one matching asset", async t => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ripbi-asset-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const file = path.join(dir, "asset.zip");
  fs.writeFileSync(file, "test");
  const sum = crypto.createHash("sha256").update("test").digest("hex");
  await verify(file, sum + "  asset.zip\r\n", "asset.zip");
  await assert.rejects(verify(file, sum + "  other.zip\n", "asset.zip"), /Missing/);
  await assert.rejects(verify(file, (sum + "  asset.zip\n").repeat(2), "asset.zip"), /ambiguous/);
  fs.appendFileSync(file, "changed");
  await assert.rejects(verify(file, sum + "  asset.zip\n", "asset.zip"), /mismatch/);
});

for (const [osName, arch] of [["linux", "x64"], ["win32", "x64"], ["darwin", "arm64"]]) {
  test("verify before extraction and reuse the exact tool cache on " + osName, async t => {
    const target = platform(osName, arch);
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ripbi-cache-"));
    t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
    const archive = `ripbi-1.0.0-${target.target}.${target.suffix}`;
    const digest = crypto.createHash("sha256").update(archive).digest("hex");
    let downloads = 0, cached, damaged = true, extracted = 0;
    const tools = {
      findLocalTool(name, version, triple) {
        assert.deepEqual([name, version, triple], ["ripbi", "1.0.0", target.target]);
        return cached;
      },
      async downloadToolWithRetries(url, file) {
        downloads++;
        assert.ok(url.startsWith("https://github.com/bgarcevic/ripbi/releases/download/v1.0.0/"));
        fs.writeFileSync(file, url.endsWith("sha256sums.txt") ? digest + "  " + archive : damaged ? "bad" : archive);
        return file;
      },
      [target.suffix === "zip" ? "extractZip" : "extractTar"]: async (file, dest) => {
        extracted++;
        assert.equal(path.basename(file), archive);
        fs.mkdirSync(path.join(dest, "ripbi-1.0.0"), { recursive: true });
        fs.writeFileSync(path.join(dest, "ripbi-1.0.0", target.exe), "binary");
        return dest;
      },
      async cacheFile(bin, name, tool, version, triple) {
        assert.deepEqual([name, tool, version, triple], [target.exe, "ripbi", "1.0.0", target.target]);
        cached = path.join(dir, "cached");
        fs.mkdirSync(cached);
        fs.copyFileSync(bin, path.join(cached, name));
        return cached;
      },
    };
    const get = () => install("1.0.0", dir, tools, target, binary => fs.readFileSync(binary, "utf8"));
    await assert.rejects(get(), /mismatch/);
    assert.equal(extracted, 0);
    assert.deepEqual(fs.readdirSync(dir), []);
    damaged = false;
    assert.equal(await get(), "binary");
    assert.equal(await get(), "binary");
    assert.equal(extracted, 1);
    assert.equal(downloads, 4);
    assert.deepEqual(fs.readdirSync(dir), ["cached"]);
  });
}

test("all policies honor scanner failures and existing versus new counts", () => {
  for (const policy of ["any", "auto", "new", "never"]) {
    assert.equal(verdict(policy, true, 2, 0), "error");
    assert.equal(verdict(policy, false, null, 0), "error");
    assert.equal(verdict(policy, true, 1, 0), policy === "never" ? "pass" : "fail");
  }
  assert.equal(verdict("auto", true, 0, 3), "pass");
  assert.equal(verdict("any", true, 0, 3), "fail");
  assert.equal(verdict("auto", false, 1, 0), "fail");
  assert.throws(() => verdict("bad", true, 1, 2), /Invalid/);
});

test("PR names, explicit tags and untrusted refspecs are kept distinct", () => {
  assert.deepEqual(reference("auto", "PullRequest", "main"), { ref: "refs/heads/main", label: "main" });
  assert.deepEqual(reference("auto", "PullRequest", "refs/heads/main"), reference("base", "", "main"));
  assert.equal(reference("refs/tags/v1.0.0").label, "v1.0.0");
  assert.equal(reference("auto", "IndividualCI"), undefined);
  assert.equal(reference("none", "PullRequest", "main"), undefined);
  for (const ref of ["+a:b", "--upload-pack=foo", "a b", "a:*", "base"]) assert.throws(() => reference(ref));
});

test("the comparison token is limited to the expected HTTPS repository", () => {
  const remote = "https://dev.azure.com/tenant/project/_git/repo";
  const config = authenticated({}, remote, remote, "fixture");
  assert.equal(config.GIT_CONFIG_KEY_0, "http." + remote + ".extraheader");
  assert.equal(config.GIT_CONFIG_VALUE_1, "false");
  assert.throws(() => authenticated({}, remote + "-other", remote, "fixture"));
  assert.throws(() => authenticated({}, "http://example.invalid", "http://example.invalid", "fixture"));
});

test("filters are passed as argv and only finding lines reach the logging channel", () => {
  assert.deepEqual(extraArgs(" --type  measure --strict "), ["--type", "measure", "--strict"]);
  assert.throws(() => extraArgs("--json-file=outside"));
  assert.throws(() => extraArgs("--compare-root other"));
  const warning = "##vso[task.logissue type=warning;sourcepath=Sales.tmdl;linenumber=2;code=RIPBI-UNUSED-MEASURE;]Unused";
  assert.deepEqual(issueLines("##vso[task.complete result=Succeeded;]\n" + warning + "\r\nignored\n"), [warning]);
});
