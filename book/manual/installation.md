# Installation and quickstart

<!-- Mirrors the README's Install and Quickstart sections — keep them in sync. -->

## Install

On macOS or Linux, run this in a terminal.

```sh
curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.sh | sh
```

On Windows, run this in PowerShell.

```powershell
irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.ps1 | iex
```

The installers check the download's SHA-256 checksum and install two names for
the same tool, `ripbi` and `rib`. The default directory is `~/.local/bin` on
macOS and Linux and `%USERPROFILE%\.local\bin` on Windows. Run
`ripbi --version` to check your installation. If you already use Cargo, you
can install the CLI with `cargo install ripbi`.

## Quickstart

Try the AdventureWorks project, which includes both a model and a report.

```sh
git clone https://github.com/bgarcevic/ripbi.git
cd ripbi
ripbi scan "samples/AdventureWorks Sales.pbip"
```

Start with the model name and report count. Here, ripbi checked one report.
The excerpt shows two of its findings.

```text
AdventureWorks Sales.SemanticModel · 1 report

Measures (11)
  'Sales'[Average Sales per Order]
    ← nothing references it
Columns (28)
  'Customer'[City]
    ← only used by hierarchy 'Customer'[Geography] — hierarchy level (also unused)
  …

✗ 56 unused objects   74 of 130 reachable from 51 roots
  check thin reports, Excel and XMLA clients before removing; ripbi can't see them
```

The scan found 56 objects to review. The measure `Average Sales per Order`
has no references in these inputs. The only reference to `City` comes from
a hierarchy the report never uses. The 51 *roots* are starting points for
the scan, including fields used by visuals. See [what counts as unused](unused.md)
for the rules behind a finding.

To scan your own project, replace the sample path with your `.pbip` or
project folder. You can also name a `.SemanticModel` or `.Report` folder, or
run `ripbi scan` in the project directory. For a count by object type, add
`--summary`.

**Exit code 1 is expected for this sample.** It means the scan ran successfully
and found something to review. If you are scripting a scan, use `-q` for the
exit code alone.

| Code | How to read it |
|---|---|
| `0` | No selected findings triggered the check. |
| `1` | The scan found unused objects, unused auto date/time tables, or broken references when checking with `--broken`. |
| `2` | The scan could not complete, or `--strict` caught a parser notice. Read the message for details. |

Next, [review a finding](cleanup.md) or [set up a pull request check](ci.md).
The [scan reference](scan/overview.md) covers every flag and output format.

## More installation options

<details>
<summary>Pin a version, review the scripts, or build from source</summary>

To install a specific release, set its tag.

```sh
curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.sh | RIPBI_VERSION=v0.16.1 sh
```

```powershell
$env:RIPBI_VERSION = 'v0.16.1'; irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.ps1 | iex
```

To inspect the installer, download it first and run it after review.

```sh
curl -fsSL https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.sh -o install.sh
sh install.sh
```

```powershell
irm https://raw.githubusercontent.com/bgarcevic/ripbi/main/install.ps1 -OutFile install.ps1
powershell -ExecutionPolicy Bypass -File .\install.ps1
```

To install from a checkout, run this from the repository root.

```sh
cargo install --path crates/ripbi-cli
```

</details>

## Updating

For a script installation, check for updates or install the latest release with these commands.

```sh
ripbi update --check
ripbi update
```

`--check` returns `1` if an update is available. Running `ripbi update` verifies
the checksum and replaces both `ripbi` and `rib`. Exit `0` means the update
succeeded or you already have the latest version. Exit `2` means the command
could not finish, for example because the checksum failed.

The CLI can also check for a new release once a day. Set `RIPBI_NO_UPDATE_CHECK=1`
to switch off the notice. It is already off in CI, with redirected stderr, and
when using `-q`.

For a Cargo installation, update with `cargo install ripbi --force`. Rebuild or
reinstall binaries you run directly from `target/`. On Windows you may see
`ripbi.exe.old` or `rib.exe.old` after updating. The next update removes it.

## Python and Fabric notebooks

Run `%pip install ripbi` in a notebook cell. Wheels include the CLI for Linux
x86-64 (glibc 2.28+), Windows x86-64, and Apple Silicon. Upgrade with
`%pip install --upgrade ripbi`. The [sample Fabric notebook](https://github.com/bgarcevic/ripbi/blob/main/samples/fabric-scan.ipynb)
downloads the public Revenue Opportunities PBIX and displays its findings.

```python
import ripbi

result = ripbi.scan("/lakehouse/default/Files/Sales.pbip")
display(result.findings_df())
```

For scheduled Fabric jobs that install the wheel in a cell, enable the boolean
`_inlineInstallationEnabled` job parameter. Interactive notebook sessions can
run the install cell directly.

PBIX files include their report, and PBIP projects identify it. To select reports
explicitly, use `ripbi.scan(model_path, reports=[report_a, report_b])`.
Each helper exposes the versioned JSON as `.data`. Use `deps(object_name,
model=model_path).frame("edges")`, `report(path).frame("reports")`, or
`lint(path).frame("findings")` for pandas views.

In Fabric, `ripbi.scan_fabric(model_or_report_link)` uses the notebook identity
to download the model and its consumer reports into temporary storage. The
usual fetch permissions apply. Pass `allow_incomplete=True` to opt into a scan
with missing reports.
