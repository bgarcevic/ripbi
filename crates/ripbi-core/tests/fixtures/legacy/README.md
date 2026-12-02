# Archive ingestion fixtures

Use these archives to test readers when a PBIX or PBIT contains older report
layouts or is missing an M expression.

- `legacy-layout.pbix`, `missing-m.pbit`, and `mashup-fallback.pbit` are synthetic.
- `layout-source.json` is the readable source for the UTF-16 legacy layout.
  It captures sections, visual containers, and visual configuration and query
  JSON stored as strings. The public fixture used for manual validation is
  available [upstream](https://github.com/Hugoberry/pbixray/blob/master/data/old-Retail-Analysis-Sample-PBIX.pbix).

`hierarchy-alias.pbix` is generated from `hierarchy-alias.json` (visual
`config` stringified, the whole layout encoded as UTF-16LE). Its aliased
`HierarchyLevel` shape mirrors the legacy Layout of Microsoft's
`Regional Sales Sample.pbix` (issue #126).

`modern-report.pbix` contains only the PBIR report definition from the public
Microsoft AdventureWorks PBIT export. Its source and MIT attribution are in
[`samples/README.md`](../../../../../samples/README.md).
