const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { runTests } = require("@vscode/test-electron");

async function main() {
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), "ripbi-host-"));
  const project = path.join(temp, "Test project");
  const user = path.join(temp, "profile");
  const root = path.resolve(__dirname, "../../..");
  const binary = path.join(root, "target/debug", process.platform === "win32" ? "rib.exe" : "rib");
  try {
    fs.accessSync(binary);
    fs.cpSync(path.join(root, "crates/ripbi-cli/tests/fixtures/mini-pbip"), project, { recursive: true });
    fs.mkdirSync(path.join(user, "User"), { recursive: true });
    fs.writeFileSync(path.join(user, "User/settings.json"), JSON.stringify({
      "ripbi.executable": binary, "ripbi.debounceMs": 150, "workbench.startupEditor": "none",
      "telemetry.telemetryLevel": "off", "extensions.autoCheckUpdates": false,
    }));
    await runTests({
      vscodeExecutablePath: process.env.VSCODE_EXECUTABLE_PATH,
      version: "1.105.1",
      extensionDevelopmentPath: process.env.RIPBI_EXTENSION_PATH || path.resolve(__dirname, ".."),
      extensionTestsPath: path.resolve(__dirname, "host.cjs"),
      launchArgs: [project, "--disable-extensions", "--disable-telemetry", "--disable-gpu",
        "--user-data-dir=" + user, "--extensions-dir=" + path.join(temp, "extensions")],
    });
  } finally {
    fs.rmSync(temp, { recursive: true, force: true, maxRetries: 3 });
  }
}

main().catch(error => {
  console.error(error);
  process.exitCode = 1;
});
