using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node DecisionPanels()
    {
        var requests = new Signal<(JsonNode? Status, JsonNode? Scope, bool ReadOnly)>((SessionStatus, Scope, ViewOnly));
        Effect.Start(() =>
        {
            _ = ConversationControlsRevision;
            var (status, scope, readOnly) = requests.Peek();
            if (readOnly != ViewOnly || !JsonNode.DeepEquals(scope, Scope) ||
                !JsonNode.DeepEquals(status?["pending_approvals"], SessionStatus?["pending_approvals"]) ||
                !JsonNode.DeepEquals(status?["pending_user_input"], SessionStatus?["pending_user_input"]) ||
                !JsonNode.DeepEquals(status?["child_requests"], SessionStatus?["child_requests"]))
                requests.Value = (SessionStatus, Scope, ViewOnly);
        });
        return ScrollView(Dynamic(() => PendingDecisions(requests.Value.Status)))
            .MaxHeight(() => Math.Clamp(window.Size.Height * .42f, 140, 360));
    }

    private Node PendingDecisions(JsonNode? status)
    {
        var requests = Column().Gap(6).AlignItems(Align.Stretch);
        void AddRequests(string id, JsonNode? approvals, JsonNode? questions)
        {
            foreach (var approval in Elements(approvals)) requests.Add(ApprovalPanel(id, approval));
            if (questions is not null) requests.Add(QuestionPanel(id, questions));
        }
        AddRequests(SessionId, status?["pending_approvals"], status?["pending_user_input"]);
        foreach (var child in Elements(status?["child_requests"]))
        {
            string id = Field(child, "child_id");
            requests.Add(Dynamic(() =>
            {
                _ = (paneOwner ?? this).IndexRevision;
                string title = OptionalValue(Field(ThreadMeta(id), "title")) ?? id;
                return SubtleButton(L("chat.from_thread").Replace("%{title}", title),
                    () => _ = OpenThreadAnchor(new(id, null, null), beside: true)).AlignSelf(Align.Start);
            }));
            AddRequests(id, child["approvals"], child["user_input"]);
        }
        return requests;
    }

    private static readonly ColorToken WaitingBorder = ColorToken.Define(Fuju.Color.Argb(0x661447e6), Fuju.Color.Argb(0x66155dfc));
    private static readonly ColorToken WaitingFill = ColorToken.Define(Fuju.Color.Hex(0xf1f4fd), Fuju.Color.Hex(0x21293a));
    private readonly Dictionary<(string Host, string Session, string Request), QuestionPage> requestPages = [];

    private sealed class QuestionPage(string owner, bool expanded)
    {
        internal string Owner { get; } = owner;
        internal readonly Signal<bool> Expanded = new(expanded);
        internal readonly Signal<bool> Sending = new(false);
        internal readonly Questionnaire Answers = new();
        internal string SentRevision { get; set; } = "";
        internal WeakReference<Node>? Surface { get; set; }
    }

    private QuestionPage RequestPage(string session, string request, bool expanded = true)
    {
        var key = (HostId, session, request);
        if (!requestPages.TryGetValue(key, out var page) || page.Owner != SessionId)
            requestPages[key] = page = new(SessionId, expanded);
        return page;
    }

    private void DiscardResolvedRequests()
    {
        if (requestPages.Count == 0 || SessionStatus == null) return;
        var pending = new HashSet<(string, string)>();
        void Add(string session, JsonNode? approvals, JsonNode? input)
        {
            foreach (var approval in Elements(approvals)) pending.Add((session, Field(approval, "id")));
            if (input == null) return;
            var request = Field(input, "request_id");
            pending.Add((session, request));
            if (requestPages.TryGetValue((HostId, session, request), out var page) && page.Owner == SessionId &&
                page.Sending.Value && Field(input, "revision") != page.SentRevision)
                page.Sending.Value = false;
        }
        Add(SessionId, SessionStatus["pending_approvals"], SessionStatus["pending_user_input"]);
        foreach (var child in Elements(SessionStatus["child_requests"]))
            Add(Field(child, "child_id"), child["approvals"], child["user_input"]);
        foreach (var (key, page) in requestPages)
            if (key.Host == HostId && page.Owner == SessionId && !pending.Contains((key.Session, key.Request)))
                requestPages.Remove(key);
    }

    private JsonNode? PendingRequest(string session, string request, bool approval)
    {
        bool own = session == SessionId;
        var status = own ? SessionStatus : Elements(SessionStatus?["child_requests"])
            .FirstOrDefault(child => Field(child, "child_id") == session);
        if (status == null) return null;
        if (approval) return Elements(status[own ? "pending_approvals" : "approvals"])
            .FirstOrDefault(pending => Field(pending, "id") == request);
        var input = status[own ? "pending_user_input" : "user_input"];
        return Field(input, "request_id") == request ? input : null;
    }

    private async Task Respond(QuestionPage page, string action, JsonObject message)
    {
        string session = Field(message, "session_id"), request = Field(message, "request_id");
        var input = PendingRequest(session, request, action == "respond_approval");
        if (!ComposerEditable || page.Sending.Value || page.Owner != SessionId ||
            requestPages.GetValueOrDefault((HostId, session, request)) != page ||
            input == null ||
            session != SessionId && conversationLog.ChildAnswer(session, request) != null) return;
        page.SentRevision = Field(input, "revision");
        page.Sending.Value = true;
        if (await SendCommand(action, message).ConfigureAwait(false) == null)
            window.Post(() => page.Sending.Value = false);
    }

    private void AdvanceQuestion(string session, string request, QuestionPage page, JsonNode[] questions, int index)
    {
        if (ViewOnly || page.Sending.Value || page.Answers.Advance(questions, index) is not { } response) return;
        _ = Respond(page, "respond_user_input", new()
            { ["session_id"] = session, ["request_id"] = request, ["answers"] = response });
    }

    private JsonNode? BlockingQuestion => SessionStatus?["pending_user_input"] is { } request &&
        Field(request, "delivery") != "async" ? request : null;

    private bool AnswerFromComposer(JsonNode request, MessageDraft draft, int? option = null)
    {
        if (ViewOnly || Flag(SessionStatus, "conversation_read_only")) return false;
        var questions = Elements(request["questions"]).ToArray();
        if (questions.Length == 0) return false;
        string requestId = Field(request, "request_id");
        var page = RequestPage(SessionId, requestId);
        if (page.Sending.Value) return false;
        int i = Math.Clamp(page.Answers.Index.Value, 0, questions.Length - 1);
        var question = questions[i];
        var answer = page.Answers.For(question);
        bool multiple = Flag(question, "multi_select");
        if (option is { } at)
        {
            var choices = Elements(question["options"]).ToArray();
            if ((uint)at >= choices.Length || draft.Text.Value.Length != 0) return false;
            answer.Toggle(Field(choices[at], "label"), multiple);
            if (multiple) return true;
        }
        else
        {
            var typed = draft.Text.Value.Trim();
            if (typed.Length == 0) return false;
            answer.Edit(typed, multiple);
            UpdateMessageText(SessionId, draft, "");
        }
        AdvanceQuestion(SessionId, requestId, page, questions, i);
        return true;
    }

    private static Node RequestSurface(QuestionPage page, Node body)
    {
        var panel = Column(body).AlignItems(Align.Stretch).Background(WaitingFill)
            .Border(1, WaitingBorder).Padding(1).CornerRadius(14).Clip().Focusable();
        page.Surface = new(panel);
        return panel;
    }

    private void RevealRequest(string child, string request)
    {
        if (!requestPages.TryGetValue((HostId, child, request), out var page) || page.Owner != SessionId ||
            page.Surface == null || !page.Surface.TryGetTarget(out var surface) || !surface.IsMounted) return;
        page.Expanded.Value = true;
        surface.Focus();
        Scroller.BringIntoView(surface);
    }

    private static readonly ColorToken RequestTileFill = ColorToken.Define(
        Theme.Light.Get(Design.Ink).WithAlpha(.07f), Theme.Dark.Get(Design.Ink).WithAlpha(.07f));
    private static readonly ColorToken RejectTint = ColorToken.Define(
        Theme.Light.Get(Design.Negative).WithAlpha(.02f), Theme.Dark.Get(Design.Negative).WithAlpha(.02f));
    private static readonly ColorToken RequestButtonFill = ColorToken.Define(
        Theme.Light.Get(Design.Canvas).WithAlpha(1), Theme.Dark.Get(Design.Canvas).WithAlpha(1));

    private static Node RequestTile(string icon) => Row(Design.Icon(icon, 17)).Width(32).Height(32)
        .AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(9).Foreground(Design.Muted).Background(RequestTileFill);

    private Node ApprovalPanel(string session, JsonNode request)
    {
        string id = Field(request, "id");
        var page = RequestPage(session, id);
        var expanded = page.Expanded;
        var kind = request["kind"];
        var (key, icon) = Field(kind, "kind") switch
        {
            "exec_command" => ("command_requested", "square-terminal"), "file_read" => ("file_read_requested", "file-text"),
            "file_change" => ("file_requested", "pencil"), "plan" => ("plan_requested", "map"), _ => ("tool_requested", "puzzle")
        };
        string title = Design.Compact && key != "plan_requested"
            ? L("mobile." + (key == "file_read_requested" ? "read_requested" : key == "file_requested" ? "files_requested" : key))
            : L("approval." + key);
        var header = Row(RequestTile(icon), Text(title).MinWidth(0).Grow().FontSize(14).FontWeight(500),
                Text(L(Design.Compact ? "mobile.approval" : "approval.pending")).FontSize(12).LineHeight(16).Color(Design.Blue),
                Dynamic(() => Design.Icon(expanded.Value ? "chevron-down" : "chevron-right", 14)))
            .Gap(10).Padding(12, 9).AlignItems(Align.Center).AccessibleName(title)
            .Role(Fuju.Accessibility.SemanticRole.Button).Clickable(() => expanded.Value = !expanded.Value);
        var body = Column(header).AlignItems(Align.Stretch);
        body.Add(Show(() => expanded.Value, () =>
        {
            var details = Column().Gap(4).Padding(12, 11).AlignItems(Align.Stretch);
            foreach (string prop in new[] { "command", "name", "input", "detail" })
                if (Field(kind, prop) is { Length: > 0 } text) details.Add(Text(text).Font(CodeFont).FontSize(13).LineHeight(20).Wrap().Selectable());
            if (Field(kind, "description") is { Length: > 0 } description)
                details.Add(Text(description).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted).Wrap());
            if (Field(kind, "cwd") is { Length: > 0 } cwd)
                details.Add(Text(L("approval.in_directory").Replace("%{cwd}", cwd)).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted).Wrap().Selectable());
            if (Field(kind, "markdown") is { Length: > 0 } markdown) details.Add(LinkedMarkdown(markdown));
            if (kind?["changes"] is JsonArray changes) details.Add(ChangedFiles(changes, new(DiffSource.Approval, id, session)));
            if (Field(request, "reason") is { Length: > 0 } reason) details.Add(Text(reason).Wrap().Selectable());
            if (Field(request, "blocked_path") is { Length: > 0 } path)
                details.Add(Text(L("approval.blocked_path").Replace("%{path}", path)).FontSize(12).Color(Design.Muted).Wrap());
            return Column(Stack().Height(1).Background(Design.Border), ScrollView(details).MaxHeight(240)).AlignItems(Align.Stretch);
        }));
        var options = Wrap().Gap(8).MinWidth(0).Grow();
        bool OwnerOnly() => Field(Scope?["content"]?["policy"], "approval") == "reviewed_only" && Field(kind, "kind") != "plan";
        bool CanDecide() => ComposerEditable && !OwnerOnly() && !page.Sending.Value;
        void Decide(JsonNode? decision)
        {
            if (CanDecide()) _ = Respond(page, "respond_approval", new()
                { ["session_id"] = session, ["request_id"] = id, ["decision"] = decision });
        }
        foreach (var option in Elements(request["options"]))
        {
            string label = Field(option, "label"), optionId = Field(option, "id");
            var button = ApprovalButton(label, () => Decide(new JsonObject { ["option"] = optionId }));
            if (Field(option, "kind").StartsWith("reject", StringComparison.Ordinal))
                button.Foreground(Design.Negative).Border(1, Design.Negative).Background(RejectTint);
            options.Add(button);
        }
        body.Add(Show(OwnerOnly, () => Text(L("approval.space_reviewed_only")).Wrap().Padding(14, 4, 14, 4)));
        body.Add(Stack().Height(1).Background(Design.Border));
        body.Add(Row(options, ApprovalButton(L("approval.cancel_turn"), () => Decide(JsonValue.Create("cancel")), ghost: true))
            .Gap(8).AlignItems(Align.Start).Padding(12, 8).Enabled(CanDecide).Opacity(() => CanDecide() ? 1 : .5f));
        return RequestSurface(page, body);
    }

    private static Node ApprovalButton(string label, Action click, bool ghost = false)
    {
        var button = Row(Text(label).FontSize(12).LineHeight(16)).Padding(9, 0).Height(Design.Compact ? 44 : 28)
            .AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(6).Foreground(Design.Ink)
            .Hover(style => style.Background(Design.Hover)).Pressed(style => style.Background(Design.Active))
            .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(label).Focusable().Clickable(click);
        if (!ghost) button.Border(1, Design.Input).Background(RequestButtonFill);
        return button;
    }

    private Node QuestionPanel(string session, JsonNode request)
    {
        var questions = Elements(request["questions"]).ToArray();
        if (questions.Length == 0) return Stack();
        string requestId = Field(request, "request_id");
        bool blocking = Field(request, "delivery") != "async";
        var page = RequestPage(session, requestId, blocking);
        bool Answered(int i) => Flag(questions[i], "optional") || page.Answers.For(questions[i]).HasValue;
        void Advance(int i) => AdvanceQuestion(session, requestId, page, questions, i);
        return RequestSurface(page, Dynamic(() =>
        {
            int i = Math.Clamp(page.Answers.Index.Value, 0, questions.Length - 1);
            var question = questions[i];
            var answer = page.Answers.For(question);
            bool multi = Flag(question, "multi_select");
            string title = Field(question, "header");
            if (title.Length == 0) title = L("userinput.async_header");
            var header = Row(RequestTile("circle-question-mark"), Text(title).FontSize(14).FontWeight(500).Grow().MinWidth(0))
                .Gap(10).Padding(12, 9).AlignItems(Align.Center);
            if (Flag(question, "optional")) header.Add(Text(L("userinput.optional")).FontSize(12).Color(Design.Muted));
            if (questions.Length > 1)
            {
                header.Add(Design.IconButton("chevron-left", L("userinput.previous"), () => page.Answers.Index.Value = i - 1, 14, 24).Enabled(i > 0));
                header.Add(Text(L("userinput.question_count").Replace("%{index}", (i + 1).ToString()).Replace("%{total}", questions.Length.ToString())).FontSize(12));
                header.Add(Design.IconButton("chevron-right", L("userinput.next_question"), () => page.Answers.Index.Value = i + 1, 14, 24).Enabled(i + 1 < questions.Length));
            }
            header.Add(Design.IconButton(page.Expanded.Value ? "chevron-down" : "chevron-up", L(page.Expanded.Value ? "userinput.collapse" : "userinput.answer"), () => page.Expanded.Value = !page.Expanded.Value));
            var panel = Column(header).AlignItems(Align.Stretch);
            if (!page.Expanded.Value) return panel;
            panel.Add(Stack().Height(1).Background(Design.Border));
            if (Field(request, "validation_error") is { Length: > 0 } validation)
                panel.Add(Text(validation).Wrap().Color(Design.Negative).FontSize(13).Padding(12, 8, 12, 0)
                    .TestId("question-validation-" + Field(request, "revision")));
            var optionRows = Column().Gap(4).AlignItems(Align.Stretch);
            var body = Column(Text(Field(question, "question")).FontSize(14).LineHeight(20).Wrap().Selectable(), optionRows)
                .Gap(8).Padding(12, 11).AlignItems(Align.Stretch);
            var options = Elements(question["options"]).ToArray();
            for (int at = 0; at < options.Length; at++)
            {
                string label = Field(options[at], "label"), hint = Field(options[at], "description");
                int number = at + 1;
                var labelRow = Row().Gap(6).AlignItems(Align.Center);
                if (blocking) labelRow.Add(Text(number.ToString()).FontSize(14).Foreground(Design.Muted));
                labelRow.Add(Text(label).FontSize(14).LineHeight(20).Wrap().MinWidth(0));
                var labels = Column(labelRow).Gap(2).MinWidth(0).Grow();
                if (hint.Length > 0) labels.Add(Text(hint).Color(Design.Muted).FontSize(12).LineHeight(16).Wrap());
                var mark = Stack().Width(16).Height(16).CornerRadius(multi ? 5 : 8).Border(1, Design.Muted);
                var markView = Stack(mark, Show(() => answer.Choices.Value.Contains(label),
                        () => Stack().Width(8).Height(8).CornerRadius(4).Background(Design.Blue))).AlignItems(Align.Center);
                optionRows.Add(Row(Column(markView).Padding(0, 2, 0, 0), labels).Gap(8).Padding(8, 4).AlignItems(Align.Start).CornerRadius(8)
                    .Hover(s => s.Background(Design.Hover)).Role(Fuju.Accessibility.SemanticRole.Button)
                    .AccessibleName(label).AccessibleDescription(hint).Focusable().Clickable(() =>
                    {
                        answer.Toggle(label, multi);
                        if (!multi) Advance(i);
                    }));
            }
            TextEditorNode? input = null;
            input = TextField(() => answer.FreeText.Value, text => answer.Edit(text, multi))
                .Placeholder(L("userinput.custom_placeholder")).AccessibleName(Field(question, "question")).Grow().MinWidth(0)
                .Background(Fuju.Color.Transparent).Border(0, Fuju.Color.Transparent).Padding(10, 4).FontSize(14)
                .Hover(style => style.Background(Fuju.Color.Transparent)).Focused(style => style.Background(Fuju.Color.Transparent))
                .OnKeyDown(e => { if (e.Key == Key.Enter && input?.IsComposing != true && Answered(i)) { e.Handled = true; Advance(i); } });
            Design.PreserveEditor(input, answer);
            body.Add(Row(input, Dynamic(() => Design.IconButton("arrow-up",
                    L(Flag(question, "optional") && !answer.HasValue ? "userinput.skip" : "userinput.submit_custom"),
                    () => Advance(i), 12, Design.Compact ? 44 : 24).Enabled(() => Answered(i)).AlignSelf(Align.End))).MinHeight(38).AlignItems(Align.Center)
                .Padding(8, 0, 0, 0).Gap(8).Background(Design.Canvas).Border(1, Design.Input).CornerRadius(10));
            if (multi) body.Add(Row(Text(L("userinput.multi_hint")).Color(Design.Muted).FontSize(12).Grow(),
                ChatAction("", L(i == questions.Length - 1 ? "userinput.done" : "userinput.confirm_next"), () => Advance(i))
                    .Enabled(() => Answered(i))).Gap(8).AlignItems(Align.Center));
            else if (!blocking) body.Add(Text(L("userinput.async_hint")).Color(Design.Muted).FontSize(12).Wrap());
            panel.Add(body.Enabled(() => !ViewOnly && !page.Sending.Value));
            return panel;
        }));
    }
}
