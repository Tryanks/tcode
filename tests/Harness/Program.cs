using System.Net;
using System.Text.Json;
using System.Text.Json.Nodes;

if (Environment.GetEnvironmentVariable("TCODE_FIXTURE_PREFIX") is { Length: > 0 } prefix)
{
    Environment.ExitCode = await PackageUpdate.RunAsync(prefix, args);
    return;
}
if (Environment.GetEnvironmentVariable("TCODE_FIXTURE_CLAUDE") == "yes" &&
    Environment.GetEnvironmentVariable("CLAUDE_CONFIG_DIR") is { Length: > 0 } accountHome)
{
    Environment.ExitCode = await ClaudeAccount.RunAsync(args, accountHome);
    return;
}
if (args is ["--test-windows"] && OperatingSystem.IsWindows()) { TestWindows.Run(); return; }
if (args is ["--ios-screen", var simulator, var trace]) { await IosScreen.Check(simulator, trace); return; }
if (args is ["--android-wake", var activity]) { await AndroidWake.Check(activity, 10); return; }
if (args is ["--android-pair", var launcher, var desktop]) { await AndroidWake.Check(launcher, 5, desktop); return; }
if (args is ["--android-display"]) { await AndroidWake.Check(null, 0); return; }
if (args is ["--long-profile", var longProfile]) { PreviousProfile.Create(longProfile, longThread: true); return; }
if (args is ["--previous-profile", var profile]) { PreviousProfile.Create(profile); return; }
if (args is ["--restore-location", var preferences]) { PreviousProfile.RestoreLocation(preferences); return; }
if (args is ["--mode", "rpc", ..]) { await PiRpc.RunAsync(); return; }
if (args is ["install", var package, "-l", "--approve"])
{
    File.WriteAllText("project-package", package);
    return;
}
if (args is ["list", "--approve"])
{
    var location = Path.GetFileName(Environment.CurrentDirectory);
    Console.WriteLine($"Project packages:\n  npm:{location}");
    if (File.Exists("project-package")) Console.WriteLine("  " + File.ReadAllText("project-package"));
    return;
}
if (args is ["--acp-forms"]) { await AcpForms.RunAsync(); return; }
if (args is ["--acp-route", var route]) { await AcpRoute.RunAsync(route); return; }
if (args is ["--editor-streams"])
{
    var diagnostics = new byte[1_048_593];
    Array.Fill(diagnostics, (byte)'!');
    await Task.WhenAll(Console.OpenStandardError().WriteAsync(diagnostics).AsTask(),
        Console.OpenStandardOutput().WriteAsync(new byte[1_048_607]).AsTask());
    Environment.ExitCode = 7;
    return;
}

if (args.Contains("--version")) { Console.WriteLine("99.0.0"); return; }
if (args is ["debug", "paths", "config"]) { Console.WriteLine(Environment.CurrentDirectory); return; }
if (args is ["debug", "config", "--standalone"])
{
    Write(new[] { new { type = "document", path = Path.GetFullPath("opencode.json"), info = new { plugins = new[] { "rail" } } } });
    return;
}
if (args is ["--server", var url, "plugin", var verb, ..])
{
    var endpoint = new Uri(url);
    if (!endpoint.IsLoopback || string.IsNullOrEmpty(Environment.GetEnvironmentVariable("OPENCODE_PASSWORD")))
        throw new InvalidOperationException("Expected a private plugin server.");
    using var client = new HttpClient(new HttpClientHandler { UseProxy = false }) { BaseAddress = endpoint };
    using var response = await client.GetAsync("/api/plugin");
    response.EnsureSuccessStatusCode();
    Console.WriteLine(verb switch
    {
        "list" => "ID    VERSION  SOURCE\nrail  1.2.0    rail\n-     1.1.0    rail-ui",
        "check" => "Server\n  rail 1.2.0 (current)\nTUI\n  rail-ui 1.1.0 (update available)",
        "update" when args is [.., "rail-ui"] => "Updated TUI plugin",
        _ => throw new ArgumentException("Unknown plugin operation.")
    });
    return;
}
if (args is ["plugin", "marketplace", "list", "--json"])
{
    Console.WriteLine("""[{"name":"field-notes","kind":"local","source":{"path":"."}}]""");
    return;
}
if (args is ["plugin", "list", "--json", "--available"])
{
    if (Environment.GetEnvironmentVariable("GROK_HOME") is { } home)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        while (File.Exists(Path.Join(home, "hold-listing"))) await Task.Delay(10, timeout.Token);
    }
    Console.WriteLine("""[{"status":"available","name":"digest","marketplace":"field-notes","version":"1.0"}]""");
    return;
}
if (args is ["plugin", "install", "digest@field-notes"])
{
    Console.Error.WriteLine("Installation requires confirmation. To proceed, re-run with --trust:\n  grok plugin install digest@field-notes --trust");
    Environment.ExitCode = 1;
    return;
}
if (args.FirstOrDefault() == "serve") { await Serve(); return; }

JsonObject? held = null;
JsonNode? planPrompt = null;
int turn = 0;
while (await Console.In.ReadLineAsync() is { } line)
{
    var input = JsonNode.Parse(line)!.AsObject();
    if (input["id"]?.ToString() == "rail-plan" && input["result"] is { } review)
    {
        File.WriteAllText("review.json", review.ToJsonString());
        Write(new { jsonrpc = "2.0", id = planPrompt, result = new { stopReason = "end_turn" } });
        planPrompt = null;
        continue;
    }
    if (input["id"]?.ToString() == "train-options" && input["result"] is { } booking)
    {
        File.WriteAllText("booking.json", booking.ToJsonString());
        Write(new { method = "turn/completed", @params = new { turn = new { id = $"turn{turn}", status = "completed" } } });
        continue;
    }
    if (input["id"]?.ToString() == "shared-input" && input["result"]?["answers"]?["format"]?["answers"]?[0] is { } answer)
    {
        File.WriteAllText("format.txt", answer.ToString());
        AskForApproval(turn);
        continue;
    }
    if ((string?)input["type"] == "user")
    {
        if (args.Contains("--deferred-steer") || args.Contains("--older-steer"))
        {
            bool current = args.Contains("--deferred-steer");
            if (input["uuid"] == null)
            {
                if (current) Write(new { type = "system", subtype = "status", status = "requesting" });
                Write(new { type = "user", uuid = "initial" });
                continue;
            }
            Write(new { type = "result", subtype = "success", result = "First" });
            if (current)
            {
                Write(new { type = "user", uuid = input["uuid"] });
                Write(new { type = "system", subtype = "status", status = "requesting" });
            }
            Write(new { type = "assistant", message = new { id = "follow", content = new[] { new { type = "text", text = "Updated" } } } });
            Write(new { type = "result", subtype = "success", result = "Updated" });
            continue;
        }
        Write(new { type = "control_request", request_id = "outline", request = new
        {
            subtype = "can_use_tool", tool_name = "ExitPlanMode", tool_use_id = "write",
            input = new { plan = "Add a table of contents" }
        } });
        continue;
    }
    if ((string?)input["type"] == "control_response" && (string?)input["response"]?["request_id"] == "outline")
    {
        File.AppendAllText("approval.log", (string?)input["response"]?["response"]?["behavior"] + "\n");
        Write(new { type = "result", subtype = "success", is_error = false, result = "Done" });
        continue;
    }
    if (input["id"]?.ToString() == "shared-approval" && input["result"] is { } decision)
    {
        File.AppendAllText("approval.log", (string?)decision["decision"] + "\n");
        Write(new { method = "turn/completed", @params = new { turn = new { id = $"turn{turn}", status = "completed" } } });
        continue;
    }
    bool claude = (string?)input["type"] == "control_request";
    var id = input[claude ? "request_id" : "id"];
    if (id == null) continue;
    var fields = input[claude ? "request" : "params"];
    string? method = claude ? (string?)fields?["subtype"] : (string?)input["method"];
    if (method == "session/prompt" && (string?)fields?["prompt"]?[0]?["text"] is "Review trip")
    {
        planPrompt = id;
        var plan = File.ReadAllText("plan.md");
        Write(new { jsonrpc = "2.0", method = "_x.ai/exit_plan_mode", id = "rail-plan",
            @params = new { sessionId = "native", toolCallId = "plan", planContent = plan } });
        continue;
    }
    if (method == "_x.ai/interject" && (string?)fields?["sessionId"] == "native")
        File.AppendAllText("interjections.log", fields["text"] + "\n");
    string? question = method switch
    {
        "thread/sample" when (string?)fields?["threadId"] == "native" &&
            (string?)fields?["expectedTurnId"] == "latest" && (bool?)fields?["allowInProgressTurn"] == true
            => (string?)fields?["prompt"],
        "side_question" => (string?)fields?["question"],
        "_x.ai/btw" when (string?)fields?["sessionId"] == "native" => (string?)fields?["question"],
        _ => null
    };
    string? text = question == "empty" ? "  " : question == null ? null : $"Answered **{question}**";
    object response = method switch
    {
        "thread/start" or "thread/resume" => new
        {
            thread = new { id = "native", historyMode = "paginated" }, model = "local",
            sandbox = new { type = "workspaceWrite" }, approvalPolicy = "on-request",
            approvalsReviewer = (string?)fields?["approvalsReviewer"] ?? "user"
        },
        "turn/start" => new { turn = new { id = $"turn{++turn}" } },
        "thread/turns/list" when (string?)fields?["threadId"] == "native" && (int?)fields?["limit"] == 1 &&
            (string?)fields?["itemsView"] == "notLoaded" && (string?)fields?["sortDirection"] == "desc"
            => new { data = new[] { new { id = "latest" } } },
        "session/new" or "session/resume" => new { sessionId = "native" },
        "initialize" => new { protocolVersion = 1, agentCapabilities = new { } },
        "thread/sample" => new { text },
        "_x.ai/btw" => new { result = new { answer = text } },
        "side_question" => new { response = text },
        _ => new { data = Array.Empty<string>() }
    };
    if (method == "turn/start") File.WriteAllText("turn.started", "");
    if (question == "stop") return;
    bool reject = question == "reject";
    JsonObject reply;
    if (claude)
    {
        if (question != null)
            Write(new { type = "system", subtype = "control_request_progress", request_id = id, status = "started" });
        reply = new()
        {
            ["type"] = "control_response",
            ["response"] = new JsonObject
            {
                ["subtype"] = reject ? "error" : "success", ["request_id"] = id.DeepClone(),
                ["response"] = JsonSerializer.SerializeToNode(response), ["error"] = reject ? "Question declined" : null
            }
        };
    }
    else
    {
        reply = new() { ["id"] = id.DeepClone(), ["jsonrpc"] = "2.0" };
        if (reject) reply["error"] = new JsonObject { ["message"] = "Question declined", ["code"] = -32000 };
        else reply["result"] = JsonSerializer.SerializeToNode(response);
    }
    if (question == "first")
    {
        held = reply;
        await File.WriteAllTextAsync("question.pending", "");
        continue;
    }
    Write(reply);
    if (method == "turn/start" && fields?["input"]?[0]?["text"] is { } message)
    {
        var task = message.ToString().Split('\n', 2)[0];
        if (task is "Hold open" or "Check the notebook") File.AppendAllText("turns.log", task + "\n");
        if (task == "Check the notebook") AskForApproval(turn);
        if (task == "Choose a train")
            Write(new { id = "train-options", method = "mcpServer/elicitation/request", @params = new
            {
                threadId = "native", turnId = $"turn{turn}", serverName = "Trips", mode = "form",
                message = "Book train", requestedSchema = JsonNode.Parse("""
                {"type":"object","required":["seat","count"],"properties":{
                    "seat":{"type":"string","oneOf":[{"const":"W","title":"Window","description":"By the window"},{"const":"A","title":"Aisle"}]},
                    "count":{"type":"integer","description":"How many passengers?"}}}
                """)
            } });
        if (task == "Ask about the notebook")
        {
            Write(new { method = "item/completed", @params = new { threadId = "native", turnId = $"turn{turn}",
                item = new { id = "outline", type = "commandExecution", command = "cat notes",
                    aggregatedOutput = "Title\nNotebook entries\n", status = "completed", exitCode = 0 } } });
            Write(new { id = "shared-input", method = "item/tool/requestUserInput", @params = new
            {
                threadId = "native", turnId = $"turn{turn}", itemId = "format-question",
                questions = new[] { new { id = "format", header = "Outline", question = "Which format?" } }
            } });
        }
    }
    if (method == "turn/steer")
        Write(new { method = "item/started", @params = new { threadId = "native",
            item = new { id = Guid.NewGuid().ToString(), type = "userMessage", content = fields!["input"] } } });
    if (method == "turn/interrupt")
        Write(new { method = "turn/completed", @params = new { turn = new { id = $"turn{turn}", status = "interrupted" } } });
    if (question == "second" && held != null) { Write(held); held = null; }
}

static void AskForApproval(int turn) =>
    Write(new { id = "shared-approval", method = "item/commandExecution/requestApproval",
        @params = new { threadId = "native", turnId = $"turn{turn}", itemId = "tool", command = "echo notes" } });

static void Write(object node)
{
    Console.WriteLine(JsonSerializer.Serialize(node));
    Console.Out.Flush();
}

static async Task Serve()
{
    var builder = WebApplication.CreateSlimBuilder();
    builder.Logging.ClearProviders();
    builder.WebHost.ConfigureKestrel(options => options.Listen(IPAddress.Loopback, 0));
    await using var app = builder.Build();
    var second = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
    app.MapGet("/api/event", async context =>
    {
        context.Response.ContentType = "text/event-stream";
        await context.Response.WriteAsync("data: {\"type\":\"server.connected\"}\n\n");
        await context.Response.Body.FlushAsync();
        await Task.Delay(Timeout.Infinite, context.RequestAborted);
    });
    app.MapGet("/api/plugin", () => new { data = new[] { new { id = "test" } } });
    app.MapGet("/api/model/default", () => new { data = new { id = "small", providerID = "test" } });
    app.MapPost("/api/session", () => new { data = new { id = "native" } });
    app.MapPost("/api/session/native/generate", async (HttpContext context) =>
    {
        var body = await context.Request.ReadFromJsonAsync<JsonObject>();
        var prompt = (string?)body?["prompt"] ?? "";
        var parts = prompt.Split("\n\n---\n", 2);
        if (parts.Length != 2 || !parts[0].EndsWith("Do not call any tools and do not take any actions.", StringComparison.Ordinal))
            return Results.BadRequest();
        string question = parts[1];
        if (question == "first")
        {
            await File.WriteAllTextAsync("question.pending", "");
            await second.Task.WaitAsync(context.RequestAborted);
        }
        if (question == "second") second.TrySetResult();
        if (question == "reject") return Results.BadRequest(new { message = "Question declined" });
        return Results.Ok(new { data = new { text = question == "empty" ? "" : $"Answered **{question}**" } });
    });
    app.MapFallback("/api/{**route}", () => Results.Ok(new { data = Array.Empty<string>() }));
    await app.StartAsync();
    Write(new { url = app.Urls.Single() });
    await app.WaitForShutdownAsync();
}
