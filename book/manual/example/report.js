(() => {
    const { objects, unused, query, protectedId } = adventureWorks;
    const byId = id => document.getElementById(id);
    const panel = byId("sample-scan");
    const include = byId("include-query");
    const search = byId("find-object");
    const type = byId("object-kind");
    const results = byId("scan-results");

    byId("object-total").textContent = objects;
    byId("query-text").textContent = query;
    for (const kind of [...new Set(unused.map(row => row.kind))].sort()) {
        type.add(new Option(kind[0].toUpperCase() + kind.slice(1), kind));
    }

    function finding(row) {
        const details = document.createElement("details");
        const summary = document.createElement("summary");
        const kind = document.createElement("span");
        kind.textContent = row.kind;
        summary.append(row.id, kind);
        details.append(summary);
        if (!row.references.length) {
            details.append("No references found in the scanned inputs.");
        } else {
            details.append("Referenced only by other unused objects");
            const list = document.createElement("ul");
            for (const reference of row.references) {
                const item = document.createElement("li");
                item.textContent = reference;
                list.append(item);
            }
            details.append(list);
        }
        return details;
    }

    function render() {
        const rows = unused.filter(row => !include.checked || row.id !== protectedId);
        const reachable = objects - rows.length;
        byId("reachable-total").textContent = reachable;
        byId("unused-total").textContent = rows.length;
        panel.querySelector(".scan-meter div").style.width = (100 * reachable / objects) + "%";
        byId("query-effect").textContent = include.checked
            ? "The query keeps Average Sales per Order. " + rows.length + " unused objects remain."
            : "Average Sales per Order appears in the unused list. Expand a finding to inspect its references.";

        const term = search.value.toLowerCase().trim();
        const matches = rows.filter(row => (!type.value || row.kind === type.value)
            && row.id.toLowerCase().includes(term));
        // Put the example measure first while preserving scan order for other rows.
        matches.sort((a, b) => Number(b.id === protectedId) - Number(a.id === protectedId));
        byId("matches").textContent = matches.length
            ? "Showing " + matches.length + " of " + rows.length + " unused objects"
            : "No matching unused objects. Try another name or reset the filters.";
        results.replaceChildren(...matches.map(finding));
        results.scrollTop = 0;
    }

    include.addEventListener("change", render);
    type.addEventListener("change", render);
    search.addEventListener("input", render);
    search.form.addEventListener("submit", event => event.preventDefault());
    search.form.addEventListener("reset", () => requestAnimationFrame(render));
    render();
    panel.hidden = false;
})();
