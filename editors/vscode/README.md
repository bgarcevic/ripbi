# ripbi for Power BI

See which TMDL objects have no path from a report, count the visuals
that bind each measure or column and inspect a field's dependencies.
The extension uses the local ripbi CLI. It has no language server,
tenant connection or model writer.

## Try it locally

1. Install a matching `rib` or `ripbi` executable. For this preview, run
   `cargo build --locked --bin rib` at the repository root. Check that
   `rib scan --help` includes `--declarations`.
2. Install the QA VSIX via **Extensions → Install from VSIX…**. To build
   it yourself, run the commands below from `editors/vscode` with Node
   22 or newer and npm.
3. Open and trust a local folder containing a `.SemanticModel` folder and
   its connected `.Report` folders. Set **ripbi › Executable** in user
   settings to an absolute path if `rib` is absent from PATH.
4. Open a table's `.tmdl` file or run **ripbi: Scan project**. You can use
   this extension alongside Microsoft's TMDL extension.

```sh
npm ci --ignore-scripts
npm test
npm run package
code --install-extension ripbi.vsix
```

Unused declarations have a hint tagged *Unnecessary*. Hover over the line
to read the reason, including other dead objects that reference it. Enable
`editor.showUnused` for dimming. An incomplete scan adds a warning. A model
can still have consumers outside the workspace.

A CodeLens above each measure and column counts **direct** visual bindings.
Roles, bookmarks and mobile layouts of the same visual count once. A field
can be used indirectly by another measure even when the direct count is zero.
Click the lens or run **ripbi: Show dependencies** on a declaration to open
a read-only view of its dependencies, affected objects and report bindings.
The panel is a snapshot. Reopen it after edits.

## Scope and settings

ripbi scans saved files. Report and model saves, creations and deletions
trigger a debounced refresh. A new scan cancels pending work for that model.
A changed binding also refreshes the previous model. The CLI resolves report
pairing within the workspace folder with `--model` and `--report`. Visual
counts use a single grouped `deps --impact --consumer visual --depth 1`
request per model. Missing reports and CLI errors appear in **Output → ripbi**.

| Setting | Default | Effect |
|---|---|---|
| `ripbi.executable` | `rib` | Machine-level path or CLI name. Commands run without a shell. |
| `ripbi.scanOnSave` | `true` | Scan on opening a model file and refresh when local inputs change. |
| `ripbi.debounceMs` | `500` | Wait between 100 and 10,000 ms after the last change. |
| `ripbi.codeLens` | `true` | Show visual counts and enable the grouped bindings query. |

The extension is disabled in untrusted or virtual workspaces. It has no
runtime npm dependencies. Only the extension files, README, metadata and
license belong in the VSIX.

## Verify the extension

Run `npm run test:host` with a display available. The test runner uses a
new temporary VS Code profile and a copy of the miniature PBIP fixture.
Set `VSCODE_EXECUTABLE_PATH` to an existing VS Code executable or let the
test harness fetch the pinned build. On headless Linux, use
`xvfb-run -a npm run test:host`. The tests remove and restore the only
visual, save a different binding and inspect diagnostics, hover text,
CodeLens and the dependency panel. They never edit the original fixture.

## Maintainer distribution

CI produces `ripbi.vsix` for review. The proposed publisher namespace is
`bgarcevic`. Verify ownership in both registries before publishing, choose
an unused version, and review the exact VSIX with the matching CLI.
Follow the [VS Code Marketplace guide](https://code.visualstudio.com/api/working-with-extensions/publishing-extension)
and the [Open VSX publishing guide](https://github.com/eclipse/openvsx/wiki/Publishing-Extensions)
to create publisher accounts and configure credentials outside the repo.
The **VS Code preview** workflow defaults to packaging only. After review
on main, run it manually once per registry. The publish job uses the tested
VSIX from that run and the `vscode-marketplaces` environment. Configure
reviewers and the `VSCE_PAT` and [`OVSX_PAT`](https://github.com/eclipse-openvsx/openvsx/blob/main/cli/README.md)
secrets there. Pull requests cannot run the publishing job.
