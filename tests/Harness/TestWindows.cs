using System.ComponentModel;
using System.Runtime.InteropServices;

internal static class TestWindows
{
    private const string User = "user32.dll";

    [DllImport(User, CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern nint CreateWindowEx(uint extended, string className, string title, uint style, int x, int y,
        int width, int height, nint parent, nint menu, nint instance, nint data);
    [DllImport(User)] private static extern int ShowWindow(nint window, int command);
    [DllImport(User)] private static extern int DestroyWindow(nint window);
    [DllImport(User)] private static extern nint GetForegroundWindow();
    [DllImport(User)] private static extern int GetMessageW(out Message message, nint window, uint first, uint last);
    [DllImport(User)] private static extern int TranslateMessage(in Message message);
    [DllImport(User)] private static extern nint DispatchMessageW(in Message message);
    [DllImport(User)] private static extern int PostMessageW(nint window, uint id, nint data, nint other);
    [DllImport(User, CharSet = CharSet.Unicode)] private static extern int SetWindowText(nint window, string text);

    [StructLayout(LayoutKind.Sequential)]
    private struct Message
    {
        internal nint Window;
        internal uint Id;
        internal nuint WParam;
        internal nint LParam;
        internal uint Time;
        internal int X, Y;
        internal uint Private;
    }

    private static nint Window(string type, string title, uint style, int x, int y, int width, int height,
        nint owner = 0, int id = 0)
    {
        nint handle = CreateWindowEx(owner == 0 ? 0x08000000u : 0, type, title, style, x, y, width, height, owner, id, 0, 0);
        return handle != 0 ? handle : throw new Win32Exception();
    }

    internal static void Run()
    {
        nint form = Window("#32770", "Orchard notes", 0x00CF0000, 30, 30, 440, 300);
        nint desk = Window("#32770", "Harbor notes", 0x00CF0000, 360, 170, 340, 225);
        try
        {
            Window("STATIC", "Station", 0x50000000, 16, 12, 230, 24, form, 100);
            Window("EDIT", "Orchard", 0x50810080, 16, 40, 300, 32, form, 101);
            var ticket = Window("BUTTON", "Ticket", 0x50010003, 16, 88, 155, 32, form, 102);
            Window("STATIC", "Harbor", 0x50000000, 16, 12, 160, 40, desk, 103);
            ShowWindow(form, 4);
            ShowWindow(desk, 4);
            Console.WriteLine("ready");
            _ = Task.Run(() =>
            {
                while (Console.ReadLine() is { } request)
                    PostMessageW(form, request == "rename" ? 0x8001u : 0x8002u, 0, 0);
                PostMessageW(form, 0x8003, 0, 0);
            });
            var delivered = new HashSet<uint>();
            while (GetMessageW(out var message, 0, 0, 0) > 0)
            {
                if (message.Id is 0x100 or 0x102 or 0x200 or 0x201 or 0x202 or 0x20a) delivered.Add(message.Id);
                if (message.Window == form && message.Id == 0x8003) break;
                if (message.Window == form && message.Id == 0x8001)
                    SetWindowText(ticket, "Season ticket");
                else if (message.Window == form && message.Id == 0x8002)
                    Console.WriteLine(System.Text.Json.JsonSerializer.Serialize(new { active = GetForegroundWindow() == form, delivered }));
                else
                {
                    TranslateMessage(message);
                    DispatchMessageW(message);
                }
            }
        }
        finally
        {
            DestroyWindow(desk);
            DestroyWindow(form);
        }
    }
}
