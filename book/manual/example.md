# Explore a sample scan

Does anyone use **Average Sales per Order**? The AdventureWorks Sales report
doesn't reference it. Include a simulated client query to see what changes.

<link rel="stylesheet" href="example/report.css">
<div id="sample-scan" hidden>
    <div class="scan-heading"><strong>AdventureWorks Sales</strong><span>1 report · <span id="object-total"></span> objects</span></div>
    <div class="scan-meter" aria-hidden="true"><div></div></div>
    <div class="scan-counts"><span><b id="reachable-total"></b> reachable</span><span><b id="unused-total"></b> unused</span></div>
    <label class="query-toggle"><input type="checkbox" id="include-query"> Include one logged query</label>
    <code id="query-text"></code>
    <p id="query-effect" role="status"></p>
    <form class="scan-filters" role="search" aria-label="Unused objects">
        <input type="search" id="find-object" aria-label="Search unused objects" placeholder="Search unused objects">
        <select id="object-kind" aria-label="Object type"><option value="">All types</option></select>
        <button type="reset">Reset</button>
    </form>
    <div id="matches" role="status"></div>
    <div id="scan-results" role="region" aria-label="Unused objects and their references" tabindex="0"></div>
</div>
<script src="example/scan.js" defer></script>
<script src="example/report.js" defer></script>
<noscript>Enable JavaScript to filter the sample findings. The scan results and commands follow below.</noscript>

## Read the evidence

The report alone leaves **56 of 130 objects** unused. The simulated query
references **Average Sales per Order**, so ripbi keeps the measure and
the unused count drops to **55**. Search for **City** and expand the
Customer column. Its Geography hierarchy references it, but the report
doesn't use that hierarchy either.

This example switches between two recorded CLI scans. It runs locally in
your browser and reads no files from your workspace. On a real model,
[check for other consumers](scan/boundaries.md) before removing anything.

## Reproduce both scans

From the repository root, save the following simulated [query log](scan/queries.md)
as `query.json`.

```json
[{"ItemName":"AdventureWorks Sales","EventText":"EVALUATE ROW(\"Result\", [Average Sales per Order])"}]
```

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --summary
ripbi scan "samples/AdventureWorks Sales.pbip" --summary --queries-from query.json
```

Both scans return exit code 1 because both have findings.
[Review a model for cleanup](cleanup.md) or [try your own project](installation.md#quickstart).
