using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProtocolVersionTests
{
    private static JsonObject Read(string line) => JsonNode.Parse(line)!.AsObject();

    [TestMethod]
    public void ReleasedClientsKeepTheirExactHandshake()
    {
        var old = Read("""{"type":"hello","protocol_version":38,"device":{"name":"Desk"}}""");
        Assert.IsTrue(ProtocolVersion.Accept(old, out int offered));
        Assert.AreEqual(38, offered);
        Assert.IsTrue(JsonNode.DeepEquals(Read("""{"type":"hello_ok","protocol_version":38}"""),
            ProtocolVersion.Header("hello_ok", offered)));
        var rejection = Read("""{"type":"hello_rejected","reason":"protocol"}""");
        Assert.IsTrue(ProtocolVersion.LegacyRejection(rejection));
        Assert.AreEqual(39, ProtocolVersion.Previous(ProtocolVersion.Current));
        Assert.IsTrue(ProtocolVersion.AcceptedReply(Read("""{"type":"hello_ok","protocol_version":39}"""), 39));
        Assert.IsFalse(ProtocolVersion.AcceptedReply(Read("""{"type":"hello_ok","protocol_version":38}"""), 39));
        rejection["reason"] = "unpaired";
        Assert.IsFalse(ProtocolVersion.LegacyRejection(rejection));
    }

    [TestMethod]
    public void BothSidesMustMeetTheOthersMinimum()
    {
        var hello = Read("""{"type":"hello","protocol_version":40,"device":{"name":"Phone"},"version":{"app_version":"0.6.0","protocol_version":40,"min_protocol_version":40,"update":{"mode":"in_place"}}}""");
        Assert.IsTrue(ProtocolVersion.Accept(hello, out int reply));
        Assert.AreEqual(41, reply);
        hello["protocol_version"] = 42;
        Assert.IsFalse(ProtocolVersion.Accept(hello, out _));
        hello["version"]!["protocol_version"] = 42;
        Assert.IsTrue(ProtocolVersion.Accept(hello, out _));
        hello["version"]!["min_protocol_version"] = 42;
        Assert.IsFalse(ProtocolVersion.Accept(hello, out _));
        hello["version"]!["min_protocol_version"] = "40";
        Assert.IsFalse(ProtocolVersion.Accept(hello, out _));
        Assert.IsFalse(ProtocolVersion.Accept(Read("""{"protocol_version":37}"""), out _));
    }

    [TestMethod]
    public void MachineRetriesOnlyAnExplicitPreDispatchVersionRefusal()
    {
        var reply = Read("""{"type":"machine_reply","result":{"Err":{"code":"protocol_mismatch","message":"this machine speaks protocol 39, the caller 41"}}}""");
        Assert.AreEqual(39, ProtocolVersion.LegacyMachineVersion(reply, 41));
        Assert.AreEqual(0, ProtocolVersion.LegacyMachineVersion(reply, 39));
        reply["result"]!["Err"]!["code"] = "out_of_scope";
        Assert.AreEqual(0, ProtocolVersion.LegacyMachineVersion(reply, 41));
    }
}
