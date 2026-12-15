namespace Tcode.Host.Tests;

[TestClass]
public sealed class ProfileRelocationTests
{
    [TestMethod]
    public void CancellationDoesNotPublishCredentialsOrLoseAFileOnRetry()
    {
        using var old = new TemporaryProfile();
        using var current = new TemporaryProfile();
        var database = Path.Combine(old.Root, "tcode.db");
        var content = System.Security.Cryptography.RandomNumberGenerator.GetBytes(600000);
        File.WriteAllBytes(database, content);
        File.WriteAllText(Path.Combine(old.Root, "device.json"), "device");
        Directory.CreateDirectory(Path.Combine(old.Root, "attachments", "empty"));
        Directory.CreateDirectory(Path.Combine(old.Root, "managed"));
        File.WriteAllText(Path.Combine(old.Root, "managed", "private"), "skipped");
        var relocation = new ProfileRelocation(current.Root, old.Root);
        Assert.IsTrue(relocation.Pending);
        using var cancel = new CancellationTokenSource();
        Assert.Throws<OperationCanceledException>(() => relocation.Run((bytes, total) =>
        {
            Assert.AreEqual(content.Length + 6L, total);
            if (bytes > 100000) cancel.Cancel();
        }, cancel.Token));
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "device.json")));
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "tcode.db")));
        Assert.IsTrue(relocation.Pending);
        var retry = new ProfileRelocation(current.Root, old.Root);
        long last = 0;
        retry.Run((bytes, total) =>
        {
            Assert.IsTrue(bytes > last && bytes <= total);
            last = bytes;
        }, default);
        Assert.AreEqual(content.Length + 6L, last);
        Assert.IsFalse(retry.Pending);
        CollectionAssert.AreEqual(content, File.ReadAllBytes(database));
        CollectionAssert.AreEqual(content, File.ReadAllBytes(Path.Combine(current.Root, "tcode.db")));
        Assert.IsTrue(Directory.Exists(Path.Combine(current.Root, "attachments", "empty")));
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "managed", "private")));
    }

    [TestMethod]
    public void InterruptedPublishChecksEarlierFilesAndNeverPromotesStaleStagingContents()
    {
        using var old = new TemporaryProfile();
        using var current = new TemporaryProfile();
        var abandoned = Directory.CreateDirectory(Path.Combine(current.Root, ".relocating")).FullName;
        File.WriteAllText(Path.Combine(abandoned, "hosts.json"), "stale");
        foreach (var root in new[] { current.Root, old.Root })
        {
            File.WriteAllText(Path.Combine(root, "traverse.json"), "original");
            Directory.CreateDirectory(Path.Combine(root, "backups"));
            File.WriteAllText(Path.Combine(root, "backups", "items"), "same");
        }
        File.WriteAllText(Path.Combine(old.Root, "thread.jsonl"), "saved");
        var destination = Path.Combine(current.Root, "backups", "items");
        File.WriteAllText(destination, "edit");
        var relocation = new ProfileRelocation(current.Root, old.Root);
        Assert.IsTrue(relocation.Pending);
        Assert.Throws<IOException>(() => relocation.Run((_, _) => { }, default));
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "thread.jsonl")));
        Assert.AreEqual("edit", File.ReadAllText(destination));
        File.WriteAllText(destination, "same");
        relocation.Run((_, _) => { }, default);
        Assert.IsFalse(relocation.Pending);
        Assert.AreEqual("saved", File.ReadAllText(Path.Combine(current.Root, "thread.jsonl")));
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "hosts.json")));
        Assert.IsFalse(Directory.Exists(abandoned));
    }

    [TestMethod]
    public void CrossVolumeReleaseInterruptionKeepsTheRetiredOriginal()
    {
        using var old = new TemporaryProfile();
        using var current = new TemporaryProfile();
        var retired = Directory.CreateDirectory(Path.Combine(old.Root, "tcode.relocated")).FullName;
        var stage = Directory.CreateDirectory(Path.Combine(current.Root, "tcode.relocating")).FullName;
        var original = Path.Combine(retired, "tcode.db");
        File.WriteAllText(original, "previous");
        File.WriteAllText(Path.Combine(stage, "tcode.db"), "truncated");
        File.WriteAllText(Path.Combine(current.Root, "device.json"), "already moved");
        var relocation = new ProfileRelocation(current.Root, old.Root);
        Assert.IsTrue(relocation.Pending);
        relocation.Run((_, _) => { }, default);
        Assert.IsFalse(relocation.Pending);
        Assert.AreEqual("previous", File.ReadAllText(original));
        Assert.AreEqual("previous", File.ReadAllText(Path.Combine(current.Root, "tcode.db")));
        Assert.AreEqual("already moved", File.ReadAllText(Path.Combine(current.Root, "device.json")));
    }

    [TestMethod]
    public async Task NewerStateInTheOldLocationMustNotBeReplacedByItsLegacySnapshot()
    {
        using var old = new TemporaryProfile();
        using var current = new TemporaryProfile();
        File.WriteAllText(Path.Combine(old.Root, "settings.json"), "{}");
        await using (var host = new HostRuntime(old.Root)) await ProfileStore.OpenAsync(host);
        Assert.IsTrue(ProfileStore.Initialized(old.Root));
        var relocation = new ProfileRelocation(current.Root, old.Root);
        var error = Assert.Throws<IOException>(() => relocation.Run((_, _) => { }, default));
        StringAssert.Contains(error.Message, "TCODE_DATA_DIR");
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "settings.json")));
    }

    [TestMethod]
    public void LinkedStagingIsRejectedAndDirectoryLinksAreNeverTraversed()
    {
        if (OperatingSystem.IsWindows()) return;
        using var old = new TemporaryProfile();
        using var current = new TemporaryProfile();
        using var external = new TemporaryProfile();
        File.WriteAllText(Path.Combine(old.Root, "device.json"), "original");
        Directory.CreateSymbolicLink(Path.Combine(old.Root, "back"), ".");
        var stage = Directory.CreateSymbolicLink(Path.Combine(current.Root, ".relocating"), external.Root);
        var relocation = new ProfileRelocation(current.Root, old.Root);
        Assert.Throws<IOException>(() => relocation.Run((_, _) => { }, default));
        Assert.IsFalse(Directory.EnumerateFileSystemEntries(external.Root).Any());
        stage.Delete();
        relocation.Run((_, _) => { }, default);
        Assert.AreEqual(".", new DirectoryInfo(Path.Combine(current.Root, "back")).LinkTarget);
    }

    [TestMethod]
    public void ConflictsOverlappingPathsMissingSourcesAndBusyProfilesStopBeforePublishing()
    {
        using var old = new TemporaryProfile();
        using var current = new TemporaryProfile();
        File.WriteAllText(Path.Combine(old.Root, "traverse.json"), "original");
        File.WriteAllText(Path.Combine(old.Root, "notes"), "old");
        var nested = Directory.CreateDirectory(Path.Combine(old.Root, "nested"));
        void Fails(string root, string? source) =>
            Assert.Throws<IOException>(() => new ProfileRelocation(root, source).Run((_, _) => { }, default));
        Fails(nested.FullName, old.Root);
        Fails(old.Root, nested.FullName);
        using (ProfilePaths.Own(old.Root)) Fails(current.Root, old.Root);
        var destination = Path.Combine(current.Root, "notes");
        File.WriteAllText(destination, "new");
        Fails(current.Root, old.Root);
        Assert.AreEqual("new", File.ReadAllText(destination));
        Directory.CreateDirectory(Path.Combine(current.Root, ".relocating"));
        Fails(current.Root, null);
        Assert.IsFalse(File.Exists(Path.Combine(current.Root, "traverse.json")));
        Assert.AreEqual("original", File.ReadAllText(Path.Combine(old.Root, "traverse.json")));
    }
}
