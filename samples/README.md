# Samples

To try ripbi on a model with a connected report, run this from the repository root.

```sh
ripbi scan "samples/AdventureWorks Sales.pbip" --summary
```

The `.pbip` file points to a Power BI project. The adjacent `.SemanticModel` and
`.Report` folders contain the definitions ripbi reads. The sample scan reports
56 unused objects, so exit code `1` is expected. See the
[installation and quickstart guide](https://bgarcevic.github.io/ripbi/installation.html)
for a walkthrough.

## Why some samples include several formats

- **Revenue Opportunities.** `Revenue Opportunities.pbix` is Microsoft's
  unmodified public `2026 Power BI Samples Revamp/Revenue Opportunities.pbix`.
  Its model is stored in the compressed `DataModel`. Tests compare the model
  read from that archive with the PBIP conversion.
- **Revenue Opportunities Features.** This variant adds a calculation group
  with selection expressions, two roles (a row filter and a hidden table),
  a DAX user-defined function at compatibility level 1702, a KPI, a dynamic
  format string, a detail-rows expression, and an M parameter. The PBIX and
  PBIP were saved from the same Power BI Desktop session so tests can
  compare them field by field.
- **AdventureWorks Sales.** `AdventureWorks Sales.pbit` was exported from
  Microsoft's public `2026 Power BI Samples Revamp/AdventureWorks Sales.pbix`.
  It contains the model schema and report definition without the PBIX data
  model. Tests compare it with the AdventureWorks PBIP conversion.

Power BI Desktop regenerates local `.pbi/` folders when it opens a project.
The repository stores the sample definitions without those generated files.

## Source and license

The samples were copied or exported from
[Microsoft's Power BI Desktop samples](https://github.com/microsoft/powerbi-desktop-samples).
Their redistribution is covered by the Microsoft MIT license reproduced below.
ripbi's root Apache-2.0/MIT license applies to ripbi's source code.

---

MIT License

Copyright (c) Microsoft Corporation. All rights reserved.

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
