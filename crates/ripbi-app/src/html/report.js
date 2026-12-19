(() => {
    "use strict";
    const byId = id => document.getElementById(id);
    const data = JSON.parse(byId("scan-data").textContent);
    const { rows, comparison } = data;
    function element(tag, text, className) {
        const node = document.createElement(tag);
        if (text !== undefined) node.textContent = text;
        if (className) node.className = className;
        return node;
    }
    const label = value => value.replaceAll("_", " ");
    const noun = (count, name) => count + " " + name + (count === 1 ? "" : "s");
    document.title = data.model + " · ripbi";
    byId("model").textContent = data.model.replace(/\.SemanticModel$/i, "");
    byId("verdict").textContent = "Scan verdict · " + data.verdict;
    byId("verdict").className = data.verdict;
    const metric = (name, value) => {
        const tile = element("div");
        tile.append(element("span", name), element("strong", value));
        byId("metrics").append(tile);
    };
    metric("Reachable objects", data.reachable + " / " + data.objects);
    metric(comparison ? "New findings" : "Findings", data.reported);
    metric(comparison ? "New unused objects" : "Unused objects", data.unused);
    metric(comparison ? "New broken references" : "Broken references", data.broken);
    if (data.storage) metric("Unused storage", data.storage);
    byId("scope").querySelector("summary").append(" · " + noun(data.reports.length, "input") +
        " · " + noun(data.roots, "binding") + " · " + noun(data.skips, "coverage notice"));
    const evidence = byId("evidence");
    evidence.append(element("p", "Inputs — " + (data.reports.join(", ") || "Model only")));
    evidence.append(element("p", "Selection — " + (data.selection ? data.selection.map(label).join(", ") : "All types") +
        (data.strict ? " · Strict coverage" : "") + " · " + data.ignored + " ignored · " +
        (data.ignoreKeep ? "Keep annotations ignored" : data.kept + " explicitly kept")));
    evidence.append(element("p", data.queryLog ? "Query log supplied · " + data.queried + " objects referenced" : "No query log supplied"));
    if (!data.selection?.includes("broken_visual") && data.broken) {
        evidence.append(element("p", "Broken references are advisory for this selection."));
    }
    const warning = byId("warning");
    function warn(message) {
        warning.hidden = false;
        warning.append(element("p", message));
    }
    if (data.skips) {
        warn("Coverage is incomplete. Check the original scan before making changes.");
        warn(Object.entries(data.warnings).map(([name, count]) => label(name) + " (" + count + ")").join(" · "));
    }
    if (data.possible) warn(data.possible + " possibly used objects were kept out of removal suggestions.");
    if (comparison) {
        if (comparison.coverage !== "scanned") warn("Baseline coverage was " + comparison.coverage + ". Review comparisons with care.");
        if (comparison.uncertain) warn("Unreadable model objects may account for apparent fixes.");
        byId("comparison").hidden = false;
        byId("comparison").textContent = "Compared with " + comparison.label + " · " + data.reported + " new · " +
            comparison.existing + " existing · " + comparison.fixed + " fixed · " + comparison.unverified + " unverified";
        byId("state-filter").hidden = false;
    }

    const unique = values => [...new Set(values.filter(Boolean))].sort();
    for (const key of ["kind", "table", "state"]) {
        const select = byId(key === "kind" ? "type" : key);
        for (const value of unique(rows.map(row => row[key]))) {
            select.add(new Option(key === "kind" ? label(value) : value, value));
        }
    }

    // Only traverse visible, unambiguous findings. Build one level per
    // expansion so a dense or cyclic model cannot inflate the document.
    const objects = new Map();
    for (const row of rows) {
        if (row.category === "Unused" || row.category === "Auto date/time") {
            objects.set(row.id, objects.has(row.id) ? null : row);
        }
    }
    function references(row, seen) {
        const list = element("ul");
        for (const [name, how, unused] of row.references) {
            const item = element("li");
            const source = unused && objects.get(name);
            const cycle = seen.has(name);
            const description = name + " · " + how + (cycle ? " (cycle)" : unused ? " · unused" : "");
            if (source && source.references.length && !cycle) {
                const branch = element("details");
                branch.append(element("summary", description));
                branch.addEventListener("toggle", () => {
                    if (branch.open && branch.childElementCount === 1) {
                        branch.append(references(source, new Set([...seen, name])));
                    }
                });
                item.append(branch);
            } else {
                item.textContent = description;
            }
            list.append(item);
        }
        return list;
    }
    function finding(row) {
        const details = element("details", undefined, "finding");
        const summary = element("summary");
        const group = element("span", undefined, "group");
        group.append(element("strong", row.id), element("small", label(row.kind) + (row.size ? " · " + row.size : "")));
        summary.append(group);
        const tag = element("span", row.category, "tag");
        if (row.category.startsWith("Broken")) tag.classList.add("broken");
        if (comparison) tag.prepend(row.state + " · ");
        summary.append(tag);
        details.append(summary, element("p", row.explanation));
        if (row.references.length) {
            details.addEventListener("toggle", () => {
                if (details.open && details.childElementCount === 2) {
                    details.append(element("h3", "Referenced by"), references(row, new Set([row.id])));
                }
            });
        }
        return details;
    }

    let page = 0;
    const pageSize = 50;
    const search = byId("search"), type = byId("type"), table = byId("table"), state = byId("state");
    const haystacks = rows.map(r => [r.id, r.table, r.category, r.explanation, ...r.references.map(ref => ref[0])].join(" ").toLowerCase());
    function render(printing = false) {
        const term = search.value.toLowerCase().trim();
        const matches = rows.filter((row, i) => (!type.value || row.kind === type.value)
            && (!table.value || row.table === table.value) && (!state.value || row.state === state.value)
            && haystacks[i].includes(term));
        const start = page * pageSize;
        const results = byId("results");
        results.replaceChildren();
        const visible = printing ? matches : matches.slice(start, start + pageSize);
        for (const row of visible) results.append(finding(row));
        byId("matches").textContent = matches.length + " of " + rows.length;
        if (!matches.length) {
            results.append(element("p", rows.length ? "No matches. Change the search or reset the filters." :
                "No findings for the selected inputs and checks.", "empty"));
        }
        document.querySelector("nav").hidden = matches.length <= pageSize;
        byId("page").textContent = "Page " + (page + 1) + " of " + Math.ceil(matches.length / pageSize);
        byId("prev").disabled = page === 0;
        byId("next").disabled = start + pageSize >= matches.length;
    }
    function move(delta) {
        page += delta;
        render();
        byId("heading").scrollIntoView();
    }
    byId("prev").addEventListener("click", () => move(-1));
    byId("next").addEventListener("click", () => move(1));
    byId("filters").addEventListener("input", () => { page = 0; render(); });
    byId("filters").addEventListener("submit", event => event.preventDefault());
    byId("filters").addEventListener("reset", () => { page = 0; requestAnimationFrame(() => render()); });
    window.addEventListener("beforeprint", () => render(true));
    window.addEventListener("afterprint", () => render());
    byId("print").addEventListener("click", () => window.print());
    render();
})();
