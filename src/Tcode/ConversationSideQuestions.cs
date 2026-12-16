using Fuju;
using System.Text.Json.Nodes;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record SideResult(string? Text = null, string? Instructions = null,
        string? Reason = null, bool Unanswered = false);

    private sealed class SideQuestion(string host, string session, string harness, string question)
    {
        internal readonly string Host = host;
        internal readonly string Session = session;
        internal readonly string Harness = harness;
        internal readonly string Question = question;
        internal readonly Signal<SideResult?> Result = new(null);
    }

    private readonly StateList<SideQuestion> sideQuestions = new();
    private bool SideQuestionsOffered => ComposerEditable && Flag(SessionStatus, "side_questions");

    private void AskSideQuestion(string id, MessageDraft draft, string question)
    {
        if (question.Length == 0) { Error = L("composer.btw_usage"); return; }
        if (!Online) { Error = L("mobile.offline_message"); return; }
        if (Error == L("composer.btw_usage")) Error = "";
        var card = new SideQuestion(HostId, id, HarnessName(SessionStatus), question);
        sideQuestions.Add(card);
        UpdateMessageText(id, draft, "");
        _ = ReadSideAnswer(card);
    }

    private async Task ReadSideAnswer(SideQuestion card)
    {
        SideResult answer;
        var lifetime = Unmounted;
        try
        {
            var reply = await DispatchCommand(connection, "ask_side_question", new JsonObject
            {
                ["session_id"] = card.Session, ["question"] = card.Question
            }).ConfigureAwait(false);
            answer = Field(reply, "type") == "side_answer" && reply?["content"] is JsonObject content
                ? new((string?)content["text"], (string?)content["instructions"])
                : new(Unanswered: true);
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { return; }
        catch (Connection.Rejected e) when (e.Code == "side_question_unanswered") { answer = new(Unanswered: true); }
        catch (Exception e) { answer = new(Reason: e.Message); }
        if (lifetime.IsCancellationRequested) return;
        window.Post(() =>
        {
            if (!lifetime.IsCancellationRequested && sideQuestions.Contains(card))
                card.Result.Value = answer;
        });
    }

    private Node? SideQuestionPanel()
    {
        var visible = sideQuestions.Where(q => q.Host == HostId && q.Session == SessionId).ToArray();
        if (visible.Length == 0) return null;
        var rows = Column().Gap(6).AlignItems(Align.Stretch);
        foreach (var card in visible) rows.Add(Dynamic(() => SideQuestionCard(card)));
        return ScrollView(rows).MaxHeight(Math.Clamp(window.Size.Height * .36f, 120, 320));
    }

    private Node SideQuestionCard(SideQuestion card)
    {
        var result = card.Result.Value;
        var size = Design.Compact ? 44 : 26;
        var header = Row(Text("/btw").FontSize(12).Color(Design.Muted),
            Text(card.Question).FontSize(14).FontWeight(500).Wrap().Grow().MinWidth(0))
            .Gap(6).AlignItems(Align.Center);
        if (result?.Text is { Length: > 0 } text)
            header.Add(Design.IconButton("copy", L("chat.copy_text"), () =>
            {
                if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(text);
            }, 13, size).TestId("btw-copy"));
        header.Add(Design.IconButton("close", L("composer.side_question_dismiss"), () => sideQuestions.Remove(card),
            14, size).TestId("btw-dismiss"));
        var body = Column(header).AlignItems(Align.Stretch).Gap(4).Padding(12, 8)
            .Background(Design.Secondary).CornerRadius(10).TestId("btw-card");
        if (result?.Text is { Length: > 0 } answer)
            body.Add(LinkedMarkdown(answer).SelectionArea().TestId("btw-answer"));
        else
        {
            var status = result switch
            {
                null => L("composer.side_question_asking"),
                { Unanswered: true } => L("composer.side_question_unanswered").Replace("%{harness}", card.Harness),
                { Reason: { } error } => L("composer.side_question_failed").Replace("%{reason}", error),
                _ => L("composer.side_question_no_answer").Replace("%{harness}", card.Harness)
            };
            body.Add(Text(status).FontSize(13).Wrap().Color(result?.Reason == null ? Design.Muted : Design.Negative)
                .TestId("btw-status"));
        }
        if (result?.Instructions is { Length: > 0 } instructions)
            body.Add(Text(L("composer.side_question_instructions").Replace("%{instructions}", instructions))
                .FontSize(12).Color(Design.Muted).Wrap().TestId("btw-instructions"));
        return body;
    }
}
