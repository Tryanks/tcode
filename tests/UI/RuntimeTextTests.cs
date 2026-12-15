using System.Text.Json.Nodes;
using Fuju.Fluent;

namespace Tcode.Tests;

[TestClass]
public sealed class RuntimeTextTests
{
    [TestMethod]
    public void NoticeCountsSkippedCopiesAndPreservesQuotedSourceText()
    {
        var text = new RuntimeText(new Locale("zh-CN"));
        Assert.AreEqual("worktree 已填充：复制了 12 个文件，跳过了 2 个", text.Notice("worktree_seeded",
            new() { ["copied_files"] = 12, ["skipped"] = new JsonArray("a", "b") }).Message);
        Assert.AreEqual("请先发送一条消息，再重新生成线程标题。", text.Error("title_generation_empty", null));
        Assert.AreEqual("Pi 不支持追加提示 — 消息已加入队列", text.Error("steer_unsupported",
            new JsonObject { ["agent"] = "Pi" }));
        Assert.AreEqual("Laptop %{message}：%{host} failed", text.OnHost("Laptop %{message}", "%{host} failed"));
        Assert.AreEqual("plain CLI output", text.Error("external", JsonValue.Create("plain CLI output")));
    }

    [TestMethod]
    [DataRow("applied", "Merged #7", InfoBarSeverity.Success, true)]
    [DataRow("queued", "#7 joined the merge queue", InfoBarSeverity.Success, true)]
    [DataRow("auto_merge_enabled", "Auto-merge on for #7", InfoBarSeverity.Success, true)]
    [DataRow("rejected", "Not merged: #7 changed", InfoBarSeverity.Error, false)]
    [DataRow("uncertain", "Tcode couldn't confirm whether #7 merged", InfoBarSeverity.Warning, false)]
    [DataRow(null, "Tcode couldn't confirm whether #7 merged", InfoBarSeverity.Warning, false)]
    public void MergingDistinguishesConfirmationFromAQueuedOrUnconfirmedRequest(
        string? outcome, string title, InfoBarSeverity severity, bool applied)
    {
        var text = new RuntimeText(new Locale("en"));
        var response = outcome == null ? null : new JsonObject
        {
            ["type"] = outcome, ["content"] = new JsonObject { ["type"] = "stale_head" }
        };
        Assert.AreEqual((title, severity, applied), text.Merge(new JsonObject { ["number"] = 7 }, response));
    }

    [TestMethod]
    public void WatchAndStackResultsIdentifyTheAffectedPullRequest()
    {
        var text = new RuntimeText(new Locale("en"));
        var fields = new JsonObject
        {
            ["number"] = 41, ["notice"] = new JsonObject
            {
                ["type"] = "update", ["kinds"] = new JsonArray("checks_passed", "new_comments"), ["stopped"] = true
            }
        };
        Assert.AreEqual("#41: checks passed, new comments, stopped watching", text.Watch(fields));
        fields["notice"] = new JsonObject { ["type"] = "merged" };
        Assert.AreEqual("Stopped watching #41: it was merged.", text.Watch(fields));
        fields["target"] = new JsonObject { ["number"] = 41 };
        fields["layers"] = new JsonArray(39, 41);
        fields["result"] = new JsonObject { ["type"] = "applied" };
        Assert.AreEqual(("Merged 2 pull requests through #41", InfoBarSeverity.Success), text.Stack(fields));
        fields["result"] = new JsonObject { ["type"] = "rebase_stopped", ["content"] = new JsonObject { ["failed"] = 39 } };
        Assert.AreEqual(("Stack rebase stopped at #39", InfoBarSeverity.Warning), text.Stack(fields));
    }

    [TestMethod]
    public void UpdateSeparatesManualFailuresFromCompletedInstalls()
    {
        var text = new RuntimeText(new Locale("en"));
        var run = new JsonObject { ["current"] = "claude_code", ["total"] = 3, ["completed"] = 2 };
        Assert.AreEqual("Updating Claude Code… 2/3", text.Update("provider_update_progress", run, out var failure));
        Assert.IsNull(failure);
        run["stopping"] = true;
        Assert.AreEqual("Finishing the Claude Code installation before stopping",
            text.Update("provider_update_progress", run, out failure));
        Assert.AreEqual("Stopped the update queue after 2 of 3", text.Update("provider_update_cancelled", run, out failure));
        run["completed"] = 3;
        run["failed"] = new JsonArray("open_code", "codex");
        Assert.AreEqual("1 updated, 2 failed: OpenCode, Codex", text.Update("provider_update_finished", run, out failure));
        StringAssert.Contains(failure, "OpenCode, Codex");
        var ja = new RuntimeText(new Locale("ja"));
        var target = new JsonObject
        {
            ["type"] = "plugin", ["content"] = new JsonObject { ["plugin"] = "Notebook", ["action"] = "enable" }
        };
        string title = ja.Plugin("plugin_operation_succeeded", target);
        StringAssert.Contains(title, "Notebook");
        Assert.AreNotEqual("Notebook enabled", title);
        Assert.AreNotEqual("Notebook", title);
    }
}
