using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private static bool Meaningful(Resident r) => r.History.Turns.Any(t => t.Status == "completed") ||
        r.History.Entries.Any(e => e.Kind switch
        {
            "assistant_message" or "plan" => !string.IsNullOrWhiteSpace((string?)(e.Content["text"] ?? e.Content["markdown"])),
            "command_execution" or "file_change" or "tool_call" or "subagent" or "image_read" or "web_search"
                or "plan_mode_entered" or "other" => true,
            _ => false
        });

    private async Task ConfirmRelay(Resident r, JsonObject item)
    {
        var pending = r.Meta["pending_relay"] as JsonObject;
        if (pending == null) return;
        await StopAsync(r.State, host.Stopping);
        if (!Alive(r) || r.Meta["pending_relay"] != pending)
            throw new ProtocolException("relay_confirmation_required", "Review the new provider selection.");
        JsonObject? left = null;
        if (r.Meta["resume_cursor"] is { } resume && r.Meta["pending_fork"] == null)
        {
            left = new() { ["id"] = Id(), ["resume"] = resume.DeepClone() };
            string? profile = (string?)(r.Meta["session_transfer_from"] ?? pending["from_profile"]);
            if (profile != ProviderCapabilities.Builtin(pending.Required("from_provider"))) Put(left, "profile", profile);
            Put(left, "acp_agent", pending["from_acp_agent"]);
            Put(left, "options", pending["from_options"]);
        }
        r.Meta["resume_cursor"] = null;
        r.Meta.Remove("pending_fork");
        r.Meta.Remove("pending_relay");
        RecordRelay(r, item, pending, left);
    }

    private static string RelayPrompt(string transcript, string text)
        => "You are taking over an ongoing conversation another agent worked on. The transcript follows; continue seamlessly, do not re-introduce yourself or re-do completed work.\n\n<conversation-transcript>\n" +
            transcript.Trim() + "\n</conversation-transcript>\n\n<new-user-message>\n" + text + "\n</new-user-message>";

    private void RecordRelay(Resident r, JsonObject item, JsonObject from, JsonObject? left)
    {
        var m = r.Meta;
        var path = (string?)m["moved_from"] ?? r.State.Cwd;
        var transcript = RenderRelay(r.History, path, from.Required("from_provider"), (string?)from["from_model"]);
        if (m["moved_from"] != null)
            transcript += $"The thread has since moved from \u0060{path}\u0060 to \u0060{r.State.Cwd}\u0060, the directory you now run in.\n";
        item["relay_transcript"] = transcript;
        var fields = new JsonObject
        {
            ["from_provider"] = from["from_provider"]?.DeepClone(), ["from_model"] = from["from_model"]?.DeepClone(),
            ["to_provider"] = r.Provider, ["to_model"] = m["model"]?.DeepClone(),
            ["prompt"] = RelayPrompt(transcript, (string?)item["text"] ?? "")
        };
        Put(fields, "moved_from", m["moved_from"]);
        Put(fields, "left", left);
        ClearHandoff(r);
        host.Append(r.State, new(AgentKind.ProviderRelay, fields));
    }

    private static void ClearHandoff(Resident r)
    {
        r.Meta.Remove("moved_from");
        r.Meta.Remove("session_transfer_from");
        r.Meta.Remove("handoff_due");
    }

    private string OutgoingText(Resident r, JsonObject item)
    {
        var m = r.Meta;
        if (item["relay_transcript"] == null && (m["moved_from"] != null || Flag(m["handoff_due"]) ||
            m["session_transfer_from"] != null && m["resume_cursor"] == null))
        {
            if (Meaningful(r)) RecordRelay(r, item, Source(r), null);
            else ClearHandoff(r);
        }
        var text = (string?)item["text"] ?? "";
        return item["relay_transcript"] is { } transcript ? RelayPrompt(transcript.ToString(), text) : text;
    }

    private static string SingleLine(string text)
        => string.Join(' ', text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));

    private static string PrefixRunes(string text, int count)
    {
        if (text.Length <= count) return text;
        int end = 0;
        foreach (var rune in text.EnumerateRunes())
        {
            if (--count < 0) break;
            end += rune.Utf16SequenceLength;
        }
        return text[..end];
    }

    private static string RelayExcerpt(string text, int budget)
    {
        const string marker = "\n[... text elided ...]\n";
        if (budget <= marker.Length) return PrefixRunes(text, budget);
        if (text.Length <= budget || text.EnumerateRunes().Count() <= budget) return text;
        int kept = budget - marker.Length;
        int tail = text.Length;
        for (int i = 0; i < kept / 2; i++)
        {
            Rune.DecodeLastFromUtf16(text.AsSpan(0, tail), out _, out int length);
            tail -= length;
        }
        return PrefixRunes(text, kept - kept / 2) + marker + text[tail..];
    }

    internal static string RenderRelay(SessionTimeline history, string path, string provider, string? model, int maxChars = 60000)
    {
        var firstRelay = history.Turns.FirstOrDefault(t => t.Relay != null)?.Relay;
        if (firstRelay != null)
        {
            provider = firstRelay.Required("from_provider");
            model = (string?)firstRelay["from_model"];
        }
        int completed = history.Turns.Count(t => t.Status == "completed");
        var header = $"# Conversation relay\n\n- Project: \u0060{path}\u0060\n- Original provider/model: {ProviderLabel(provider)} / {model ?? "provider default"}\n- Completed turns: {completed}\n";
        const string closing = "\n---\nThis is where the previous agent left off.\n";
        var turns = history.Entries.ToLookup(e => e.Turn);
        var blocks = new List<string>();
        for (int index = 0; index < history.Turns.Count; index++)
        {
            var body = new StringBuilder();
            foreach (var entry in turns[index]) RenderEntry(body, entry);
            if (body.Length == 0) continue;
            body.Append(history.Turns[index].Status switch
            {
                "completed" => "",
                "failed" => "> This turn failed before it completed.\n\n",
                "interrupted" => "> This turn was interrupted before it completed.\n\n",
                _ => "> This turn was still running when the conversation was handed over.\n\n"
            });
            blocks.Add($"## Turn {index + 1}\n\n{body}");
        }
        if (history.Steps.Count > 0 && blocks.Count > 0)
        {
            var plan = new StringBuilder("### Current todo state\n\n");
            if (history.Explanation != null) plan.Append(history.Explanation.Trim()).Append("\n\n");
            foreach (var step in Rows(history.Steps))
            {
                string? status = (string?)step["status"];
                plan.Append($"- [{(status == "completed" ? "x" : " ")}] {step["step"]}").Append(status is "inProgress" or "in_progress" ? " (in progress)\n" : "\n");
            }
            blocks[^1] += plan.ToString();
        }
        var framing = (header + closing).EnumerateRunes().Count();
        if (framing + blocks.Sum(block => block.EnumerateRunes().Count() + 1L) <= maxChars)
            return header + "\n" + string.Join('\n', blocks) + closing;
        string? original = (string?)history.Entries.FirstOrDefault(e => e.Kind == "user_message")?.Content["text"];
        int available = Math.Max(0, maxChars - framing - 64);
        var opening = blocks.Count <= 1 || string.IsNullOrEmpty(original) ? "" :
            RelayExcerpt($"## First user message\n\n{original}\n\n", available / 2);
        available -= opening.EnumerateRunes().Count();
        var kept = new Stack<string>();
        for (int i = blocks.Count - 1; i >= 0; i--)
        {
            int length = blocks[i].EnumerateRunes().Count() + 1;
            if (length > available)
            {
                if (kept.Count == 0 && available > 0) kept.Push(RelayExcerpt(blocks[i], available));
                break;
            }
            kept.Push(blocks[i]);
            available -= length;
        }
        var marker = blocks.Count == kept.Count ? "" : $"[... {blocks.Count - kept.Count} earlier turns elided ...]\n\n";
        return PrefixRunes(header + "\n" + opening + marker + string.Join('\n', kept) + closing, maxChars);
    }

    private static void RenderEntry(StringBuilder body, SessionEntry entry)
    {
        var data = entry.Content;
        string Field(string key) => data[key]?.ToString() ?? "";
        string Status(string value)
        {
            string status = Field("status").Replace('_', ' ');
            return value.Length == 0 ? status : status == "completed" ? value : status + ": " + value;
        }
        void Activity(string name, string target, string result)
        {
            body.Append($"- \u0060{SingleLine(name)}\u0060 — {(target.Length > 0 ? SingleLine(target) : "(no target)")} — {(result.Length > 0 ? SingleLine(result) : "completed")}\n");
        }
        void Section(string name, string text)
        {
            if (!string.IsNullOrWhiteSpace(text)) body.Append($"### {name}\n\n{text}\n\n");
        }
        switch (entry.Kind)
        {
            case "steer_requested" when !entry.Accepted: break;
            case "user_message" or "steer_requested" or "feedback": Section("User", Field("text")); break;
            case "assistant_message": Section("Assistant", Field("text")); break;
            case "plan": Section("Plan", Field("markdown")); break;
            case "plan_mode_entered": Activity("plan_mode", "entered", Field("reason")); break;
            case "command_execution":
                Activity("command", Field("command"), data["exit_code"] != null ? $"exit {data["exit_code"]}: {Field("output")}" : Status(Field("output")));
                break;
            case "file_change":
                var files = Rows(data["changes"]).Select(c => (string?)c["path"]).ToArray();
                Activity("file_change", string.Join(", ", files), $"{files.Length} file(s) changed");
                break;
            case "tool_call":
                var target = data["input"] is JsonObject args ? (args["path"] ?? args["file"] ?? args["command"] ??
                    args["query"] ?? args["url"] ?? args["target"])?.ToString() : null;
                Activity(Field("name"), target ?? data["input"]?.ToJsonString() ?? "", Status(Field("output")));
                break;
            case "subagent": Activity(Field("agent_type"), Field("description"), Status(Field("summary"))); break;
            case "warning" or "error" or "provider_start_failed":
                Activity(entry.Kind == "warning" ? "warning" : "error", "provider", (data["message"] ?? data["error"])?.ToString() ?? "");
                break;
            case "provider_relay":
                body.Append($"> Relayed from {ProviderLabel(Field("from_provider"))} to {ProviderLabel(Field("to_provider"))}.\n\n");
                break;
            case "context_compacted":
                Activity("context", "provider", $"{(Flag(data["in_progress"]) ? "compacting" : "compacted")} {Field("trigger")} {Field("pre_tokens")}");
                break;
            case "context_window_changed": Activity("context", "provider", "window set to " + Field("window")); break;
            case "session_moved": Activity("move", "thread", $"moved from \u0060{Field("from")}\u0060 to \u0060{Field("to")}\u0060"); break;
            case "thread_moved": Activity("move", "thread", $"moved to this machine from \u0060{Field("from_machine_name")}\u0060"); break;
            case "worktree_resolved": Activity("worktree", "tcode", Field("answer")); break;
            case "control_action": Activity("control", Field("actor_title"), Field("action") + (data["detail"] == null ? "" : ": " + Field("detail"))); break;
            case "image_read": Activity("image_view", Field("path"), ""); break;
            case "web_search": Activity("web_search", Field("query"), ""); break;
            case "other": Activity(Field("provider_kind"), Field("summary"), ""); break;
        }
    }
}
