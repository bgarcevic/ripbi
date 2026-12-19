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
   **Open file or folder…** accepts both files and folders.
2. Read **Reports to check**. Add report projects, PBIX or PBIT reports, RDL
   files, Excel workbooks, or folders to search. Select Excel files explicitly.
   The preview updates as you make changes.
3. Choose **Analyze model**, then open **Unused objects**. Select a finding
   to see why it appears. Filter by table, object name, or type to narrow
   the list.

**Unused tables** counts tables the scan found unused. They start collapsed.
Expand a table to inspect its reported members. **Unused objects in active
tables** counts individual findings. These tables start expanded, with
folder icons to show that only their listed members are flagged.

The **Unused members** column compares matching findings with the total of
each type in the table. Search and type filters expand matching groups.
The scan determines the table's status before filtering or comparing with a
baseline. **Largest first** ranks individual objects across tables when sizes
are available.

![AdventureWorks walkthrough showing lint findings, rule coverage, the Essential profile, an unused measure, and the inactive ShipDateKey relationship](../docs/media/ripbi-desktop.gif)

### Save and reopen a review

After a scan, select a finding and choose **Session → Save session…**. To
return to that review, choose **Session → Open session…**, drop the
`.ripbi-session` file onto the window, or pass its path to `ripbi-desktop`.
**Saved results** shows when the scan finished in UTC. The unused-object
filter, type, sort order, collapsed tables and selected object are restored.
You can also inspect broken references, date tables and coverage offline.

The file is JSON. It includes object names, dependency references, coverage
categories and locations, report selections, local paths and fingerprints
of the inputs. Treat it as sensitive project metadata. It excludes sign-in
state, model expressions, raw query rows and the diagnostic log. It does
not embed the project or a live dependency graph.

Opening a review checks local files without signing in or changing the
model. **Inputs** identifies missing, changed or unverifiable paths. Choose
**Locate…** to point to a moved file or folder, then save again to remember
the new location. A moved report can be scanned explicitly even if the PBIP
still references its old path. **Check inputs** refreshes the warnings.
**Analyze local files** or **Analyze changed inputs** starts a fresh scan
after a final check. The saved results remain visible if the new scan fails.

### Lint a project

Open a PBIP, a model file, or a report folder and choose **Lint project** in
local setup. The sidebar opens with **Lint** selected. If the project has a
local semantic model, you can switch to **Filter paths** and back to the same
findings. To scan the selected model and reports, choose **Analyze model**
under **Findings** in the sidebar. The scan opens **Unused objects** when it
finishes. Choose **Lint** to return to your lint findings.
A standalone model or thin report can run checks for its own metadata.
**Coverage** shows which rules could be checked for each input.

In the tenant form, **Advanced settings** lets you inspect downstream models,
dashboards and code. Inventory adds an independent listing of the model
workspace and each additional workspace you enter, one per line. Review
the preview again after changing scope. Open **Coverage** to inspect how
each artifact was discovered, its evidence path and any gaps. These rows
also appear when reopening an expanded CLI download offline.

For a project saved by `ripbi fetch`, open the downloaded folder. **Lint
project** and **Analyze model** both use the model and reports listed in
`ripbi.toml`. You can start **Analyze model** directly from the Lint sidebar.

In **Lint**, open **All models and reports**, type part of a name, and check
the inputs you want to see. You can search again to add another report. Earlier
selections stay checked. **Findings** and **Coverage** share the selection.
Choose **All models and reports** to reset it. The project verdict and exports
cover the full lint run.

The summary shows the finding count, threshold status, and active profile.
**Essential** is the default. In **Rules**, expand **Why Essential?** to see
how ripbi chose its checks. Open **Run settings → Project profile** to choose
**Minimal**, **Essential**, or **Full**. Selecting a profile saves it in
`ripbi.toml` and updates the results. Each finding shows the rule title,
affected object, severity and suggested action. Expand **Details** for its
rule ID, source file, line or JSON pointer, and any matching exceptions.

Full includes **Unused DAX variable** and **Hidden object with no references within the semantic model**. Enable either individually under **Rules** to keep using Essential. Removal candidates show potential savings when the model or the selected storage source supplies measurements.

The **Duplicate measures** rule appears alongside the other semantic-model
findings. Its card lists the measures that share each expression, including
measures defined in reports. Expand **Shared DAX** to read the expression or
**Details** to locate the declarations. When linting a report without a local
model, look for the rule under that report.

**Rules** lists errors first, followed by warnings and info. Search by name,
ID, scope or source, and filter by severity and enabled status. Choose
**Add rule pack…** to load a native ripbi pack or an existing Tabular Editor
`BPARules.json` for the project. Expand an imported rule to see its TOM
scope, category and any reason its expression was skipped.
**Copy starter YAML** gives you a report-page limit to adapt. Expand
a rule to change its severity, enable it, or adjust its supported limit.
Use **Ignore rule** for a project, a semantic model, or your personal settings.
**Saved exceptions** shows their scope and settings file and lets you remove
them. Tabular Editor annotations appear with their findings when you choose
**Show suppressed findings**. The suppressed count is the number of findings
covered by an ignore setting or BPA annotation. Expand a finding's **Details**
to see which exception applies.

The desktop and CLI read the same settings. Use **Export** to save the run as
JSON or SARIF. Under **Run settings → This run**, change the failure threshold,
strict coverage, or personal settings for the session. Choose **Run lint** to
reread changed files.

### Check a paginated report on its own

Choose **Open paginated report…** or drop an RDL file onto the start screen.
Use **Add RDL files…** to include more reports, then choose **Analyze reports**.
**Unused objects** lists unused report declarations, and **Broken references**
shows unresolved report references. To see which model objects an RDL query
uses, open the semantic model and add the RDL under **Reports to check**.

### Compare scans and attach evidence

Open **Comparison and evidence** in model setup, or **Compare scans** for a
standalone RDL. Choose **Edit inputs** to change a completed scan.

- **Choose baseline…** selects the folder in another checkout that corresponds
  to the current folder shown in setup. Findings views show what is new.
  Expand the comparison counts above the results to see fixed findings and
  any objects whose usage the baseline could not verify. A report selected
  outside the current project folder is shared by both scans.
- **Choose storage file…** attaches an ABF, a PBIX saved with data, or a VPAX
  export to a model that needs size estimates. PBIX and ABF models with an
  embedded catalog supply their own sizes. **Unused objects** shows the
  combined estimate and a **Largest first** option when findings have sizes.
  A ≥ marks a lower bound. [Storage sizes](../crates/ripbi-cli/docs/scan/storage.md)
- **Choose query log…** includes observed DAX and MDX usage from a workspace
  monitoring export. For a log covering multiple models, enter the model name
  or item ID. The scan and lineage use the same evidence. [Query export formats](../crates/ripbi-cli/docs/scan/queries.md)
- **Ignore ripbi_keep annotations** checks usage without changing the model.
  The scan, baseline, Inventory and Lineage all use this setting. Reports,
  logged queries and project ignore rules still apply. Clear the checkbox
  and analyze again to honor [keep annotations](../crates/ripbi-cli/docs/scan/keep.md).

Clearing an evidence file restores the project defaults from `ripbi.toml`
and automatic storage detection. Choose **Analyze again** to apply changes.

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
| Where is a broken reference? | Open **Broken references** for the report, page, visual and field well or filter. For a broken DAX expression, **Defined in** shows its source file and the declaration line when available. Expand **Report locations** to see affected bindings from this scan. |
| Which measures share an expression? | Open **Lint → Findings** and look for the **Duplicate measures** rule under the semantic model. Expand **Shared DAX** to read the expression. |
| Which tables use DirectQuery? | In **Inventory → Objects**, search for `DirectQuery`. Select a partition to compare its declared and effective modes. |
| How does a relationship filter rows? | In **Inventory → Objects**, filter by type and select a relationship. **Settings** shows its active state, cardinality, cross-filter direction, row-level security direction and referential integrity assumption. |
| Which visuals use this column or measure? | Select the field in **Inventory → Objects**. Under **Report usage**, follow a link to the visual. To start from a visual, open **Report fields** and search for its name. |
| What would a change to this measure affect? | Choose **Show lineage** on the object. Its dependencies appear on the left and its consumers on the right. Click a node to follow it. Hide **Objects** to give the graph more room. |
| Which source fields supply this visual? | Expand **Power Query column lineage** under **Lineage**. Search for a source field, query step, measure or visual. Expand a path to see input and output names. Click the model column or a measure to move the graph there. **Selected object only** narrows the paths. Dynamic steps show why tracing stopped. |
| Where did we use this expression? | In **Search expressions**, enter text from a DAX or Power Query expression. Each match includes its line and column. You can match case, use a regular expression, or restrict the search to one language. Double-click a result to see its lineage. |
| How can one table filter another? | In **Filter paths**, choose the **From** and **To** tables. Choose **Swap** to check the reverse direction. |

### Check what is used

Open **Inventory → Objects** and expand a table to browse its columns,
measures and other members. The table row shows how many columns and measures
are unused across the whole table, even when filters hide some members.
A used table can still contain unused columns.

Search by name or setting, then narrow the
list by table or type. **All**, **Used** and **Unused** count objects that
match those filters. Matching tables expand automatically. A dash in the
usage column marks a parent shown only to provide context. **Reset** clears all filters.

The **Usage details** column previews a page and visual for fields used
in reports. Hover for more locations or select a field for clickable links.
The details panel stays in place as you browse.

**Report fields** uses the same expandable rows. Expand a report, page and
visual to see its fields. Select a field to inspect the model object, or
double-click it to open lineage. Search opens matching branches automatically.

Select a measure to see its DAX and the objects it **Depends on**. Follow a
column to see which measures refer to it under **Used by**. A reference from
an unused measure alone leaves the column unused. **Report usage** identifies
direct bindings and shows which field connects a visual to an indirect dependency.

Usage covers the analyzed inputs before scan ignores and baseline comparisons.
Model requirements such as security roles can keep an object in use even without
a visual. Check reports and other consumers outside the analysis before removing
an unused object.

### Preview cleanup

Analyze a local TMDL project, then open **Cleanup preview**. Use **Remove**
on unused measures, columns or tables. Use **Keep** on a measure to give a
reason and protect its dependencies. Install tomix with `tx rm --from` on
PATH before choosing **Preview changes**. The worker edits a temporary
model and rescans it against the same reports and evidence.

Review the new breakage count, coverage, dependent changes and patch.
Complete coverage is required by default. Approve cascades separately.
**Export patch** writes a new file. **Export project copy** creates a new
`cleaned-project` folder under the chosen parent. External reports and
supplementary data stay at their original paths. If inputs changed, refresh
the scan and preview again. **Discard preview** clears the choices. See the
[CLI example](../crates/ripbi-cli/docs/scan/tx-rm.md) for a repeatable review.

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

Choose **Cancel** during preview, export, or analysis to return to tenant setup.
An in-flight request can take a moment to finish. Cancelling during export
discards the downloaded definitions. If ripbi has started saving the project,
it finishes that write and keeps the files.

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

Add `--lint` after the project path to open **Lint → Findings** with the
project’s selected profile. For example:

```sh
cargo run --manifest-path desktop-egui/Cargo.toml -- "samples/Revenue Opportunities.pbip" --lint
```

Add `--broken` to open **Broken references** after the scan. This sample has
a broken field in the **Colors sold** card on **Overview**.

```sh
cargo run --manifest-path desktop-egui/Cargo.toml -- crates/ripbi-cli/tests/fixtures/broken-visual-pbip/Broken.pbip --broken
```

Use `--setup` after the project path to review reports before scanning.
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
| Typography and colors | `src/theme.rs` sets both themes. The app embeds [IBM Plex](https://github.com/IBM/plex) Sans and Mono from `assets/fonts/` under the [SIL Open Font License](assets/fonts/LICENSE-IBM-Plex.txt). |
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
