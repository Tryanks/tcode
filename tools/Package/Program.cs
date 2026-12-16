using System.Formats.Tar;
using System.IO.Compression;
using System.Text;
using System.Text.RegularExpressions;
using System.Xml.Linq;
using Tcode.Package;

if (args is ["windows-arm64"])
{
    WindowsArm64.Build();
    return;
}

if (args is not [var rid, var version, var app, var relay, var destination] ||
    !Regex.IsMatch(version, @"^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$"))
    throw new ArgumentException("Tcode.Package RID VERSION PUBLISHED_APP PUBLISHED_TRAVERSE OUTPUT");
var platform = rid switch
{
    "win-x64" => "windows-x64",
    "win-arm64" => "windows-arm64",
    "osx-arm64" => "macos-arm64",
    "linux-x64" or "linux-arm64" => rid,
    _ => throw new ArgumentException($"Unexpected target {rid}.")
};
bool linux = rid.StartsWith("linux-"), windows = rid.StartsWith("win-");
var extension = windows ? ".exe" : "";
var prefix = windows ? "" : "lib";
var library = windows ? ".dll" : linux ? ".so" : ".dylib";
var iroh = prefix + "iroh_ffi" + library;
var fuju = prefix + "fuju_native" + library;
var program = "Tcode" + extension;
var traverse = "tcode-traverse" + extension;
Require(app, program, "Tcode.dll", "Tcode.Host.dll", iroh, fuju, "licenses/Fuju/LICENSE", "licenses/Tcode/LICENSE",
    "wwwroot/index.html", "wwwroot/licenses/Tryanks.Fuju.Web/NOTICE.txt");
var relayWorker = windows ? "iroh-relay.exe" : "iroh-relay";
Require(relay, traverse, "tcode-traverse.dll", iroh, relayWorker, "licenses/iroh/LICENSE", "licenses/Tcode/LICENSE");
if (windows) Require(app, "WebView2Loader.dll");
if (linux) Require(app, "Tcode.Wpe.dll", "wpe/lib/libWPEWebKit-2.0.so.1",
    "wpe/libexec/wpe-webkit-2.0/WPENetworkProcess", "wpe/libexec/wpe-webkit-2.0/WPEWebProcess",
    "licenses/Fuju.WebView/NOTICE", "licenses/Fuju.WebView.WPE/THIRD-PARTY-NOTICES");
if (rid == "win-arm64")
{
    foreach (string native in new[] { program, fuju, iroh, "WebView2Loader.dll" })
        WindowsArm64.CheckMachine(Path.Combine(app, native));
    foreach (string native in new[] { traverse, iroh, relayWorker })
        WindowsArm64.CheckMachine(Path.Combine(relay, native));
}

Directory.CreateDirectory(destination);
var name = $"tcode-{version}-{platform}";
var server = $"tcode-traverse-{version}-{platform}";
if (linux)
{
    using var archive = CreateArchive(name);
    foreach (var (path, relative) in Published(app))
        Add(archive, $"{name}/lib/tcode/{relative}", File.OpenRead(path),
            relative == program || relative.StartsWith("wpe/libexec/wpe-webkit-2.0/", StringComparison.Ordinal));
    archive.WriteEntry(new PaxTarEntry(TarEntryType.SymbolicLink, $"{name}/bin/tcode")
    {
        LinkName = "../lib/tcode/Tcode"
    });
    Add(archive, $"{name}/share/applications/com.tryanks.tcode.desktop", Text("""
        [Desktop Entry]
        Type=Application
        Name=Tcode
        Comment=Desktop coding agent client
        Exec=tcode %u
        Icon=com.tryanks.tcode
        Terminal=false
        Categories=Development;
        MimeType=x-scheme-handler/tcode;
        StartupWMClass=com.tryanks.tcode
        """));
    Add(archive, $"{name}/share/icons/hicolor/1024x1024/apps/com.tryanks.tcode.png", File.OpenRead("assets/icons/app/tcode.png"));
    Add(archive, $"{name}/share/licenses/tcode/LICENSE", File.OpenRead("LICENSE"));
    Add(archive, $"{name}/README.txt", Text($"""
        Tcode {version}

        Copy bin, lib and share together to the same prefix, such as /usr/local.
        Run bin/tcode for the desktop, or bin/tcode serve for a host without a window.
        The desktop requires a working Vulkan driver, fontconfig and Wayland or X11.
        """));

    using var service = CreateArchive(server);
    foreach (var (path, relative) in Published(relay))
        Add(service, relative, File.OpenRead(path), relative == traverse);
}
else
{
    Zip(server, relay);
    if (windows) Zip(name, app);
    else BundleMac();
}

static void Require(string directory, params string[] names)
{
    foreach (string relative in names)
        if (!File.Exists(Path.Combine(directory, relative)))
            throw new FileNotFoundException($"Missing release file {relative} in {directory}.");
}

static IEnumerable<(string Source, string Relative)> Published(string directory)
{
    foreach (string file in Directory.EnumerateFiles(directory, "*", SearchOption.AllDirectories).Order(StringComparer.Ordinal))
    {
        if (Path.GetExtension(file) is ".dbg" or ".pdb") continue;
        yield return (file, Path.GetRelativePath(directory, file).Replace('\\', '/'));
    }
}

static MemoryStream Text(string content) => new(Encoding.UTF8.GetBytes(content + "\n"));

TarWriter CreateArchive(string basename)
{
    var file = new FileStream(Path.Combine(destination, basename + ".tar.gz"), FileMode.CreateNew);
    return new TarWriter(new GZipStream(file, CompressionLevel.Fastest), TarEntryFormat.Pax);
}

static void Add(TarWriter archive, string path, Stream content, bool executable = false)
{
    using (content)
    {
        archive.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, path)
        {
            DataStream = content,
            Mode = executable ? (UnixFileMode)Convert.ToInt32("755", 8) : (UnixFileMode)Convert.ToInt32("644", 8)
        });
    }
}

void Zip(string basename, string directory)
{
    using var zip = ZipFile.Open(Path.Combine(destination, basename + ".zip"), ZipArchiveMode.Create);
    foreach (var (source, relative) in Published(directory))
        zip.CreateEntryFromFile(source, relative, CompressionLevel.Fastest);
}

void BundleMac()
{
    // This self-contained managed build needs the whole publish directory,
    // including CoreCLR and the browser bundle, alongside the app host.
    var contents = Path.Combine(destination, "Tcode.app", "Contents");
    Directory.CreateDirectory(Path.Combine(contents, "Resources"));
    File.Copy("assets/icons/app/tcode.icns", Path.Combine(contents, "Resources", "tcode.icns"));
    foreach (var (source, relative) in Published(app))
    {
        string target = Path.Combine(contents, "MacOS", relative);
        Directory.CreateDirectory(Path.GetDirectoryName(target)!);
        File.Copy(source, target);
    }
    var release = version.Split('-')[0];
    var manifest = XElement.Parse("""
        <plist version="1.0"><dict>
          <key>CFBundleExecutable</key><string>Tcode</string>
          <key>CFBundleIconFile</key><string>tcode.icns</string>
          <key>CFBundleIdentifier</key><string>com.tryanks.tcode</string>
          <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
          <key>CFBundleName</key><string>Tcode</string>
          <key>CFBundleDisplayName</key><string>Tcode</string>
          <key>CFBundlePackageType</key><string>APPL</string>
          <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
          <key>LSMinimumSystemVersion</key><string>27.0</string>
          <key>NSHighResolutionCapable</key><true/>
        </dict></plist>
        """);
    var properties = manifest.Element("dict")!;
    foreach (string key in new[] { "CFBundleShortVersionString", "CFBundleVersion" })
        properties.Add(new XElement("key", key), new XElement("string", release));
    string fragment = File.ReadAllText("src/Tcode/ConversationPrivacy.plist");
    properties.Add(XElement.Parse($"<dict>{fragment}</dict>").Elements());
    new XDocument(new XDocumentType("plist", "-//Apple//DTD PLIST 1.0//EN",
        "http://www.apple.com/DTDs/PropertyList-1.0.dtd", null), manifest).Save(Path.Combine(contents, "Info.plist"));
}
