using System.Collections.ObjectModel;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed class EventLog : Collection<JsonObject>
{
    internal long Revision { get; private set; }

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
