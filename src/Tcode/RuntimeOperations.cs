using System.Text.Json.Nodes;
using Fuju.Fluent;

namespace Tcode;

public sealed partial class Workspace
{
    private void ReceiveOperation(RuntimeText text, string kind, JsonObject fields)
    {
        string operation = "operation:" + Field(fields, "operation");
        string detail = Field(fields, "detail");
        void Finish(string title, InfoBarSeverity severity)
        {
            RemoveCard(operation);
            if (detail.Length > 0) Card(operation, title, severity, detail);
            else NotifyRuntime(title, severity);
        }
        void Start(string title, string? label = null, Action? action = null) =>
            Card(operation, title, InfoBarSeverity.Informational, label: label, action: action, running: true);
        void Cancel(string command, string field, string id)
        {
            if (!ViewOnly && id.Length != 0) Command(command, new() { [field] = id });
        }
        switch (kind)
        {
            case "provider_updates_available":
                var updates = Entries(fields["updates"]).ToArray();
                var automatic = updates.Where(item => (bool?)item["automatic"] == true)
                    .Select(item => Field(item, "provider")).Where(name => name.Length > 0).Distinct().ToList();
                if (updates.Length == 0) return;
                if (automatic.Count == 0 || ViewOnly) NotifyRuntime(text.Updates(updates), InfoBarSeverity.Informational);
                else Card("updates", text.Updates(updates), InfoBarSeverity.Informational, label: "providers.update_all",
                    action: () => Command("update_providers", new() { ["providers"] = ToStringArray(automatic) }));
                return;
            case "provider_update_started" or "provider_update_progress" or "provider_update_cancelled" or "provider_update_finished":
                if (fields["run"] is not JsonObject run) return;
                var message = text.Update(kind, run, out var failure);
                RemoveCard("updates");
                if (kind == "provider_update_cancelled") Finish(message, InfoBarSeverity.Informational);
                else if (kind == "provider_update_finished")
                {
                    detail = failure ?? "";
                    Finish(message, failure == null ? InfoBarSeverity.Success : InfoBarSeverity.Error);
                }
                else if ((bool?)run["stopping"] == true) Start(message);
                else Start(message, "providers.cancel_update", () => Command("cancel_provider_update"));
                return;
            case "git_started": Start(text.Git(Field(fields, "action"), false)); return;
            case "git_succeeded": Finish(text.Git(Field(fields, "action"), true), InfoBarSeverity.Success); return;
            case "git_busy": NotifyRuntime(L("git.toast.busy"), InfoBarSeverity.Warning); return;
            case "git_failed":
                if (Error == detail) Error = "";
                if (!ViewOnly && fields["retry"] is JsonObject retry)
                    Card(operation, L("git.toast.failed"), InfoBarSeverity.Error, detail, "git.toast.retry",
                        () => Command("run_git_action", (JsonObject)retry.DeepClone()));
                else Finish(L("git.toast.failed"), InfoBarSeverity.Error);
                return;
            case "commit_message_generated":
                NotifyRuntime(L("git.toast.message_generated"), InfoBarSeverity.Success);
                return;
            case "commit_message_failed": Finish(L("git.toast.failed"), InfoBarSeverity.Error); return;
            case "acp_install_started":
                Start(text.Install(kind, fields), "providers.acp.cancel_install",
                    () => Cancel("cancel_acp_install", "id", Field(fields, "id")));
                return;
            case "acp_install_succeeded" or "acp_install_cancelled" or "acp_install_failed":
                Finish(text.Install(kind, fields), OutcomeSeverity(kind));
                return;
            case "plugin_operation_started":
                Start(text.Plugin(kind, fields["target"] as JsonObject), "providers.plugins.toast.cancel",
                    () => Cancel("cancel_plugin_operation", "profile_id", Field(fields, "profile_id")));
                return;
            case "plugin_operation_succeeded" or "plugin_operation_cancelled" or "plugin_operation_failed":
                Finish(text.Plugin(kind, fields["target"] as JsonObject), OutcomeSeverity(kind));
                return;
            case "pull_request_watch" or "pull_request_stack":
                var session = Field(fields, "session_id");
                var (title, severity) = kind == "pull_request_stack"
                    ? text.Stack(fields) : (text.Watch(fields), InfoBarSeverity.Informational);
                Card(kind + ":" + session + ":" + Field(fields, kind == "pull_request_stack" ? "stack" : "number"),
                    title, severity, label: "pull_requests.open_thread", action: () =>
                    {
                        ActivateForNotification?.Invoke();
                        RequestThread(session, null);
                    });
                return;
        }
    }

    private static InfoBarSeverity OutcomeSeverity(string kind) =>
        kind.EndsWith("_succeeded", StringComparison.Ordinal) ? InfoBarSeverity.Success :
        kind.EndsWith("_failed", StringComparison.Ordinal) ? InfoBarSeverity.Error : InfoBarSeverity.Informational;
}
