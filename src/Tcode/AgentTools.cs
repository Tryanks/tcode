using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Task<bool> OpenAgentTools()
    {
        string session = SessionId;
        return SettingsDialog(L("pull_requests.agent_sees"), close => Dynamic(() =>
        {
            _ = Revision;
            var injected = SessionId == session ? SessionStatus?["injected_tools"] : null;
            return injected == null ? Spacer() : ScrollView(AgentToolsBody(injected)).MaxHeight(456);
        }), compactSheet: true);
    }

    private Node AgentToolsBody(JsonNode injected)
    {
        Node Caption(string label) => Text(label).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap();
        var body = Column(Caption(L("pull_requests.agent_tools"))).AlignItems(Align.Stretch).Gap(8);
        var tools = ToolItems(injected["tools"]).OfType<JsonArray>().Where(tool => tool.Count == 2).ToArray();
        void AddTool(JsonArray tool) => body.Add(Column(
            Text(tool[0]?.ToString() ?? "").Font(Design.Mono).FontSize(12).LineHeight(16).Wrap(),
            Caption(tool[1]?.ToString() ?? "")).AlignItems(Align.Stretch).Gap(2));

        var servers = ToolItems(injected["servers"]).ToArray();
        if (servers.All(server => (int?)server["tools"] >= 0) && servers.Sum(server => (long?)server["tools"] ?? 0) == tools.Length)
        {
            int index = 0;
            foreach (var server in servers)
            {
                body.Add(Column(Caption(L("pull_requests.agent_tools_server").Replace("%{name}", ToolString(server, "name")))).Padding(0, 4, 0, 0));
                for (int count = (int)server["tools"]!; count > 0; count--) AddTool(tools[index++]);
            }
        }
        else foreach (var tool in tools) AddTool(tool);

        if (!ToolBool(injected, "attached")) body.Add(Caption(L("pull_requests.agent_not_attached")));
        var instructions = ToolItems(injected["instructions"]).ToArray();
        if (instructions.Length > 0) body.Add(Caption(L("pull_requests.agent_instructions")));
        foreach (var instruction in instructions)
        {
            var text = Text(ToolString(instruction, "text")).FontSize(Design.Compact ? 16 : 14)
                .LineHeight(Design.Compact ? 24 : 20).Color(Design.Muted).Wrap().Selectable();
            var card = Column(ScrollView(text).MaxHeight(320)).AlignItems(Align.Stretch)
                .Padding(12, 8).CornerRadius(10).Background(Design.MutedSurface);
            body.Add(Column(Caption(InstructionChannel(instruction["channel"])), card).Gap(2).AlignItems(Align.Stretch));
        }
        return body;
    }

    private string InstructionChannel(JsonNode? value)
    {
        if (value is not JsonObject channel) return L("pull_requests.channel_developer_instructions");
        if (channel["mcp_server"] is JsonNode server)
            return L("pull_requests.channel_mcp_server").Replace("%{name}", server.ToString());
        bool collaboration = channel.ContainsKey("collaboration");
        var delivery = (string?)channel[collaboration ? "collaboration" : "linking"];
        var suffix = delivery switch
        {
            "session_append" => "channel_system",
            "developer_context" => "channel_developer_context",
            _ => "channel_per_turn_block",
        };
        return L((collaboration ? "collaborations." : "pull_requests.") + suffix);
    }
}
