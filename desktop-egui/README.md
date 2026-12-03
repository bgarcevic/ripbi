# ripbi desktop (experimental)

Use the desktop app to find unused objects in a Power BI model and see which
reports and visuals use a field. For example, before removing a measure, you
can select it, follow its references, and check which reports the scan covered.

## Run

Download the `ripbi-desktop` archive for Windows x64, macOS on Apple silicon,
or Linux x64. Extract it and open `ripbi-desktop.exe`, `ripbi.app`, or
`ripbi-desktop`. [Release downloads](https://github.com/bgarcevic/ripbi/releases/latest)

On an Apple silicon Mac, you can also install the latest release into
`~/Applications` by running:

```sh
curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install-desktop.sh | sh
```

The installer verifies the release checksum and installs the app bundle. Open
`~/Applications/ripbi.app` in Finder. If macOS asks you to verify the developer,
follow [Apple's first-launch instructions](https://support.apple.com/en-us/102445).

On Windows x64, run this command in PowerShell to install the desktop release
for your user:

```powershell
irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install-desktop.ps1 | iex
```

Open `%LOCALAPPDATA%\Programs\ripbi\ripbi-desktop.exe` to launch it.
On either platform, set `RIPBI_VERSION` before running the installer to select
a release, or set `RIPBI_DESKTOP_INSTALL_DIR` to choose another folder.

### Analyze a local model

1. Open a `.pbip` project, a semantic model folder, or a model file such as a
   PBIX, PBIT, BIM, or ABF. You can also drag it onto the window. On macOS,
   **Open model…** accepts both files and folders.
2. Read **Reports to check**. If a team uses another report with this model,
   add its project or a folder to search. The preview updates as you make changes.
3. Choose **Analyze model**, then open **Unused objects**. Select a finding
   to see why it appears. Filter by table, object name, or type to narrow
   the list.

![AdventureWorks walkthrough from report selection to the ShipDateKey inspector and a highlighted three-hop filter path](../docs/media/ripbi-desktop.gif)

### Check what the scan covered

The report names above each results view belong to the last completed scan.
Open **Scan coverage** to see the totals, expand a report and a page to see
its visuals, or read the parser notices and logs below them.

If a report is missing, choose **Edit inputs**, add it, and choose
**Analyze again**. **Back to results** takes you to the previous scan while
you decide. **Export last scan** saves those results and their diagnostics,
including while a new scan is pending.

### Choose a view

| What do you want to know? | Where to look |
| --- | --- |
| Which visuals use this column or measure? | In **Inventory**, choose **Model → reports** and expand the field. For the fields used by a particular visual, choose **Reports → model**. |
| What would a change to this measure affect? | Choose **Show lineage** on the object. Its dependencies appear on the left and its consumers on the right. Click a node to follow it. Hide **Objects** to give the graph more room. |
| Where did we use this expression? | In **Search expressions**, enter text from a DAX or Power Query expression. Each match includes its line and column. You can match case, use a regular expression, or restrict the search to one language. Double-click a result to see its lineage. |
| How can one table filter another? | In **Filter paths**, choose the **From** and **To** tables. Choose **Swap** to check the reverse direction. |

### Follow a filter path

In the AdventureWorks sample, choose **Date** as **From** and **Sales** as
**To**. The solid arrow is the active order-date relationship. Turn on
**Include inactive relationships** to see the dashed due-date and ship-date
arrows. Select **ShipDateKey** to inspect the join columns, cardinality,
cross-filter direction, and active state. The details also show the **By Ship
Date** calculation item in the **Date Role** group. Measures from the model
and checked reports appear here when they directly call `USERELATIONSHIP` on
the selected columns.

To find routes without choosing two tables first, open **Long paths (3+ hops)**.
One hop is one relationship. The menu lists routes of three or more hops
across the model, longest first, ten per page. It follows the inactive setting.
Pick a route to highlight its exact relationships, even when other routes
connect the same tables. Switch between **Graph** and **List** to see the same
route as a diagram or as a sequence of steps.

From local model setup, **Explore filter paths** also works before you run
a report scan. After a scan, open **Explore → Filter paths** in the sidebar.

### Get a model from your tenant

1. Open **Tenant**, choose **Sign in with Microsoft**, and pick your work or
   school account in your browser.
2. The workspace list opens after sign-in. Select a workspace to open its
   semantic models. You can also enter names or paste a model or report link.
3. Choose **Preview reports** and review which downstream reports can be
   downloaded. Pick a download folder, then choose **Fetch & analyze** to
   save the project locally and scan it.

Browser sign-in works without Azure CLI. Tokens stay in memory for the
desktop session. Use **Switch account** or **Sign out** on the Tenant screen.
Microsoft Entra identifies the browser sign-in as Power BI Desktop, the
public client used for this flow. [Microsoft's first-party app list](https://learn.microsoft.com/en-us/power-platform/admin/apps-to-allow)

**Advanced settings** also offers Azure CLI, an environment token, and
service-principal credentials.

### Run from the repository

With Rust installed, run the app from the repository root. Passing the sample
project opens it and starts the scan.

```sh
cargo run --manifest-path desktop-egui/Cargo.toml -- "samples/AdventureWorks Sales.pbip"
```

Add `--setup` after the project path to review reports before scanning.
This command opens the Date → Sales example with inactive relationships visible.

```sh
cargo run --manifest-path desktop-egui/Cargo.toml -- "samples/AdventureWorks Sales.pbip" --from Date --to Sales --include-inactive
```

Omit the project path to open the start screen. Use
`cargo run --manifest-path desktop-egui/Cargo.toml -- --tenant` for Tenant setup.

### Updates and appearance

Release builds download and verify available updates in the background. When
one is ready, choose **Restart to update**. Set `RIPBI_NO_UPDATE_CHECK` to
turn off the check. Source builds use the version you compile. The header's
theme button cycles through system, light, and dark. The app remembers your
choice and window size.

## Design

The desktop app is a standalone Rust package built with egui and eframe.
It calls `ripbi-app` directly. Its own Cargo workspace and lockfile keep GUI
dependencies out of the CLI build.

| To work on… | Start here |
| --- | --- |
| Scanning and export | `src/analysis.rs` runs the same scan pipeline as the CLI on a worker thread. **Scan coverage** shows its notes. The JSON export contains `{ result, diagnostics }`, with the CLI's schema v1 scan output under `result`. |
| Tenant downloads | `src/fetching.rs` runs the fetch worker and passes questions about report coverage or model selection back to the UI. |
| Lineage and inventory | `src/lineage.rs` and `src/inventory.rs` use the dependency explorer to connect model objects, reports, and visuals. |
| The window and the demo | `src/main.rs` draws the UI. `src/demo.rs` records the walkthrough GIF headlessly and contains the recording command. |

The desktop workflow builds and tests the app on all three platforms. Run
these checks locally from the repository root.

```sh
cargo clippy --manifest-path desktop-egui/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path desktop-egui/Cargo.toml
```

## Icon

`src/brand.rs` defines the mark once. It paints the header logo and the
running window's icon, and its tests generate the files each platform reads
from disk into `assets/`. Run this on macOS to regenerate all three assets.
The macOS test uses `iconutil` to build the standard and Retina sizes and
check their decoded pixels against the mark.

```sh
RIPBI_WRITE_ICONS=1 cargo test --manifest-path desktop-egui/Cargo.toml
```

- **Windows**: `build.rs` embeds `assets/ripbi.ico` in the exe (via `windres` or
  `rc.exe`), so Explorer, shortcuts and the taskbar show it.
- **macOS**: a bare binary has no icon; the release workflow wraps it in
  `ripbi.app` with `assets/ripbi.icns`. Locally, `cargo bundle --release`
  (cargo-bundle) does the same.
- **Linux**: copy `assets/ripbi.png` to
  `~/.local/share/icons/hicolor/256x256/apps/` and `assets/ripbi.desktop` to
  `~/.local/share/applications/`; the window's app id `ripbi` ties them together.
