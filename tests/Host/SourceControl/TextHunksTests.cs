using System.Text;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class TextHunksTests
{
    [TestMethod]
    public async Task HistogramHunksMatchGitForSeparatedGroupsAndMissingNewlines()
    {
        await using var repo = new TemporaryCheckout();
        var git = new GitProcess(repo.Root, CancellationToken.None);
        string original = string.Join("", Enumerable.Range(1, 20).Select(n => $"line {n}\n"));
        foreach (var (before, after) in new[]
        {
            (original, original.Replace("line 2\n", "line two\n")),
            (original, original.Replace("line 3\n", "line three\n").Replace("line 9\n", "")),
            (original, original.Replace("line 3\n", "").Replace("line 15\n", "line 15\nextra\n")),
            (original, original.Replace("line 20\n", "line twenty")),
            ("", "a\nb"), (original, ""), ("a", "a\n"), ("", "")
        })
        {
            await File.WriteAllTextAsync(repo.FilePath("old"), before);
            await File.WriteAllTextAsync(repo.FilePath("new"), after);
            var gitDiff = await git.TryAsync("diff", "--no-index", "--no-ext-diff", "--no-color", "--diff-algorithm=histogram", "-U3", "old", "new");
            Assert.IsTrue(gitDiff.ExitCode is 0 or 1, gitDiff.Error);
            var expected = gitDiff.Text.Split('\n').SkipWhile(line => !line.StartsWith("@@ ", StringComparison.Ordinal))
                .Select(line => line.StartsWith("@@ ", StringComparison.Ordinal) ? line[..(line.IndexOf(" @@", StringComparison.Ordinal) + 3)] : line)
                .ToList();
            var (patch, added, removed) = TextHunks.Build(before, after);
            Assert.AreEqual(string.Join('\n', expected), patch);
            Assert.AreEqual(expected.Count(line => line.StartsWith('+')), added);
            Assert.AreEqual(expected.Count(line => line.StartsWith('-')), removed);
        }
        var (shifted, _, _) = TextHunks.Build("a\r\n", "b", 12, 15, false, false);
        Assert.AreEqual("@@ -12,1 +15,1 @@\n-a\n+b\n", shifted);
    }

    [TestMethod]
    public async Task GeneratedMultifilePatchReplaysThroughGitApply()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var random = new Random(1250);
        var patch = new StringBuilder();
        var files = new Dictionary<string, string>();
        for (int i = 0; i < 24; ++i)
        {
            string file = $"sample{i}";
            var data = Enumerable.Range(0, 40).Select(_ => random.Next(8).ToString()).ToList();
            var before = string.Join('\n', data) + "\n";
            for (int j = 0; j <= i; ++j)
            {
                data.RemoveAt(random.Next(data.Count));
                data.Insert(random.Next(data.Count), $"new-{j}");
            }
            var after = string.Join('\n', data) + (i % 2 == 0 ? "\n" : "");
            var hunks = TextHunks.Build(before, after);
            patch.Append($"--- a/{file}\n+++ b/{file}\n").Append(hunks.Text);
            await File.WriteAllTextAsync(repo.FilePath(file), before);
            files.Add(file, after);
        }
        var git = new GitProcess(repo.Root, CancellationToken.None);
        (await git.RunAsync(["apply", "-"], input: Encoding.UTF8.GetBytes(patch.ToString()))).RequireSuccess("git apply");
        foreach (var (file, expected) in files)
            Assert.AreEqual(expected, await File.ReadAllTextAsync(repo.FilePath(file)));
    }
}
