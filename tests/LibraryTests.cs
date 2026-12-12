using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class LibraryTests
{
    [TestMethod]
    public void SharedImagesSurviveQueueAndReloadWithoutInliningPrivateDataInEverySave()
    {
        var directory = Directory.CreateTempSubdirectory();
        try
        {
            var path = Path.Combine(directory.FullName, "library.json");
            var store = new LibraryStore(path);
            var image = new AgentImage("example.png", "image/png", [137, 80, 78, 71, 13, 10, 26, 10]);
            var thread = new Conversation(Guid.NewGuid(), directory.FullName, "Inspect", new(Harness.Pi, Arguments: ["private"]))
            {
                Messages = [new(Guid.NewGuid(), "user", "Inspect this", [image])],
                Queue = [new(Guid.NewGuid(), "user", "Other view", [image with { Name = "copy.png" }])]
            };
            store.Write(new Library { Threads = [thread] });
            string encoded = Convert.ToBase64String(image.Data);
            Assert.DoesNotContain(encoded, File.ReadAllText(path));
            var loaded = store.Read();
            var saved = loaded.Threads.Single();
            Assert.AreEqual(Harness.Pi, saved.Agent.Provider);
            CollectionAssert.AreEqual(image.Data, saved.Queue.Single().Images!.Single().Data);
            Assert.Contains("copy.png", saved.Queue.Single().Images!.Single().Name);
            Assert.Contains(encoded, saved.Markdown());
            Assert.DoesNotContain("private", saved.Markdown());
            Assert.DoesNotContain("Other view", saved.Markdown());
            store.Write(loaded);
            string blob = Directory.GetFiles(path + ".images").Single();
            File.WriteAllBytes(blob, [1, 2, 3]);
            var recovered = store.Read().Threads.Single();
            Assert.AreEqual("Inspect this", recovered.Messages[0].Text);
            Assert.IsEmpty(recovered.Messages[0].Images![0].Data);
        }
        finally { directory.Delete(true); }
    }
}
