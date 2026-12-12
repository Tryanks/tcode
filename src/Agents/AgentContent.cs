using System.Text.Json.Nodes;

namespace Tcode;

internal static class AgentContent
{
    public static JsonArray Blocks(AgentRequest request)
    {
        var blocks = new JsonArray();
        if (request.Provider != Harness.Pi && request.Prompt.Length > 0)
            blocks.Add((JsonNode)new JsonObject { ["type"] = "text", ["text"] = request.Prompt });

        foreach (var image in request.Images ?? [])
        {
            if (image.Data.Length == 0 || image.MediaType is not ("image/png" or "image/jpeg" or "image/webp" or "image/gif"))
                throw new InvalidDataException($"Empty or unsupported image: {image.Name}");

            string encoded = Convert.ToBase64String(image.Data);
            var block = new JsonObject { ["type"] = "image" };
            switch (request.Provider)
            {
                case Harness.Codex:
                    block["url"] = $"data:{image.MediaType};base64,{encoded}";
                    break;
                case Harness.Claude:
                    block["source"] = new JsonObject
                    {
                        ["type"] = "base64",
                        ["media_type"] = image.MediaType,
                        ["data"] = encoded
                    };
                    break;
                default:
                    block["mimeType"] = image.MediaType;
                    block["data"] = encoded;
                    break;
            }
            blocks.Add((JsonNode)block);
        }
        return blocks;
    }
}
