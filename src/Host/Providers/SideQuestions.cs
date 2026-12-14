using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

// A side answer belongs to the requesting client. It is never a turn event.
internal sealed record SideAnswer(string? Text, string? Instructions = null)
{
    internal JsonObject Response()
    {
        var result = new JsonObject { ["text"] = string.IsNullOrWhiteSpace(Text) ? null : Text };
        if (Instructions != null) result["instructions"] = Instructions;
        return Wire.Tag("side_answer", result);
    }
}

internal interface ISideQuestions
{
    Task<SideAnswer> AskAsync(string question, CancellationToken cancel);
}

internal sealed partial class ClaudeSession : ISideQuestions
{
    public async Task<SideAnswer> AskAsync(string question, CancellationToken cancel)
    {
        var answer = await ControlAsync("side_question", new() { ["question"] = question }, cancel);
        return new(answer.Text("response"));
    }
}

internal sealed partial class CodexSession : ISideQuestions
{
    public async Task<SideAnswer> AskAsync(string question, CancellationToken cancel)
    {
        // A restored session might have no in-memory active turn ID. Sample the
        // latest native turn and have the server reject a stale selection.
        var request = Thread;
        request["limit"] = 1;
        request["sortDirection"] = "desc";
        request["itemsView"] = "notLoaded";
        var latest = await Pipe.RequestAsync("thread/turns/list", request, cancel);
        if (latest["data"] is not JsonArray { Count: > 0 } turns || turns[0].Text("id") is not { Length: > 0 } turn)
            throw new IOException("Codex has no turn to ask about yet.");
        var args = Thread;
        args["expectedTurnId"] = turn;
        args["allowInProgressTurn"] = true;
        args["prompt"] = question;
        return new((await Pipe.RequestAsync("thread/sample", args, cancel)).Text("text"));
    }
}

internal sealed partial class GrokSession : ISideQuestions
{
    public async Task<SideAnswer> AskAsync(string question, CancellationToken cancel)
    {
        var answer = await Pipe.RequestAsync("_x.ai/btw", new JsonObject
        {
            ["sessionId"] = NativeId, ["question"] = question
        }, cancel);
        return new(answer.Object("result").Text("answer"));
    }
}

internal sealed partial class OpenCodeSession : ISideQuestions
{
    internal const string SideInstructions = "The user is asking a quick side question about the conversation so far. Answer directly and concisely in markdown from what you already know. Do not call any tools and do not take any actions.";

    public async Task<SideAnswer> AskAsync(string question, CancellationToken cancel)
    {
        var answer = await server.PostAsync(Route("generate"), new JsonObject
        {
            ["prompt"] = $"{SideInstructions}\n\n---\n{question}"
        }, cancel);
        return new(answer.Object("data").Text("text"), SideInstructions);
    }
}
