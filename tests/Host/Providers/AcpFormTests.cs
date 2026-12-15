using System.Text.Json.Nodes;
using System.Threading.Channels;
using Tcode.Host.Providers;

namespace Tcode.Host.Tests.Providers;

[TestClass]
public sealed class AcpFormTests
{
    [TestMethod]
    public void RequiredFieldsKeepTheirTypesBoundsAndVisibleDefaults()
    {
        var form = ProviderForm.ForAcp(SessionFixture.Data("""
            {"mode":"form","requestedSchema":{"type":"object","required":["code","price","date","stops"],"properties":{
                "code":{"type":"string","pattern":"^🚉[A-Z]+$","minLength":3,"maxLength":3},
                "price":{"type":"number","minimum":0,"maximum":20.5},
                "date":{"type":"string","format":"date"},
                "stops":{"type":"array","items":{"anyOf":[{"const":"A","title":"Amsterdam","description":"Central"},
                    {"const":"B","title":"Berlin"}]},"minItems":1,"maxItems":1,"default":["A"]},
                "window":{"type":"boolean","default":false}}}}
            """), "Travel");
        Assert.AreEqual("Amsterdam", form.Questions[3]!["selected"]![0]!.ToString());
        Assert.AreEqual("Central", form.Questions[3]!["options"]![0].Text("description"));
        Assert.AreEqual("No", form.Questions[4].Text("prefill"));
        var invalid = Assert.ThrowsExactly<ProtocolException>(() => form.Answer(SessionFixture.Data("""
            {"code":"🚉ABZ","price":"20.51","date":"2026-02-29","stops":["Amsterdam","Berlin"]}
            """)));
        foreach (string key in new[] { "code", "price", "date", "stops" }) Assert.Contains("Travel: " + key, invalid.Message);
        var valid = SessionFixture.Data("""{"code":"🚉AB","price":"20.5","date":"2028-02-29","stops":["Berlin"],"window":"No"}""");
        Assert.IsTrue(JsonNode.DeepEquals(form.Answer(valid)["content"], SessionFixture.Data("""
            {"code":"🚉AB","price":20.5,"date":"2028-02-29","stops":["B"],"window":false}
            """)));
        valid["code"] = "ABC";
        Assert.ThrowsExactly<ProtocolException>(() => form.Answer(valid));
    }

    [TestMethod]
    public void UnsupportedFieldsDoNotTurnIntoAnUnrestrictedTextQuestion()
    {
        foreach (string field in new[] { """{"type":"object"}""", """{"type":"string","oneOf":[]}""",
            """{"type":"string","pattern":"("}""", """{"type":"array","items":{"type":"integer"}}""" })
        {
            var args = SessionFixture.Data("""{"mode":"form","requestedSchema":{"properties":{"name":{"type":"string"}}}}""");
            args["requestedSchema"]!["properties"]!["unsupported"] = JsonNode.Parse(field);
            Assert.ThrowsExactly<NotSupportedException>(() => ProviderForm.ForAcp(args, "Travel"));
        }
    }

    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public async Task FormScopeWithdrawalAndTypedReplyRoundTrip(bool decline)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(20));
        var cancel = timeout.Token;
        await using var f = new SessionFixture();
        f.Host.Register(new ProviderModule(startChecks: false));
        await f.Host.StartAsync();
        await f.Command("add_custom_acp_agent", new JsonObject
        {
            ["name"] = "Travel", ["args"] = new JsonArray("--acp-forms"),
            ["command"] = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""))
        });
        var events = Channel.CreateUnbounded<AgentEvent>();
        await using var run = await f.Host.Providers!.StartAsync(new ProviderLaunch("trip", "acp", f.Project,
            AcpAgentId: "custom:travel"), e => events.Writer.TryWrite(e), cancel);
        JsonNode Read(string name) => JsonNode.Parse(File.ReadAllText(Path.Combine(f.Project, name + ".json")))!;
        Assert.IsInstanceOfType<JsonObject>(Read("capabilities")["elicitation"]?["form"]);
        Assert.IsNull(Read("capabilities")["elicitation"]?["url"]);
        await run.SendAsync(new(SessionVerb.SendTurn, new() { ["text"] = "Book rail", ["delivery_id"] = "book" }), cancel);
        async Task<JsonObject> Next(AgentKind kind)
        {
            while (true)
            {
                var next = await events.Reader.ReadAsync(cancel);
                if (next.Kind == kind) return next.Fields;
                if (next.Kind is AgentKind.UserInputRequested or AgentKind.TurnCompleted)
                    Assert.Fail(next.Kind + " " + next.Fields);
            }
        }
        var withdrawn = await Next(AgentKind.UserInputRequested);
        Assert.AreEqual(withdrawn.Text("request_id"), (await Next(AgentKind.UserInputResolved)).Text("request_id"));
        var form = await Next(AgentKind.UserInputRequested);
        Assert.AreEqual("train", form.Text("parent_item_id"));
        Assert.AreEqual("Window", form["questions"]![0]!["options"]![0]!.Text("label"));
        Assert.AreEqual("1", form["questions"]![1].Text("prefill"));
        Assert.AreEqual(true, (bool?)form["questions"]![2]!["multi_select"]);
        var values = SessionFixture.Data("""
            {"seat":"Window","passengers":"4","stops":["Zürich","London"],"return":"No"}
            """);
        async Task Answer(JsonObject answers) => await run.SendAsync(new(SessionVerb.RespondUserInput, new()
        {
            ["request_id"] = form["request_id"]!.DeepClone(), ["answers"] = answers.DeepClone()
        }), cancel);
        if (!decline)
        {
            await Answer(values);
            var revised = await Next(AgentKind.UserInputRequested);
            Assert.AreEqual(form.Text("request_id"), revised.Text("request_id"));
            Assert.AreEqual(1L, revised.Number("revision"));
            Assert.Contains("passengers", revised.Required("validation_error"));
            Assert.AreEqual("Window", revised["questions"]![0].Text("prefill"));
            Assert.AreEqual("Zürich", revised["questions"]![2]!["selected"]![0]!.ToString());
            Assert.IsFalse(File.Exists(Path.Combine(f.Project, "travel-form.json")));
            values["passengers"] = "2";
        }
        await Answer(decline ? new() : values);
        await Next(AgentKind.UserInputResolved);
        await Next(AgentKind.TurnCompleted);
        foreach (var key in new[] { "other", "history" }) Assert.AreEqual("cancel", Read(key).Text("action"));
        Assert.IsFalse(File.Exists(Path.Combine(f.Project, "withdraw.json")));
        var result = Read("travel-form");
        Assert.AreEqual(decline ? "decline" : "accept", result.Text("action"));
        if (!decline) Assert.IsTrue(JsonNode.DeepEquals(SessionFixture.Data("""
            {"seat":"W","passengers":2,"stops":["ZRH","LON"],"return":false}
            """), result["content"]), result.ToJsonString());
    }
}
