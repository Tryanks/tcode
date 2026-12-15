using System.Collections.ObjectModel;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed class EventLog : Collection<JsonObject>
{
    internal long Revision { get; private set; }
    internal List<int> Compacted { get; } = [];

    internal void Compact(int row)
    {
        var original = this[row];
        if (original["missing_blobs"] != null || original["recovery"] != null) return;
        var data = original["event"]!;
        bool delta = (string?)data["type"] == "delta";
        if (!delta && (data["changes"] is not JsonArray files ||
            !files.OfType<JsonObject>().Any(f => f["diff"] != null))) return;
        var record = original.DeepClone().AsObject();
        if (delta) record["event"]!["text"] = "";
        else foreach (var file in record["event"]!["changes"]!.AsArray().OfType<JsonObject>()) file.Remove("diff");
        base.SetItem(row, record);
        Compacted.Add(row);
    }

    protected override void SetItem(int index, JsonObject item)
    {
        base.SetItem(index, item);
        Revision++;
    }

    protected override void ClearItems()
    {
        base.ClearItems();
        Revision++;
    }

    protected override void InsertItem(int index, JsonObject item)
    {
        if (index != Count) Revision++;
        base.InsertItem(index, item);
    }

    protected override void RemoveItem(int index)
    {
        base.RemoveItem(index);
        Revision++;
    }

    public void AddRange(IEnumerable<JsonObject> records)
    {
        foreach (var record in records) Add(record);
    }

    public void RemoveRange(int start, int count)
    {
        ((List<JsonObject>)Items).RemoveRange(start, count);
        Revision++;
    }

    public List<JsonObject> GetRange(int start, int count) => ((List<JsonObject>)Items).GetRange(start, count);
}
