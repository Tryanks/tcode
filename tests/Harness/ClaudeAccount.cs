using System.Text.Json;
using System.Text.Json.Nodes;

internal static class ClaudeAccount
{
    internal static async Task<int> RunAsync(string[] args, string home)
    {
        var state = Path.Combine(home, "fixture-signed-in");
        if (args is ["--version"])
        {
            Console.WriteLine("2.1.143");
            return 0;
        }
        if (args is ["auth", "login"])
        {
            Console.Error.WriteLine("https://login.example/rail");
            Console.Error.Write("Paste code: ");
            if (await Console.In.ReadLineAsync() != "coast") return 1;
            await File.WriteAllTextAsync(state, "ok");
            return 0;
        }
        if (args is ["auth", "logout"])
        {
            File.Delete(state);
            return 0;
        }
        if (args is ["auth", "status", "--json"])
        {
            bool signedIn = File.Exists(state);
            Console.WriteLine(JsonSerializer.Serialize(new
            {
                loggedIn = signedIn,
                email = signedIn ? "coast@example.org" : null,
                subscriptionType = signedIn ? "team" : null
            }));
            return signedIn ? 0 : 1;
        }
        if (args is not ["--print", ..]) return 2;
        while (await Console.In.ReadLineAsync() is { } line)
        {
            var request = JsonNode.Parse(line)!;
            if ((string?)request["request"]?["subtype"] != "get_usage") return 2;
            var usage = Path.Combine(home, "five-hour-used");
            int percent = File.Exists(usage) ? int.Parse(await File.ReadAllTextAsync(usage)) : 27;
            object payload = File.Exists(state) && !File.Exists(Path.Combine(home, "offline"))
                ? new { subscription_type = "team", rate_limits = new
                {
                    five_hour = new { utilization = percent, resets_at = "2027-05-20T13:00:00Z" },
                    seven_day_opus = new { utilization = 40, resets_at = "2027-05-26T18:00:00Z" }
                } }
                : new { rate_limits_available = false };
            Console.WriteLine(JsonSerializer.Serialize(new
            {
                type = "control_response",
                response = new { subtype = "success", request_id = (string?)request["request_id"], response = payload }
            }));
        }
        return 0;
    }
}
