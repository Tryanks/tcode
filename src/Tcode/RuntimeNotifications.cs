using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.Fluent.FluentUI;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record RuntimeCard(string Key, string Message, InfoBarSeverity Severity,
        string? Details, string? Label, Action? Action, long Order, ThreadUndo? Undo);
    private readonly Dictionary<string, RuntimeCard> runtimeCards = [];
    private readonly Signal<int> runtimeRevision = new(0);
    private long runtimeSequence;

    private void ClearRuntimeCards()
    {
        if (runtimeCards.Count == 0) return;
        runtimeCards.Clear();
        runtimeRevision.Value++;
    }

    private void RemoveCard(string key)
    {
        if (runtimeCards.Remove(key)) runtimeRevision.Value++;
    }

    private void Card(string key, string message, InfoBarSeverity severity, string? details = null,
        string? label = null, Action? action = null, bool running = false, ThreadUndo? undo = null)
    {
        if (message.Length == 0) return;
        if (runtimeCards.Count >= 32 && !runtimeCards.ContainsKey(key))
            RemoveCard(runtimeCards.Values.MinBy(card => card.Order)!.Key);
        var card = new RuntimeCard(key, message, severity, details, label, action, System.Diagnostics.Stopwatch.GetTimestamp(), undo);
        runtimeCards[key] = card;
        runtimeRevision.Value++;
        if (!running) _ = ExpireCard(card);
    }

    private async Task ExpireCard(RuntimeCard card)
    {
        try { await Task.Delay(TimeSpan.FromSeconds(20), Unmounted).ConfigureAwait(false); }
        catch (OperationCanceledException) { return; }
        window.Post(() =>
        {
            if (!Unmounted.IsCancellationRequested && ReferenceEquals(runtimeCards.GetValueOrDefault(card.Key), card))
                RemoveCard(card.Key);
        });
    }

    private Node RuntimeCards() => Dynamic(() =>
    {
        var hosts = PaletteHosts();
        var cards = new List<(Workspace Host, RuntimeCard Card)>();
        foreach (var host in hosts)
        {
            _ = host.runtimeRevision.Value;
            if (host.IsMounted) cards.AddRange(host.runtimeCards.Values.Select(card => (host, card)));
        }
        if (cards.Count == 0) return Stack().Visible(() => false);
        return Column(cards.OrderByDescending(c => c.Card.Order).Take(Design.Compact ? 1 : 3).Select(pair =>
        {
            var (host, card) = pair;
            bool CurrentCard() => host.IsMounted && ReferenceEquals(host.runtimeCards.GetValueOrDefault(card.Key), card);
            void Close() { if (CurrentCard()) host.RemoveCard(card.Key); }
            var actions = new List<Node>();
            if (card.Details is { Length: > 0 } details)
                actions.Add(SubtleButton(L("toast.show_details"), () => _ = RuntimeDetails(card.Message, details)));
            if (card.Action != null && card.Label != null)
                actions.Add(Button(L(card.Label), () =>
                {
                    if (!CurrentCard() || !host.Online || !PaletteHosts().Contains(host)) return;
                    Close();
                    card.Action();
                }));
            var message = hosts.Count > 1 ? new RuntimeText(locale).OnHost(host.SettingsHostName(), card.Message) : card.Message;
            return InfoBar(card.Severity, null, message, closed: Close,
                action: actions.Count == 0 ? null : Row(actions.ToArray()).AlignItems(Align.Center).Gap(6))
                .Background(Design.Popover).CornerRadius(6).Elevation(Design.OverlayShadow);
        }).ToArray()).AlignItems(Align.Stretch).Gap(8).Width(Math.Clamp(window.Size.Width - 32, 160, 434))
            .Padding(4).AlignSelf(Align.End, Design.Compact && MainPage is "threads" or "arrange" ? Align.End : Align.Start);
    });

    private async Task RuntimeDetails(string heading, string details)
    {
        await SettingsDialog(heading, close => Column(
            ScrollView(Text(details).Font(Design.Sans).FontSize(14).Wrap()).MaxHeight(Math.Max(100, window.Size.Height - 200)),
            Row(Button(L("toast.copy_error"), async ct =>
            {
                if (window.Clipboard != null) await window.Clipboard.SetTextAsync(details);
            }), AccentButton(L("controls.close"), () => close(true))).Justify(Justify.End).Gap(8))
            .AlignItems(Align.Stretch).Gap(12));
    }

    private void NotifyRuntime(string message, InfoBarSeverity severity)
    {
        if (message.Length == 0 || !IsMounted) return;
        if (message.Length > 260 || message.Contains('\n'))
        {
            int line = message.IndexOf('\n');
            int end = Math.Min(100, line > 0 ? line : message.Length);
            if (char.IsHighSurrogate(message[end - 1])) end--;
            Card("details:" + ++runtimeSequence, message[..end] + "…", severity, message);
            return;
        }
        if (PaletteHosts().Count > 1) message = new RuntimeText(locale).OnHost(SettingsHostName(), message);
        Toast.Show(this, message, severity, closable: true);
    }

    private void ReceiveRuntime(JsonObject data)
    {
        if (data["content"] is not JsonObject payload) return;
        var text = new RuntimeText(locale);
        string kind = Field(payload, "type");
        var fields = payload["content"] as JsonObject;
        switch (Field(data, "type"))
        {
            case "error":
                if (kind == "working_directory_missing" && HostIsVisible && !ViewOnly &&
                    Common.Projects.TryGetValue(Field(fields, "project_id"), out var project))
                    _ = ChangeProjectRoot(project);
                else NotifyRuntime(text.Error(kind, payload["content"]), InfoBarSeverity.Error);
                break;
            case "notice":
                var (message, severity) = text.Notice(kind, fields);
                NotifyRuntime(message, severity);
                break;
            case "toast": ReceiveOperation(text, kind, fields ?? new()); break;
            case "effect":
                if (kind == "copy_to_clipboard" && (string?)fields?["text"] is { } copied)
                    _ = window.Clipboard?.SetTextAsync(copied);
                break;
        }
    }
}
