using System.Text.Json.Nodes;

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
