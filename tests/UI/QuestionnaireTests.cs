using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
public sealed class QuestionnaireTests
{
    private static JsonNode[] Questions() =>
    [
        JsonNode.Parse("""{"id":"language","multi_select":false,"prefill":"Rust"}""")!,
        JsonNode.Parse("""{"id":"targets","multi_select":true}""")!,
        JsonNode.Parse("""{"id":"note","multi_select":false,"optional":true}""")!
    ];

    [TestMethod]
    public void OptionsAndTypedAnswersKeepTheirWireTypesAndAskBeforeSkipping()
    {
        var questions = Questions();
        var page = new Questionnaire();
        var single = page.For(questions[0]);
        Assert.AreEqual("Rust", single.FreeText.Value);
        single.Toggle("C#", false);
        Assert.IsNull(page.Advance(questions, 0));
        Assert.AreEqual(1, page.Index.Value);
        var targets = page.For(questions[1]);
        targets.Toggle("desktop", true);
        targets.Toggle("phone", true);
        targets.Toggle("phone", true);
        targets.Edit("  web  ", true);
        Assert.IsNull(page.Advance(questions, 1));
        Assert.AreEqual(2, page.Index.Value);
        var result = page.Advance(questions, 2);
        Assert.IsTrue(JsonNode.DeepEquals(result,
            JsonNode.Parse("""{"language":"C#","targets":["desktop","web"],"note":""}""")));
    }

    [TestMethod]
    public void RejectedAnswerLeavesTheSameFormEditableAndRetainsEarlierChoices()
    {
        using var fixture = new TimelineFixture((root, settings) =>
        {
            settings["providers"] = new JsonObject
            {
                ["codex"] = new JsonObject
                {
                    ["binary_path"] = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : "")),
                    ["home_path"] = Directory.CreateDirectory(Path.Combine(root, "home")).FullName
                }
            };
        }, ("train", ["""{"type":"item_completed","id":"plan","content":{"kind":"assistant_message","text":"Plan a trip"}}"""]));
        var app = fixture.App;
        bool Shows(string label) => app.FindAll<TextNode>().Any(t => t.Content == label);
        void Send(string text)
        {
            app.Click("message-input");
            app.Type(text);
            app.Press(Key.Enter);
        }

        Send("Choose a train");
        app.RunUntil(() => Shows("Window"), TimeSpan.FromSeconds(20));
        Assert.IsTrue(Shows("By the window"));
        fixture.ClickText("Window");
        app.RunUntil(() => Shows("How many passengers?"));
        Send("two");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.TestIdentifier == "question-validation-1" && t.Content.Contains("Trips: count")));
        string file = Path.Combine(fixture.Root, "booking.json");
        Assert.IsFalse(File.Exists(file));
        Assert.IsTrue(Shows("How many passengers?"));
        Send("2.5");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.TestIdentifier == "question-validation-2"));
        Assert.IsTrue(app.FindAll<TextEditorNode>().Any(t => t.Text == "2.5"));
        Assert.IsFalse(File.Exists(file));
        Send("2");
        app.RunUntil(() => !Shows("How many passengers?") && File.Exists(file), TimeSpan.FromSeconds(10));
        Assert.IsTrue(JsonNode.DeepEquals(JsonNode.Parse("""{"action":"accept","content":{"seat":"W","count":2}}"""),
            JsonNode.Parse(File.ReadAllText(file))));
    }

    [TestMethod]
    public void MultipleDefaultsCanBeChangedBeforeConfirmation()
    {
        var question = JsonNode.Parse("""{"id":"stops","multi_select":true,"selected":["London","Zürich"]}""")!;
        var page = new Questionnaire();
        Assert.IsFalse(page.For(question).Confirmed);
        page.For(question).Toggle("London", true);
        Assert.IsTrue(JsonNode.DeepEquals(page.Advance([question], 0), JsonNode.Parse("""{"stops":["Zürich"]}""")));
    }

    [TestMethod]
    public void AnsweringOutOfOrderWrapsAroundWithoutAcceptingPrefilledOrRequiredBlankValues()
    {
        var questions = Questions();
        var page = new Questionnaire();
        Assert.IsNull(page.Advance(questions, 1));
        Assert.IsNull(page.Advance(questions, 2));
        Assert.AreEqual(0, page.Index.Value);
        page.For(questions[0]).Edit(" ", false);
        Assert.IsNull(page.Advance(questions, 0));
        Assert.AreEqual(0, page.Index.Value);
        page.For(questions[0]).Edit("C#", false);
        Assert.IsNull(page.Advance(questions, 0));
        Assert.AreEqual(1, page.Index.Value);
        page.For(questions[1]).Toggle("phone", true);
        Assert.IsNotNull(page.Advance(questions, 1));
    }
}
