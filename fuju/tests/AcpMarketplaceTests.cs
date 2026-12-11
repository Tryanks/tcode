using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
public sealed class AcpMarketplaceTests
{
    [TestMethod]
    public void CatalogActionsUseTheRegistryItemIdAndSupportCancellingAnInstall()
    {
        var item = JsonNode.Parse("""{"id":"sample-agent","name":"Sample Agent","version":"1.2.0","description":"A sample ACP harness.","installed":false,"installing":false,"supported":true}""")!;
        List<(string Action, string Id)> commands = [];
        void Check(string expected, string command)
        {
            using var ui = UITest.Mount(() => Workspace.AcpMarketplaceRow(item, key => key,
                (kind, id) => commands.Add((kind, id))), new Size(700, 250));
            Assert.IsNotNull(ui.FindByText("Sample Agent"));
            ui.Click(ui.FindByLabel(expected));
            Assert.AreEqual((command, "sample-agent"), commands[^1]);
        }
        Check("providers.acp.install", "install_acp_agent");
        item["installing"] = true;
        item["supported"] = false;
        Check("providers.acp.cancel_install", "cancel_acp_install");
    }
}
