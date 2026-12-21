using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class StartupTests
{
    [AssemblyInitialize]
    public static void DisableExternalProviderChecks(TestContext _)
        => Environment.SetEnvironmentVariable("TCODE_DISABLE_STARTUP_CHECKS", "1");

    [TestMethod]
    public void ReadReceiptsAndHostActionsDoNotOverridePendingMessages()
    {
        static JsonObject Command(string type, string? id = null) => new()
        {
            ["type"] = type, ["content"] = new JsonObject { ["session_id"] = id }
        };
        Assert.AreEqual("newest", Connection.Delivery.LastSession([
            Command("send_turn", "older"), Command("steer", "newest"),
            Command("send_turn", " "), Command("mark_session_read", "unrelated"), Command("set_settings")
        ]));
        Assert.IsNull(Connection.Delivery.LastSession([Command("mark_session_read", "unrelated")]));
    }

    [TestMethod]
    public void ShellProfileImportHandlesGreetingsMultilinePathsAndTransientValues()
    {
        const string raw = "information=value\n__TCODE_LOGIN_SHELL_ENV__\r\nPATH=/a b:/bin\0"
            + "VARIABLE=1\n2=3\0PWD=/app\0TCODE_PASSWORD=ignored\0";
        var values = LoginShell.Read(raw).ToDictionary(p => p.Name, p => p.Value);
        Assert.HasCount(2, values);
        Assert.AreEqual("/a b:/bin", values["PATH"]);
        Assert.AreEqual("1\n2=3", values["VARIABLE"]);
        Assert.Throws<InvalidDataException>(() => LoginShell.Read("greetings").ToList());
    }
}
