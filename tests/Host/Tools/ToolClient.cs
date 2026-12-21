using System.Net.Http.Headers;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

internal sealed class ToolClient(McpEndpoint endpoint) : IDisposable
{
    private readonly HttpClient http = new(new HttpClientHandler { UseProxy = false })
        { Timeout = TimeSpan.FromSeconds(15) };

    public async Task<HttpResponseMessage> Post(string method, JsonObject? parameters = null,
        long? id = 1, string? token = null, string? origin = null, string? path = null)
    {
        var body = new JsonObject { ["jsonrpc"] = "2.0", ["method"] = method, ["params"] = parameters?.DeepClone() ?? new JsonObject() };
        if (id is not null) body["id"] = id.Value;
        using var request = new HttpRequestMessage(HttpMethod.Post,
            path is null ? endpoint.Url : new Uri(endpoint.Url, path));
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token ?? endpoint.Bearer);
        request.Headers.Accept.ParseAdd("application/json, text/event-stream");
        if (origin is not null) request.Headers.Add("Origin", origin);
        request.Content = new StringContent(body.ToJsonString(), Encoding.UTF8, "application/json");
        return await http.SendAsync(request);
    }

    public async Task<JsonObject> Rpc(string method, JsonObject? parameters = null, long id = 1)
    {
        using var response = await Post(method, parameters, id);
        response.EnsureSuccessStatusCode();
        var payload = JsonNode.Parse(await response.Content.ReadAsStringAsync())!.AsObject();
        Assert.AreEqual("2.0", (string?)payload["jsonrpc"]);
        Assert.AreEqual(id, (long?)payload["id"]);
        Assert.IsNull(payload["error"], payload["error"]?.ToJsonString());
        return payload["result"]!.AsObject();
    }

    public Task<JsonObject> Call(string tool, JsonObject? arguments = null, long id = 1)
        => Rpc("tools/call", new() { ["name"] = tool, ["arguments"] = arguments?.DeepClone() ?? new JsonObject() }, id);

    public async Task<JsonObject> Data(string tool, JsonObject? arguments = null, long id = 1)
    {
        var result = await Call(tool, arguments, id);
        var block = result["content"]!.AsArray().Single()!;
        var text = block["text"]!.GetValue<string>();
        Assert.IsFalse((bool?)result["isError"] ?? false, text);
        Assert.AreEqual("text", (string?)block["type"]);
        return JsonNode.Parse(text)!.AsObject();
    }

    public void Dispose() => http.Dispose();
}
