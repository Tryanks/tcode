using System.Text.Json.Nodes;
using Tcode.Host;
using Tcode.Host.Providers;

if (args.Length is not (3 or 5) || !Directory.Exists(args[2]) ||
    ProviderCapabilities.Native.FirstOrDefault(p => p == args[0] || ProviderCapabilities.Key(p) == args[0]) is not { } provider)
    return Usage();

int Usage()
{
    Console.Error.WriteLine("Usage: probe PROVIDER PROMPT DIRECTORY [--image FILE | --interrupt-after SECONDS | --steer MESSAGE]");
    Console.Error.WriteLine("Providers: " + string.Join(", ", ProviderCapabilities.Native));
    return 2;
}

using var deadline = new CancellationTokenSource(TimeSpan.FromMinutes(5));
Console.CancelKeyPress += (_, e) => { e.Cancel = true; deadline.Cancel(); };
var cancel = deadline.Token;
var profile = Directory.CreateTempSubdirectory("tcode-probe-");
try
{
    var attachments = new JsonArray();
    int delay = 0;
    string? steer = null;
    switch (args)
    {
        case [_, _, _]: break;
        case [_, _, _, "--image", var image]:
            var path = Path.GetFullPath(image);
            var bytes = await File.ReadAllBytesAsync(path, cancel);
            var file = SessionModule.EncodeAttachment(path, bytes);
            if (!((string)file["media_type"]!).StartsWith("image/", StringComparison.Ordinal)) return Usage();
            attachments.Add(file);
            break;
        case [_, _, _, "--interrupt-after", var seconds] when int.TryParse(seconds, out delay) && delay is > 0 and < 300:
            break;
        case [_, _, _, "--steer", { Length: > 0 } message]:
            steer = message;
            break;
        default: return Usage();
    }

    await using var host = new HostRuntime(profile.FullName).Register(new ProviderModule());
    await host.StartAsync();
    var started = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    var finished = new TaskCompletionSource<int>(TaskCreationOptions.RunContinuationsAsynchronously);
    bool steered = false;
    void Receive(AgentEvent entry)
    {
        Console.WriteLine(entry.ToJson().ToJsonString());
        switch (entry.Kind)
        {
            case AgentKind.TurnStarted:
                started.TrySetResult();
                break;
            case AgentKind.SteerAccepted:
                steered = true;
                break;
            case AgentKind.TurnCompleted:
                var expected = delay == 0 ? "completed" : "interrupted";
                finished.TrySetResult((string?)entry.Fields["status"] == expected && (steer == null || steered) ? 0 : 1);
                break;
            case AgentKind.ApprovalRequested or AgentKind.UserInputRequested:
                Console.Error.WriteLine("This turn needs a human response. Run it in Tcode to continue.");
                finished.TrySetResult(1);
                break;
            case AgentKind.ProviderStartFailed or AgentKind.Error or AgentKind.SessionClosed or AgentKind.SteerRejected:
                finished.TrySetResult(1);
                break;
        }
    }

    var launch = new ProviderLaunch(Guid.NewGuid().ToString("N"), provider, Path.GetFullPath(args[2]));
    var session = await host.Providers!.StartAsync(launch, Receive, cancel);
    Task Send(SessionVerb kind, JsonObject fields) =>
        host.OnHostAsync(() => session.SendAsync(new(kind, fields), cancel));
    await Send(SessionVerb.SendTurn, new() { ["text"] = args[1], ["delivery_id"] = "probe", ["attachments"] = attachments });
    if (steer != null || delay != 0)
    {
        await Task.WhenAny(started.Task, finished.Task).WaitAsync(cancel);
        if (!finished.Task.IsCompleted)
            await Task.WhenAny(finished.Task, Task.Delay(TimeSpan.FromSeconds(delay), cancel));
        if (finished.Task.IsCompleted)
        {
            Console.Error.WriteLine("The turn ended before the requested action.");
            return 1;
        }
        if (steer != null)
            await Send(SessionVerb.Steer, new() { ["request_id"] = "probe-steer", ["text"] = steer, ["attachments"] = new JsonArray() });
        else await Send(SessionVerb.Interrupt, new());
    }
    return await finished.Task.WaitAsync(cancel);
}
catch (OperationCanceledException) when (cancel.IsCancellationRequested)
{
    Console.Error.WriteLine("Probe cancelled or timed out.");
    return 1;
}
catch (Exception error)
{
    Console.Error.WriteLine(error.Message);
    return 1;
}
finally { profile.Delete(true); }
