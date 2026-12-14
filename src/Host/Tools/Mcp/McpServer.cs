using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed record McpServer(string Name, string Path, string Instructions, IReadOnlyList<McpTool> Tools)
{
    public const string PullRequests = "tcode_pull_requests", Preview = "tcode_preview", ComputerUse = "tcode_computer_use",
        Control = "tcode_control", Visualize = "tcode_visualize";

    public bool Allowed(HostRuntime host, SessionState session)
    {
        var peer = host.CallerPeer(session);
        bool Space(string operation) => peer.SpaceId is null || Flag(peer.Policy?[operation]);
        return Name switch
        {
            Preview => Flag(host.Settings["browser"]?["enabled"], true) && Space("preview"),
            ComputerUse => Flag(host.Settings["computer_use"]?["enabled"]) && Space("computer_use"),
            PullRequests => Space("git_remote"),
            Visualize => Flag(host.Settings["visualize"]?["enabled"], true),
            Control => Flag(host.Settings["control"]?["enabled"], true),
            _ => false
        };
    }
}

internal sealed record McpOffer(string Provider, JsonObject Capabilities, string Linking,
    IReadOnlyList<McpServer> Servers)
{
    private static readonly (string Kind, string Name, string Cli)[] Forges =
    [
        ("github", "GitHub", "gh, gh stack"), ("forgejo", "Forgejo", "tea"), ("gitea", "Gitea", "tea"),
        ("gitlab", "GitLab", "glab"), ("bitbucket", "Bitbucket", ""), ("azure", "Azure DevOps", "az repos")
    ];

    private static string LinkingInstructions(string clis) =>
        "<pull_request_linking>\n" +
        "When the tcode_pull_requests MCP server exposes link_pull_request, use it to register every pull request " +
        "you create or work on for this thread. Call link_pull_request with the full PR URL immediately after " +
        "creating a PR or starting work on an existing PR. For a stack, link every layer, not just the current " +
        $"branch or top PR. This applies to {clis}, other CLIs and host APIs: they do not register PRs with this " +
        "thread. Linking an already-linked PR is safe. Before finishing PR work, call list_thread_pull_requests " +
        "and link anything missing. Do not link unrelated PRs mentioned only as background. If linking fails, " +
        "report that failure instead of claiming the PR is linked.\n" +
        "When asked to monitor, watch, or babysit a PR and watch_pull_request is available, call it and end your " +
        "turn: Tcode wakes you when checks finish, someone else comments, or the branch conflicts, so do not " +
        "poll or run your own watcher. Tcode also wakes you once when the pull request merges or closes, then " +
        "the watch ends. A wake is news, not a merge decision: check readiness yourself before merging. When you " +
        "hand the work back to the user, call unwatch_pull_request first.\n" +
        "For dependent changes, GitHub native stacks preserve the full bottom-to-top topology and merge scope; " +
        "see https://docs.github.com/en/pull-requests/collaborating-with-pull-requests/working-with-stacked-pull-requests ." +
        "\n</pull_request_linking>\n\n";

    private static McpServer Control(HostRuntime host, SessionState session)
    {
        var child = HasLead(session.Meta);
        var machines = Flag(host.Settings["control"]?["machines"], true) && host.Remote?.HasMachineLink == true;
        var instructions = McpControl.Instructions +
            " Pass \"self\" as the thread id wherever a tool asks about your own thread; get_thread on it answers with its id.";
        if (machines) instructions += " " + McpControl.MachineInstructions;
        if (child) instructions += " " + McpControl.ChildInstructions;
        var tools = McpControl.Tools.Where(tool => tool.Name switch
        {
            "report_result" => child,
            "set_model_guide" => session.Meta["guide_for"] is not null,
            "list_machines" or "start_thread_on_machine" => machines,
            _ => true
        }).Select(tool => machines ? tool.WithMachine() : tool).ToArray();
        return new(McpServer.Control, "/control", instructions, tools);
    }

    public static McpOffer For(HostRuntime host, SessionState session)
    {
        var settings = host.Settings;
        var provider = session.Meta.Required("provider");
        var capabilities = ProviderCapabilities.For(provider);
        var servers = new List<McpServer>();
        if (!Flag(capabilities["mcp_servers"])) return new(provider, capabilities, "", servers);
        var kinds = (settings["source_control"]?["hosts"] as JsonObject)?
            .Select(host => Text(host.Value?["kind"])).ToHashSet();
        var forges = Forges.Where(f => f.Kind == "github" || kinds?.Contains(f.Kind) == true).ToArray();
        var names = string.Join(" or ", forges.Select(f => f.Name));
        var clis = string.Join(", ", forges.Select(f => f.Cli).Where(cli => cli.Length > 0).Distinct());
        servers.Add(new(McpServer.PullRequests, "/pull-requests", McpPullRequests.Instructions,
            McpPullRequests.Tools.Select(t => t with { Description = t.Description.Replace("{hosts}", names) }).ToArray()));
        if (Flag(settings["browser"]?["enabled"], true))
            servers.Add(new(McpServer.Preview, "/preview", McpPreview.Instructions, McpPreview.Tools));
        if (Flag(settings["computer_use"]?["enabled"]) && !Flag(capabilities["native_computer_use"]))
            servers.Add(new(McpServer.ComputerUse, "/computer-use", McpComputerUse.Instructions, McpComputerUse.Tools));
        if (Flag(settings["control"]?["enabled"], true)) servers.Add(Control(host, session));
        if (Flag(settings["visualize"]?["enabled"], true))
            servers.Add(new(McpServer.Visualize, "/visualize", McpVisualize.Instructions, McpVisualize.Tools));
        return new(provider, capabilities, LinkingInstructions(clis), servers);
    }

    private IEnumerable<McpServer> InstructionOrder => Servers.OrderBy(s => s.Name == McpServer.Control);

    public string? Instructions(string? collaboration)
    {
        var text = new StringBuilder(Linking);
        text.Append(collaboration);
        if (Servers.Count > 0 && !Flag(Capabilities["mcp_server_instructions"]))
        {
            text.Append("<mcp_server_instructions>\n");
            foreach (var server in InstructionOrder)
                text.Append("## ").Append(server.Name).Append('\n').Append(server.Instructions).Append("\n\n");
            text.Append("</mcp_server_instructions>\n");
        }
        return text.Length > 0 ? text.ToString() : null;
    }

    public JsonObject? Disclosure(bool attached, string? collaboration, bool launched)
    {
        if (Servers.Count == 0) return null;
        var instructions = new JsonArray();
        void Add(JsonNode channel, string text) =>
            instructions.Add(new JsonObject { ["channel"] = channel, ["text"] = text });
        var channel = Text(Capabilities["instruction_channel"]) ?? "none";
        if (attached && channel != "none" && Linking.Length > 0)
            Add(new JsonObject { ["linking"] = channel }, Linking);
        if (attached && collaboration is not null)
            Add(new JsonObject { ["collaboration"] = channel }, collaboration);
        if (Provider == "codex" && Servers.Any(s => s.Name == McpServer.Preview))
            Add("developer_instructions", ProviderCapabilities.PreviewBrowserInstructions);
        if (attached && launched)
            foreach (var server in InstructionOrder)
                Add(new JsonObject { ["mcp_server"] = server.Name }, server.Instructions);
        return new()
        {
            ["tools"] = List(Servers.SelectMany(s => s.Tools).Select(t => new JsonArray(t.Name, t.Description))),
            ["servers"] = List(Servers.Select(s => new JsonObject { ["name"] = s.Name, ["tools"] = s.Tools.Count })),
            ["attached"] = attached,
            ["instructions"] = instructions
        };
    }
}
