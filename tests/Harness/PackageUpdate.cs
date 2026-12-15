internal static class PackageUpdate
{
    internal static async Task<int> RunAsync(string prefix, string[] args)
    {
        var state = Environment.GetEnvironmentVariable("TCODE_FIXTURE_STATE") ?? throw new InvalidOperationException();
        string FileAt(string name) => Path.Join(state, name);
        switch (args)
        {
            case ["--version"]:
                Console.WriteLine(File.Exists(FileAt("installed")) ? "1.3.0" : "1.2.0");
                break;
            case ["root", "--global"]:
                Console.WriteLine(Path.Join(prefix, OperatingSystem.IsWindows() ? "" : "lib", "node_modules"));
                break;
            case ["prefix", "--global"]:
                Console.WriteLine(prefix);
                break;
            case ["view", "@openai/codex@latest", "version", "--json", ..]:
                Console.WriteLine("\"1.3.0\"");
                break;
            case ["cache", "add", .., "@openai/codex@latest"]:
                if (File.Exists(FileAt("reject")))
                {
                    Console.Error.WriteLine("Cannot download the package.");
                    return 1;
                }
                File.WriteAllText(FileAt("downloading"), "");
                while (!File.Exists(FileAt("downloaded"))) await Task.Delay(20);
                break;
            case ["install", "--global", "--prefix", var target, "--", "@openai/codex@latest"] when target == prefix:
                File.WriteAllText(FileAt("installing"), "");
                while (!File.Exists(FileAt("proceed"))) await Task.Delay(20);
                File.WriteAllText(FileAt("installed"), "");
                break;
            default:
                return 1;
        }
        return 0;
    }
}
