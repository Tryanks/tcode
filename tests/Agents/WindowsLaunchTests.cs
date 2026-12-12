using System.Diagnostics;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Tests;

[TestClass]
public sealed class WindowsLaunchTests
{
    [TestMethod]
    public void NpmShimKeepsTheNodeEntryPointAndArgumentsSeparate()
    {
        var folder = Directory.CreateTempSubdirectory("agent test ");
        try
        {
            var module = folder.CreateSubdirectory("node_modules").CreateSubdirectory("example");
            var entry = Path.Combine(module.FullName, "main.js");
            var node = Path.Combine(folder.FullName, "node.exe");
            File.WriteAllText(entry, "");
            File.WriteAllText(node, "");
            File.WriteAllText(Path.Combine(folder.FullName, "example.cmd"),
                """endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & "%_prog%" "%dp0%\node_modules\example\main.js" %*""");
            var start = new ProcessStartInfo("example");
            WindowsLaunch.Resolve(start, folder.FullName);
            Assert.AreEqual(node, start.FileName);
            Assert.AreEqual(entry, start.ArgumentList.Single());
        }
        finally { folder.Delete(true); }
    }
}
