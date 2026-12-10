# Where-used fixture

The visual on the **Order status** page uses only `Orders[Status]`. The live
table designates `OrderID` as its key and `Caption` as its default row label.
`Orders[Control]` and the table `Dormant` have no live consumers.

The project is a reduced, hand-authored fixture. The page-refresh binding
comes from the following Power BI exports.

- In **refresh config 2**, the **Config** page enables `objects.pageRefresh`.
  In the same entry, `properties.show.expr.Literal.Value` is the string
  `"true"` and `properties.refreshType.expr.Literal.Value` is `"'CDM'"`.
  The page identifies the refresh mode. [Exported PBIR page](https://github.com/bernatagulloesbrina/fabric-orchestration/blob/b34cbf3185781b905f9ada577c7ebaf16c47570b/Refresh%20Config/refresh%20config%202.Report/definition/pages/b2936ef680ee0519d02c/page.json)
- The paired model identifies the measure. Its measure **Change detection
  Maximum for last_modified_on** takes the maximum of one column and carries
  the extended property `ChangeDetectionMetadata`, with version 0 and
  interval `PT5S`. Here the equivalent measure is `Orders[Poll]` and its
  input is `Orders[Revision]`. [Exported TMDL table](https://github.com/bernatagulloesbrina/fabric-orchestration/blob/b34cbf3185781b905f9ada577c7ebaf16c47570b/Refresh%20Config/refresh%20config%202.SemanticModel/definition/tables/refresh_jobs.tmdl)
- The **Ferries RTI** page stores the same enabled settings in a legacy
  section's stringified `config`. **Video Ferries PBI** retains the CDM mode
  with `show` set to `"false"`. This supplies the legacy reader's enabled
  and disabled examples. [Exported legacy report](https://github.com/qkfang/ferry-world-rayfin/blob/a6f540c92971c9f72cbb55e4a98c4024ecca9a6f/fabric/Ferries_PBI.Report/report.json)

The before/after tests copy this project and remove one flag from the live
table or one page's `pageRefresh` entry. The measure, its extended property,
its DAX, and the unrelated visual are present in every run.
