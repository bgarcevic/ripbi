"""Write tiny, original, synthetic Power BI projects. Does not read the labels.

No source in a fixture runs. Keep the files valid as static analysis inputs,
including the intentionally unresolved bindings and opaque query.
"""
import json
from pathlib import Path


SCHEMA = "https://developer.microsoft.com/json-schemas/fabric/"
DEFINITION = SCHEMA + "item/report/definition/"

TABLE = """table Sales
    measure Gross = SUM('Sales'[Amount])
    measure Net =
            VAR discount = SUM('Sales'[Promo])
            // [Archive] in a comment must not keep the dead branch alive
            VAR message = "[Retired Rollup]"
            RETURN [Gross] - discount

    measure Archive = MAX('Sales'[Retired])
    measure 'Retired Rollup' = [Archive] * 2

    column Amount
        dataType: double
        sourceColumn: Amount

    column Promo
        dataType: double
        sourceColumn: Promo

    column Retired
        dataType: double
        sourceColumn: Retired

    partition Sales = m
        mode: import
        source =
                let
                    Source = #table({"Amount", "Promo", "Retired"}, {{10, 2, 1}})
                in
                    Source
"""


def write(path, content):
    path.parent.mkdir(parents=True, exist_ok=True)
    if not isinstance(content, str):
        content = json.dumps(content, indent=2)
    path.write_bytes((content.rstrip() + "\n").encode("utf-8"))


def model(root, name="Books"):
    base = root / (name + ".SemanticModel")
    write(base / "definition.pbism", {
        "$schema": SCHEMA + "item/semanticModel/definitionProperties/1.0.0/schema.json",
        "version": "4.2", "settings": {},
    })
    write(base / "definition/database.tmdl", "database\n\tcompatibilityLevel: 1606")
    write(base / "definition/model.tmdl", "model Model\n\tculture: en-US\n\nref table Sales")
    write(base / "definition/tables/Sales.tmdl", TABLE.replace("    ", "\t"))


def report(root, name, fields, target="Books", legacy=False):
    base = root / "consumers" / (name + ".Report")
    write(root / (name + ".pbip"), {
        "$schema": SCHEMA + "pbip/pbipProperties/1.0.0/schema.json",
        "version": "1.0", "artifacts": [{"report": {"path": "consumers/" + base.name}}],
    })
    write(base / "definition.pbir", {
        "$schema": SCHEMA + "item/report/definitionProperties/2.0.0/schema.json",
        "version": "1.0" if legacy else "4.0", "datasetReference": {"byPath": {"path": f"../../{target}.SemanticModel"}}
    })
    if legacy:
        select = [{
            "Measure": {"Expression": {"SourceRef": {"Source": "s"}}, "Property": field},
            "Name": "Sales." + field,
        } for field in fields]
        config = {"name": "Tile", "singleVisual": {
            "visualType": "card",
            "projections": {"Values": [{"queryRef": row["Name"]} for row in select]},
            "prototypeQuery": {"From": [{"Name": "s", "Entity": "Sales"}], "Select": select},
        }}
        write(base / "report.json", {"sections": [{
            "$schema": DEFINITION + "page/2.1.0/schema.json",
        "name": "P", "displayName": "Summary",
            "visualContainers": [{"config": json.dumps(config)}],
        }]})
        return
    write(base / "definition/version.json", {
        "$schema": DEFINITION + "versionMetadata/1.0.0/schema.json", "version": "2.0.0",
    })
    write(base / "definition/report.json", {
        "$schema": DEFINITION + "report/3.3.0/schema.json", "settings": {},
    })
    write(base / "definition/pages/pages.json", {
        "$schema": DEFINITION + "pagesMetadata/1.1.0/schema.json",
        "pageOrder": ["P"], "activePageName": "P",
    })
    page = base / "definition/pages/P"
    write(page / "page.json", {
        "name": "P", "displayName": "Summary", "displayOption": "FitToPage",
        "width": 1280, "height": 720,
    })
    for index, field in enumerate(fields):
        name = f"Card{index}"
        projection = {
            "field": {"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": field}},
            "queryRef": "Sales." + field, "active": True,
        }
        write(page / "visuals" / name / "visual.json", {
            "$schema": DEFINITION + "visualContainer/2.13.0/schema.json",
            "name": name, "position": {"x": 300 * index, "y": 0, "height": 200, "width": 280, "z": index},
            "visual": {"visualType": "card", "query": {"queryState": {"Values": {"projections": [projection]}}}},
        })


def app(root, name, code, target="Books", path="src/query.ts"):
    base = root / "consumers" / name
    write(base / "fabric.yaml", f"""activeProfile: local
profiles:
  local:
    semanticModels:
      {target}:
        itemId: 00000000-0000-0000-0000-000000000000
""")
    write(base / path, code)


def build(root: Path):
    # One consumer per case except the attribution case. Multiple visual
    # references to Net intentionally collapse to a single direct edge.
    for case in ("pbir", "legacy", "scopes", "dynamic", "bundle", "snapshot", "agent", "opaque", "broken"):
        model(root / case)
    report(root / "pbir", "Cards", ["Net", "Net"])
    report(root / "legacy", "Overview", ["Gross"], legacy=True)
    report(root / "broken", "Stale", ["Net", "Missing"])
    for name in ("East", "West"):
        model(root / "paired", name)
    report(root / "paired", "EastCard", ["Net"], "East")
    report(root / "paired", "WestCard", ["Archive"], "West")
    app(root / "paired", "EastOnly", 'const q = "EVALUATE VALUES(Sales[Retired])";', "East")

    app(root / "scopes", "Static", """
const q = 'DEFINE MEASURE Sales[Local] = [Net] MEASURE Sales[Archive] = [Local] EVALUATE ROW("result", [Archive])';
client.semanticModel("Books").query(q);
""")
    app(root / "dynamic", "Chooser", """
const catalog = [{name: "Promo"}, {name: "Amount"}];
client.semanticModel("Books").query(`EVALUATE VALUES(Sales[${catalog[key].name}])`);
""")
    app(root / "bundle", "Build", """
var n={0:(e,t,r)=>{r.d(t,{q:()=>q});const q='EVALUATE VALUES(Sales[Amount])'},1:(e,t,r)=>{let a=r(0);c["semanticModel"]("Books")["query"](a.q)}};
""", path="dist/main.min.js")
    app(root / "opaque", "Unknown", """
client.semanticModel("Books").query('EVALUATE VALUES(Sales[Promo])');
client.semanticModel("Books").query(await getStatementAtRuntime());
""")
    task = root / "snapshot/consumers/Publisher"
    write(task / "pyproject.toml", "[project]\nname = 'monthly'")
    write(task / "config.json", {"datasetName": "Books", "datasetId": "11111111-2222-4333-8444-555555555555"})
    write(task / "publish.py", r'''
import json, httpx
from pathlib import Path
cfg = json.loads(Path("config.json").read_text())
url = f"https://api.powerbi.com/v1.0/myorg/datasets/{cfg['datasetId']}/executeQueries"
rows = httpx.post(url, json={"queries": [{"query": "EVALUATE ROW(\"x\", [Gross])"}]}).json()
Path("monthly.json").write_text(json.dumps(rows))
''')
    agent = root / "agent/consumers/Assistant.DataAgent/Files/Config"
    for stage, name, measure in [("published", "Books", "Gross"), ("draft", "Other", "Archive")]:
        directory = agent / stage
        write(directory / "stage_config.json", {"aiInstructions": f"Refer to [{measure}]"})
        source = directory / "semantic-model-demo"
        write(source / "datasource.json", {
            "type": "semantic_model", "displayName": name,
            "elements": [{"type": "semantic_model.table", "name": "Sales", "is_selected": False}],
            "dataSourceInstructions": "Sales[Promo]",
        })
        write(source / "fewshots.json", [{"query": f'EVALUATE ROW("value", [{measure}])'}])
