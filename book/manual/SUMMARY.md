# Summary

[Introduction](introduction.md)

# Getting started

- [Install ripbi and run your first scan](installation.md)
- [Explore a sample scan](example.md)
- [Use the desktop app](desktop.md)
- [Choose your input files](inputs.md)
- [Troubleshoot a scan](troubleshooting.md)

# Guides

- [What counts as unused](unused.md)
- [Review a model for cleanup](cleanup.md)
- [Check pull requests in CI](ci.md)
- [Check only new findings](scan/compare.md)
- [Keeping objects on purpose](scan/keep.md)
- [Include Excel and other consumers with query logs](scan/queries.md)
- [Measuring what unused objects cost](scan/storage.md)
- [Removing findings with tomix](scan/tx-rm.md)
- [Reproduce the scan benchmarks](benchmarks.md)

# Reference

- [Python API](python-api.md)
- [ripbi scan](scan/overview.md)
  - [Flags](scan/flags.md)
  - [Read a scan result](scan/human-output.md)
  - [--summary and --plain](scan/text-formats.md)
  - [JSON output](scan/json.md)
  - [SARIF, Markdown, Azure DevOps](scan/ci-formats.md)
  - [Validation and known boundaries](scan/boundaries.md)
- [ripbi lint — check best practices](lint.md)
  - [Lint JSON output](lint-output.md)
- [ripbi similarity — compare measure expressions](similarity.md)
- [ripbi inventory — inspect model objects and settings](inventory.md)
- [ripbi deps — trace dependencies](deps.md)
- [ripbi filter-paths — follow a filter between tables](filter-paths.md)
- [ripbi mcp — read-only analysis for agents](mcp.md)
- [ripbi search — find expressions](search.md)
- [ripbi report — inspect a report](report.md)
- [ripbi fetch — download workspace definitions](fetch.md)
- [ripbi.toml](config.md)

# Internals

- [Graph and liveness rules](graph.md)
- [Source formats and drift policy](formats.md)
- [How ripbi represents a semantic model](semantic-model.md)
- [How ripbi represents a report](report-model.md)
- [DAX lexing](dax-lexing.md)
- [Power Query (M) lexing](m-lexing.md)
- [Name resolution](name-resolution.md)

---

- [Changelog](changelog.md)
