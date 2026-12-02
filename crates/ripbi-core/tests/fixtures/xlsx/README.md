# Excel OLAP pivot fixtures

The Excel reader uses PivotTables and CUBE formulas to find the model objects
a workbook actually reads. Choose a fixture below for
`tests/xlsx_fixtures.rs` and `src/ingest/xlsx.rs`. The three synthetic workbooks
query the invented `model.bim`. Its `Date` table has a `Calendar` hierarchy
that those workbooks leave unused, so the tests can check hierarchy resolution.

The two Microsoft Open XML SDK fixtures connect to multidimensional Analysis
Services cubes through `Provider=MSOLAP`. They share the pivot structure and
MDX unique-name shapes Excel uses with Power BI. The three synthetic fixtures
cover Power BI's Tabular naming, connections, and caches. See
[Source](#source) for provenance and license details.

| Fixture | Use it to test |
|---|---|
| `olap-pivot-foodmart.xlsx` | Row, column, value, and filter fields in a multidimensional pivot. |
| `olap-pivots-adventure-works-strict.xlsx` | Hundreds of cached hierarchies but only three fields used, in Strict Open XML. |
| `olap-pivot-pbiazure-empty.xlsx` | A connected workbook with an empty pivot and no roots. |
| `olap-pivot-pbiazure-fields.xlsx` | A populated pivot, an implicit measure, and CUBE formula cells. |
| `olap-pivots-spec-slicers-xmla.xlsx` | Shared caches, slicers, timelines, set formulas, and a second XMLA connection. |

## Fixture details

### `olap-pivot-foodmart.xlsx`

FoodMart 2000 `Sales`.

One pivot (`xl/pivotTables/pivotTable1.xml`) with every field area: row fields `[Customers].[Country]`, `[Customers].[Country1]`, `[Customers].[State Province]` and the named set `[TestSet]`; column field `[Gender].[Gender]` plus the Values pseudo-field (`x="-2"`); data fields `[Measures].[Profit]` and `[Measures].[Unit Sales]`; page field `[Marital Status].[Marital Status]`.

The cache defines a calculated measure (`[Measures].[TestCalculatedMeasure]`, MDX `1`) and a named set (`'[Product].[All Products].Children'`). 21 cache hierarchies, 15 cache fields.

### `olap-pivots-adventure-works-strict.xlsx`

Adventure Works DW `Adventure Works`.

Five pivots, each on its own cache, each using only `[Measures].[Internet Sales Amount]`, `[Date].[Calendar Year].[Calendar Year]`, and `[Customer].[Country].[Country]` — while every cache lists **313** `cacheHierarchies` (about 100 of them measures). The case where the cache must not be read as roots.

Saved in ISO/IEC 29500 Strict: parts use the `http://purl.oclc.org/ooxml/spreadsheetml/main` namespace, not the transitional `http://schemas.openxmlformats.org/spreadsheetml/2006/main`.

### `olap-pivot-pbiazure-empty.xlsx`

Power BI semantic model via Analyze in Excel (synthetic).

The Power BI connection: `Data Source=pbiazure://api.powerbi.com`, `Initial Catalog=sobe_wowvirtualserver-<guid>`, `command="Model"`, `Integrated Security=ClaimsToken`. One pivot (on the second sheet) with **no fields placed**: no `rowFields`/`colFields`/`dataFields`/`pageFields`, `cacheFields count="0"`, `saveData="0"`. The case where a connected workbook contributes no roots.

The cache has the Tabular shape: every column is an attribute hierarchy `[Table].[Column]` (with `time="1"` on date/time columns, `keyAttribute="1"` on key columns, and `hidden="1"` on hidden ones), every measure is `[Measures].[Name]` whose `measureGroup` names its home table (one hidden measure has none), attribute hierarchies come before measures, and a measure-only table appears as a measure group with no dimension. `map@measureGroup` and `map@dimension` are indexes into `measureGroups` and `dimensions`. The cache declares `implicitMeasureSupport`.

### `olap-pivot-pbiazure-fields.xlsx`

Power BI semantic model via Analyze in Excel (synthetic).

Same connection and model shape as `-empty`, with a populated pivot (`cacheId="1"`) and four CUBE formulas.

**Pivot:** rows `[Product].[Product Key]` and `[Product].[Category]`; page filter `[Customer].[Country]`; data fields `[Measures].[Average Price]` and the **implicit measure** "Sum of Amount".

Cache fields are named `[Table].[Column].[Column]` with `level="1"` for attributes, and `[Measures].[X]` with `level="32767"` for measures. The page field's cache field has **no `hierarchy` attribute**, because its hierarchy is index 0 (the default). Each used hierarchy has `fieldsUsage` pointing back at its cache field (`x="-1"` is the All level), and `rowHierarchiesUsage` lists the row hierarchies by index.

The implicit measure is a cache hierarchy and cache field both named `Unsupported0`, appended last. Its `caption` is not its own (Excel copied hierarchy 0's), so the column it sums comes only from the data field's `xxpim:dataFieldFutureData@sourceField`, which points at the `[Sales].[Amount]` cache field.

**CUBE formulas** (`Sheet2!A22:A25`) reference the connection by name: a dimension alone (`"[Ship Date]"`), a measure that is also in the pivot, a cell reference (`A1`, which evaluates to `#N/A`), and a measure used only by a formula (`[Measures].[Total Sales]`) sliced by `[Ship Date].[Date]`.

Excel backs them with a second cache (`cacheId="2"`) that no pivot table uses: `invalid="1"`, `tupleCache="1"`, an extra `[Measures]` attribute hierarchy sorted in among the others, no implicit measure, no dimensions or measure groups, and a `queryCache` that records each MDX string with its resolved tuples. `xl/metadata.xml` (`XLMDX`) and `volatileDependencies.xml` (`olapFunctions`) tie the formula cells (`vm` attributes) to member and value metadata.

### `olap-pivots-spec-slicers-xmla.xlsx`

Power BI semantic model, two connections (synthetic).

Written from ECMA-376 and MS-XLSX, then corrected against Excel 365 until it opened without repairs: the slicer and timeline wiring follow an Excel-saved workbook and Excel's own repairs of earlier versions of this file.

**Shared cache:** pivots `Sales Model` (Sheet2: rows `[Product].[Category]`, **column field** `[Date].[Year]`, data `[Measures].[Total Sales]`) and `Segments` (Sheet3: rows `[Customer].[Segment]`, data `[Measures].[Order Count]`) both use `cacheId="1"`, so each pivot's `pivotFields` lists every cache field and marks only its own.

**Pivot caches live in three lists in `workbook.xml`:** the usual `<pivotCaches>` (`cacheId` 2 and 3), the x14 `pivotCaches` extension (`cacheId` 4, slicer data), and the x15 `timelineCachePivotCaches` extension (`cacheId` 1, the shared pivot cache, which moves there because a timeline uses it).

**Slicer:** `xl/slicerCaches/slicerCache1.xml` (`sourceName="[Customer].[Country]"`, levels `[Customer].[Country].[(All)]` and `[Customer].[Country].[Country]`, selection `[Customer].[Country].[All]`) lists both pivots by `tabId` and name. Its `<olap pivotCacheId>` points at a dedicated **slicer-data cache** (`pivotCacheDefinition4.xml`: `createdVersion="3"`, `<cacheFields count="0"/>`, every hierarchy of the pivot cache with `count="0"`, x14 `slicerData="1"`, and an x14 `sourceConnection` naming the connection) that no pivot table uses. Neither pivot table nor its cache mentions the slicer, and the slicer's hierarchy is not a cache field, so the slicer cache is the only place its column appears.

**Timeline:** `xl/timelineCaches/timelineCache1.xml` (`sourceName="[Date].[Date]"`) on `Sales Model`; its `pivotCacheId` matches the x14 `pivotCacheId` on the shared pivot cache itself, which also carries an x15 `pivotCacheIdVersion`. Slicer and timeline caches each have a `#N/A` defined name. Excel localizes the slicer name prefix (`Slicer_` in English, `Udsnit_` in Danish), so do not match on it.

**CUBE formulas** (`Sheet2!A20:A23`): `CUBESET` over `[Product].[Category].Children` sorted by `[Measures].[Total Sales]`, `CUBERANKEDMEMBER` and `CUBESETCOUNT` on that cell, and a `CUBEVALUE` that takes the slicer by its defined name (`Slicer_Country`). Their tuple cache (`cacheId="2"`) has the same shape as for `CUBEMEMBER`/`CUBEVALUE`: one `[Measures].[MeasuresLevel]` cache field and a `queryCache`, with no `sets` element; the set expression appears only as a query string. `metadata.xml` uses mdx kinds `s` (set), `r` (ranked member), `c` (set count) and `v` (value).

Excel accepts this cache but drops it, with `metadata.xml`, when it saves without a live connection, so a reader must also handle formulas with neither.

**XMLA connection:** connection 2 is `Data Source=powerbi://api.powerbi.com/v1.0/myorg/Example Workspace;Initial Catalog=Sales Model` (dataset by name, no identity provider). Its cache (`cacheId="3"`) has no `implicitMeasureSupport` and defines an MDX **calculated measure** `[Measures].[Sales x2]` = `[Measures].[Total Sales]*2`, used by pivot `XMLA Pivot` (Sheet4) alongside `[Measures].[Average Price]`.

Rows, columns, and data fields index `cacheFields`; a page field carries both
`fld` (into `cacheFields`) and `hier` (into `cacheHierarchies`).

## Source

`olap-pivot-pbiazure-empty.xlsx` and `olap-pivot-pbiazure-fields.xlsx` are
synthetic: each was written by a script to match the part layout, attribute
shapes and cross-part indexes of a workbook saved by Excel 365 from Analyze in
Excel, with every name, GUID and value invented (the catalog and
identity-provider GUIDs are all zeros). `olap-pivots-spec-slicers-xmla.xlsx` was
written by a script from the specifications, reusing the same invented model,
and corrected against Excel's repairs of it and against the structure of an
Excel-saved workbook with OLAP slicers.
None of the three contains document properties or a theme, and all are covered
by the repository license.

The other two were copied unmodified (only renamed) from Microsoft's Open XML
SDK test assets, <https://github.com/dotnet/Open-XML-SDK> at commit
`431ab05cf160248cc3885a4a766026d4f8243792`:

| Fixture | Upstream path under `test/DocumentFormat.OpenXml.Tests.Assets/assets/TestDataStorage/` | SHA-256 |
|---|---|---|
| `olap-pivot-foodmart.xlsx` | `v2FxTestFiles/spreadsheet/Pivot4.xlsx` | `ae1a228d33253a63a170b55dc77fb81db5e21b8833367e4f1e49b9f4b4edbc52` |
| `olap-pivots-adventure-works-strict.xlsx` | `O14ISOStrict/Excel/filter_type.xlsx` | `9e32e6f06bcec398a6b1d89d5564b8b2ff7c3ef93c61ec0ab3da6497e46bf4b1` |

These two files are **not** part of ripbi's source code and are not covered by the
Apache-2.0/MIT dual license at the repository root. They are redistributed here
under the Open XML SDK's MIT license, reproduced below as that license requires.

---

The MIT License (MIT)

Copyright (c) .NET Foundation and Contributors

All rights reserved.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
