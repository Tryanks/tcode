using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private const string TemplateUrl = "https://raw.githubusercontent.com/Tryanks/tcode/main/assets/collaborations/templates.json";
    private string CachePath => Path.Combine(host.DataDirectory, "collaboration-templates.json");
    private readonly string briefTemplate = Asset("CollaborationBrief");
    private readonly string reminder = Asset("ReportReminder").TrimEnd();
    private JsonObject templates = Templates(Asset("CollaborationTemplates"));

    private static string Asset(string name)
    {
        using var stream = typeof(SessionModule).Assembly.GetManifestResourceStream("Tcode.Host." + name)
            ?? throw new InvalidDataException($"Missing resource {name}.");
        using var reader = new StreamReader(stream);
        return reader.ReadToEnd();
    }

    private static JsonObject Templates(string text)
    {
        if (JsonNode.Parse(text) is not JsonObject data || Int(data["version"]) != 1 || data["roles"] is not JsonArray roles)
            throw new InvalidDataException("Unsupported collaboration template format.");
        _ = data.Required("lead");
        _ = data.Required("updatedAt");
        foreach (var role in roles)
        {
            if (role is not JsonObject values) throw new InvalidDataException("Invalid role template.");
            _ = values.Required("name");
            _ = values.Required("mandate");
        }
        return data;
    }

    private bool Newer(JsonObject candidate)
        => string.CompareOrdinal(candidate.Required("updatedAt"), templates.Required("updatedAt")) > 0;

    private void LoadTemplates()
    {
        try
        {
            if (!File.Exists(CachePath)) return;
            var saved = Templates(File.ReadAllText(CachePath));
            if (Newer(saved)) templates = saved;
        }
        catch (Exception error) when (error is IOException or JsonException or ProtocolException or UnauthorizedAccessException or InvalidDataException)
        {
            host.Notify("error", Wire.Tag("external", error.Message));
        }
    }

    private void RegisterCollaboration()
    {
        host.Query("collaboration_templates", _ => Wire.Tag("collaboration_templates", templates));
        host.Command("set_active_collaboration", call =>
        {
            var r = Writable(call);
            string id = call.Args.Required("collaboration_id");
            var collaboration = Choice(host.Settings["collaborations"], id)
                ?? throw new ProtocolException("unknown_collaboration", "The collaboration no longer exists.");
            SelectLead(r, collaboration["lead"]!.AsObject());
            r.Meta["collaboration_id"] = id;
            Signal(r);
            return Wire.Unit();
        });
        host.Command("research_model", async call =>
        {
            if (call.Args["model"] is not JsonObject model || call.Args["lead"] is not JsonObject lead)
                throw new ProtocolException("decode_error", "Choose both a lead and a model to research.");
            if (!Flag(Caps(lead.Required("provider"))["mcp_servers"]) || !ControlEnabled())
                throw new ProtocolException("collaboration_needs_control", "The lead needs tcode_control to save this model's guide.");
            var r = await Scratch(call.Peer, call.Cancel);
            SelectLead(r, lead);
            r.Meta["guide_for"] = model.DeepClone();
            Signal(r);
            return Wire.Tag("session_id", r.Id);
        });
        host.Command("refresh_collaboration_templates", async call =>
        {
            try
            {
                using var client = new HttpClient { Timeout = TimeSpan.FromSeconds(30), MaxResponseContentBufferSize = 1024 * 1024 };
                client.DefaultRequestHeaders.UserAgent.ParseAdd("tcode");
                var text = await client.GetStringAsync(TemplateUrl, call.Cancel);
                var fetched = Templates(text);
                if (Newer(fetched))
                {
                    await PrivateFile.WriteAsync(CachePath, text, call.Cancel);
                    templates = fetched;
                    foreach (var r in All().Where(r => r.Meta["collaboration_id"] != null).ToArray()) Signal(r);
                }
                return Wire.Unit();
            }
            catch (Exception error) when (!call.Cancel.IsCancellationRequested &&
                error is HttpRequestException or OperationCanceledException or JsonException or ProtocolException or IOException or InvalidDataException)
            {
                throw new ProtocolException("templates_unfetched", error.Message);
            }
        });
    }

    private bool ControlEnabled() => host.Settings["control"]?["enabled"] == null || Flag(host.Settings["control"]?["enabled"]);

    private void SelectLead(Resident r, JsonObject lead)
        => ChooseModel(r, lead.Required("provider"), lead.Required("model"), (string?)lead["profile_id"], null);

    private JsonObject? Collaboration(SessionState session)
        => (string?)session.Meta["collaboration_id"] is { } id ? Choice(host.Settings["collaborations"], id) : null;

    private static bool SameModel(JsonObject candidate, string provider, string? profile, string? model)
        => provider == (string?)candidate["provider"] && model == (string?)candidate["model"] &&
           (profile ?? ProviderCapabilities.Builtin(provider)) == ((string?)candidate["profile_id"] ?? ProviderCapabilities.Builtin(provider));

    private void CheckCollaborator(SessionState caller, string provider, string? profile, string? model, JsonObject options)
    {
        if (Collaboration(caller) is not { } collaboration) return;
        var member = Rows(collaboration["members"]).FirstOrDefault(m => SameModel(m, provider, profile, model))
            ?? throw Refused($"This thread starts only collaborators listed in {collaboration.Required("name")}.");
        if (member["efforts"] is not JsonArray { Count: > 0 } efforts) return;
        if (options["reasoningEffort"] == null && efforts.Count == 1) options["reasoningEffort"] = efforts[0]?.DeepClone();
        if (options["reasoningEffort"] is not JsonValue effort || !Has(efforts, effort.ToString()))
            throw Refused($"Select a reasoningEffort listed for {model}: {string.Join(", ", efforts.Select(e => e?.ToString()))}.");
    }

    private string? CollaborationBrief(Resident r)
    {
        if (Collaboration(r.State) is not { } collaboration || !ControlEnabled()) return null;
        var descriptions = new List<string>();
        foreach (var member in Rows(collaboration["members"]))
        {
            var kind = member.Required("provider");
            var id = member.Required("model");
            string? profile = (string?)member["profile_id"];
            var name = (string?)Choice(Catalog(kind, profile, null), id)?["display_name"] ?? id;
            var account = ProfileLabel(kind, profile);
            var accountId = profile == null ? "" : $", profile \"{profile}\"";
            var mandate = ((string?)member["mandate"])?.Trim();
            if (string.IsNullOrEmpty(mandate)) mandate = "The user wrote no mandate for it.";
            var guide = Rows(host.Settings["model_guides"]).FirstOrDefault(g => SameModel(g, kind, profile, id));
            if (((string?)guide?["text"])?.Trim() is { Length: > 0 } text) mandate += "\n\nHow to use this model:\n\n" + text;
            var efforts = member["efforts"] as JsonArray ?? [];
            var effort = efforts.Count switch
            {
                0 => "", 1 => $", options {{\"reasoningEffort\": \"{efforts[0]}\"}}",
                _ => ", and options {\"reasoningEffort\": …} set to one of " +
                    string.Join(", ", efforts.Select(e => $"\"{e}\"")) + ", as much as the piece of work calls for"
            };
            descriptions.Add($"### {name}\n\n{name} on {account}. Start with provider \"{ProviderCapabilities.Key(kind)}\"{accountId}, model \"{id}\"{effort}.\n\nMandate: {mandate}");
        }
        var lead = ((string?)collaboration["lead_mandate"])?.Trim();
        if (string.IsNullOrEmpty(lead)) lead = templates.Required("lead").Trim();
        return briefTemplate.Replace("{name}", collaboration.Required("name")).Replace("{lead_mandate}", lead)
            .Replace("{members}", descriptions.Count == 0 ? "The collaboration names no collaborator yet." : string.Join("\n\n", descriptions));
    }
}
