using Tcode.Traverse;

const string usage = """
    tcode-traverse --config PATH
    tcode-traverse --dev [--data-dir DIR] [--http-bind ADDR:PORT]
    tcode-traverse --print-default-config

    The configuration file is TOML. Development mode listens on 127.0.0.1:8080 by
    default and keeps the packet store in ./tcode-traverse-dev. Tcode requires
    HTTPS for configured Traverse sources.
    """;
try
{
    string? file = null, folder = null, bind = null;
    bool dev = false;
    var remaining = new Queue<string>(args);
    while (remaining.TryDequeue(out var arg))
    {
        string Value() => remaining.TryDequeue(out var value) ? value : throw new ArgumentException($"{arg} needs a value.");
        switch (arg)
        {
            case "-h" or "--help": Console.WriteLine(usage); return 0;
            case "--print-default-config": Console.WriteLine(Config.Template); return 0;
            case "--dev": dev = true; break;
            case "--config": file = Value(); break;
            case "--data-dir": folder = Value(); break;
            case "--http-bind": bind = Value(); break;
            default: throw new ArgumentException($"Unknown argument {arg}. Use --help for usage.");
        }
    }
    if (dev == (file != null)) throw new ArgumentException("Specify either --config PATH or --dev.");
    if (!dev && (folder != null || bind != null)) throw new ArgumentException("--data-dir and --http-bind are development options.");
    var config = file == null ? Config.Dev(folder ?? "tcode-traverse-dev", bind ?? "127.0.0.1:8080")
        : Config.Parse(await File.ReadAllTextAsync(file));
    var updated = file == null ? DateTimeOffset.UtcNow : File.GetLastWriteTimeUtc(file);
    await using var server = await Instance.StartAsync(config, updated);
    await server.WaitAsync();
    return server.Failed ? 1 : 0;
}
catch (Exception error)
{
    Console.Error.WriteLine($"tcode-traverse: {error.Message}");
    return 1;
}
