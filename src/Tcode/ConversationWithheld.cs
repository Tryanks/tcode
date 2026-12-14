using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class WithheldRecord(Workspace owner, string session, long row, long bytes) : Component
    {
        private readonly Signal<string> failure = new("");
        private readonly Signal<bool> loading = new(false);
        private CancellationTokenSource? transfer;

        protected override Node Build()
        {
            Unmounted.Register(() =>
            {
                transfer?.Cancel();
                transfer?.Dispose();
                transfer = null;
            });
            string Label(string key) => owner.L(key).Replace("%{size}", MeasuredSize(bytes));
            return Column(
                Text(() => failure.Value.Length == 0 ? Label(loading.Value ? "chat.record_loading" : "chat.record_withheld")
                    : Label("chat.record_load_failed").Replace("%{error}", failure.Value)).Wrap().Selectable(),
                Row(Button(owner.L("chat.load_record"), Load).Visible(() => !loading.Value),
                    SubtleButton(owner.L("chat.cancel_record_load"), () => transfer?.Cancel()).Visible(() => loading.Value))
                    .AlignItems(Align.Center)).Gap(6).TestId($"withheld-{row}");
        }

        private async Task Load(CancellationToken cancel)
        {
            if (transfer != null || owner.SessionId != session || owner.connection is not { } machine) return;
            var active = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            transfer = active;
            failure.Value = "";
            loading.Value = true;
            try
            {
                var target = new JsonObject { ["type"] = "record", ["session_id"] = session, ["row"] = row };
                var loaded = await RecordSource.Read(machine, target, active.Token);
                if (!active.IsCancellationRequested && owner.SessionId == session && machine == owner.connection)
                {
                    if (loaded?["event"] is not JsonObject original || Field(original, "type") is "" or "record_withheld")
                        failure.Value = owner.L("chat.unreadable_record_one");
                    else if (ReplaceWithheldRecord(owner.replica.Records, row, loaded))
                    {
                        owner.conversationLog.Invalidate();
                        owner.Refresh();
                    }
                }
            }
            catch (OperationCanceledException) when (active.IsCancellationRequested) { }
            catch (Exception error) { if (!active.IsCancellationRequested) failure.Value = error.Message; }
            active.Dispose();
            transfer = null;
            loading.Value = false;
        }
    }

    private static class RecordSource
    {
        internal static async Task<JsonNode?> Read(Connection machine, JsonObject target, CancellationToken token)
        {
            using var buffer = new MemoryStream();
            await machine.CopyOriginalAsync(target, buffer, token).ConfigureAwait(false);
            buffer.Position = 0;
            return await JsonNode.ParseAsync(buffer, cancellationToken: token).ConfigureAwait(false);
        }
    }

    internal static bool ReplaceWithheldRecord(List<JsonNode> records, long row, JsonNode original)
    {
        int index = records.FindIndex(record => Field(record["event"], "type") == "record_withheld" &&
            record["event"]!["row"] is JsonValue position && position.TryGetValue<long>(out var at) && at == row);
        if (index < 0) return false;
        records[index] = original;
        return true;
    }
}
