#if TCODE_DESKTOP && !TCODE_WINDOWS && !TCODE_MACOS
using System.Runtime.InteropServices;

namespace Tcode;

internal static partial class LinuxMonoFont
{
    private const string Fontconfig = "libfontconfig.so.1";

    [LibraryImport(Fontconfig, EntryPoint = "FcNameParse", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Parse(string name);
    [LibraryImport(Fontconfig, EntryPoint = "FcConfigSubstitute")]
    private static partial int Substitute(nint config, nint pattern, int kind);
    [LibraryImport(Fontconfig, EntryPoint = "FcDefaultSubstitute")]
    private static partial void AddDefaults(nint pattern);
    [LibraryImport(Fontconfig, EntryPoint = "FcFontMatch")]
    private static partial nint Match(nint config, nint pattern, out int result);
    [LibraryImport(Fontconfig, EntryPoint = "FcPatternGetString", StringMarshalling = StringMarshalling.Utf8)]
    private static partial int ReadString(nint pattern, string property, int index, out nint value);
    [LibraryImport(Fontconfig, EntryPoint = "FcPatternDestroy")]
    private static partial void Destroy(nint pattern);

    // Use the same four faces the system supplies for the original Linux UI theme.
    // The terminal independently selects its bundled Lilex face.
    internal static void LoadInto(LinuxTextSystem text)
    {
        try
        {
            var files = new HashSet<string>(StringComparer.Ordinal);
            foreach (string style in new[] { "regular:slant=roman", "bold:slant=roman", "regular:slant=oblique", "bold:slant=oblique" })
            {
                string? path = Find("DejaVu Sans Mono:weight=" + style);
                if (path == null || !files.Add(path)) continue;
                try { text.AddFont(File.ReadAllBytes(path)); }
                catch (IOException) { }
                catch (UnauthorizedAccessException) { }
            }
        }
        catch (DllNotFoundException) { }
        catch (EntryPointNotFoundException) { }
    }

    private static string? Find(string description)
    {
        nint pattern = Parse(description);
        if (pattern == 0) return null;
        nint face = 0;
        try
        {
            if (Substitute(0, pattern, 0) == 0) return null;
            AddDefaults(pattern);
            face = Match(0, pattern, out _);
            if (face == 0 || ReadString(face, "family", 0, out var family) != 0 ||
                Marshal.PtrToStringUTF8(family) != "DejaVu Sans Mono" || ReadString(face, "file", 0, out var file) != 0)
                return null;
            return Marshal.PtrToStringUTF8(file);
        }
        finally
        {
            if (face != 0) Destroy(face);
            Destroy(pattern);
        }
    }
}
#endif
