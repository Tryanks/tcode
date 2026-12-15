using Microsoft.Data.Sqlite;
using System.Text.Json.Nodes;

namespace Tcode.Tests;

internal static class ProfileReadback
{
    internal static void RemoveCheckout(DirectoryInfo root)
    {
        if (OperatingSystem.IsWindows())
        {
            var options = new EnumerationOptions { RecurseSubdirectories = true, AttributesToSkip = FileAttributes.ReparsePoint };
            foreach (var file in root.EnumerateFiles("*", options))
                if (file.IsReadOnly) file.IsReadOnly = false;
        }
        root.Delete(recursive: true);
    }

    private static string? Read(DirectoryInfo root, string sql, string? id = null)
    {
        using var db = new SqliteConnection(new SqliteConnectionStringBuilder
        {
            DataSource = Path.Combine(root.FullName, "managed", "profile.sqlite3"),
            Mode = SqliteOpenMode.ReadOnly,
            Pooling = false
        }.ToString());
        db.Open();
        using var select = db.CreateCommand();
        select.CommandText = sql;
        if (id != null) select.Parameters.AddWithValue("$id", id);
        return (string?)select.ExecuteScalar();
    }

    internal static JsonNode? Preference(DirectoryInfo root, params string[] fields)
    {
        var json = Read(root, "SELECT settings FROM profile WHERE id=1");
        if (json == null) return null;
        var entry = JsonNode.Parse(json);
        foreach (var field in fields) entry = entry?[field];
        return entry;
    }

    internal static int ProjectCount(DirectoryInfo root) =>
        int.Parse(Read(root, "SELECT CAST(COUNT(*) AS TEXT) FROM projects")!);

    internal static JsonNode? Project(DirectoryInfo root, string id) =>
        Read(root, "SELECT body FROM projects WHERE id=$id", id) is { } json ? JsonNode.Parse(json) : null;

    internal static JsonNode? Session(DirectoryInfo root, string id) =>
        Read(root, "SELECT meta FROM sessions WHERE id=$id", id) is { } json ? JsonNode.Parse(json) : null;
}
