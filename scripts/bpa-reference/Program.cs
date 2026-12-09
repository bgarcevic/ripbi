// Capture findings from Tabular Editor's own offline analyzer. Only owner display
// names are normalized to ripbi's JSON spelling. Any reference error aborts the capture.
using TabularEditor.BestPracticeAnalyzer;
using TabularEditor.TOMWrapper;
using Newtonsoft.Json;

var model = new TabularModelHandler(args[0]).Model;
var rules = JsonConvert.DeserializeObject<List<BestPracticeRule>>(File.ReadAllText(args[1]));
var output = new SortedDictionary<string, string[]>(StringComparer.Ordinal);
foreach (var rule in rules)
{
    var rows = rule.Analyze(model).ToList();
    if (rows.Any(r => r.RuleHasError || r.InvalidCompatibilityLevel || !r.RuleEnabled))
        throw new InvalidOperationException($"Reference analyzer could not evaluate {rule.ID}: {rule.ErrorMessage}");
    output[rule.ID] = rows.Where(r => r.Object != null && !r.Ignored)
        .Select(r => r.Object switch {
            Measure m => m.Table.DaxObjectFullName + m.DaxObjectName,
            Table t => "table " + t.DaxObjectFullName,
            SingleColumnRelationship rel => "relationship " + rel.FromColumn.DaxObjectFullName + " -> " + rel.ToColumn.DaxObjectFullName,
            _ => r.ObjectName
        })
        .OrderBy(name => name, StringComparer.Ordinal).ToArray();
}
File.WriteAllText(args[2], JsonConvert.SerializeObject(output, Formatting.Indented).Replace("\r\n", "\n") + "\n");
