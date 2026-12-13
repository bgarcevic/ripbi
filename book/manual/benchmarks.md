# Reproduce the scan benchmarks

How long does a local scan take when you run it from a script? These results
include starting the CLI, reading the files, tracing dependencies and returning
JSON. Each project includes one report.

| Project | Objects | Unused | Median (ms) |
|---|---:|---:|---:|
| AdventureWorks Sales.pbip | 130 | 56 | 6.99 |
| AdventureWorks Sales.pbit | 130 | 56 | 6.65 |
| Regional Sales Sample.pbip | 116 | 15 | 16.46 |
| Revenue Opportunities.pbix | 99 | 37 | 12.11 |

Measured on 13 December 2026 on an Apple M3 running macOS 27.2.1, with
Rust 1.98.0 and a release build of [ripbi at f51a2d7](https://github.com/bgarcevic/ripbi/tree/f51a2d7).
AdventureWorks uses the same model in two formats. Regional Sales exercises
a larger report. Revenue Opportunities includes an embedded model.

## Run the same workload

With Rust, Git and Python 3 installed, run these commands from a terminal.

```sh
git clone https://github.com/bgarcevic/ripbi.git
cd ripbi
cargo build --locked --release --bin ripbi
python3 scripts/benchmark_scans.py
```

The [benchmark script](https://github.com/bgarcevic/ripbi/blob/main/scripts/benchmark_scans.py)
runs `ripbi scan <project> --strict --json` once to warm up each project,
then times 21 separate processes and reports the median wall time in
milliseconds. Python parses the JSON after each timer stops. The script checks
that each scan covers one report with no skip notices and that the summary
and unused findings agree with the warm-up. Exit code 1 means findings were
reported and counts as a completed scan.

The commands measure your checkout. To reproduce the recorded revision,
save a copy of the script, check out `f51a2d7` in a fresh clone and place
the copy in its `scripts/` directory before building.

These small, warm-cache scans exclude compilation, sign-in, downloads and
desktop rendering. Hardware and filesystem caches affect timing. Results
do not predict tenant-wide performance or compare speeds across products.

## Check the findings

Speed and detection quality answer different questions. Run the three
sample regression tests to check which objects and dependency chains
ripbi identifies against the repository's recorded baselines.

```sh
cargo test --locked --release -p ripbi --test adventure_works --test regional_sales --test artificial_intelligence
```

Read the [documented differences](scan/boundaries.md#validation) before
interpreting the results. Agreement on these samples cannot establish a
general accuracy percentage. [Explore a scan](example.md) to see how the
list changes when a client query supplies more evidence.
