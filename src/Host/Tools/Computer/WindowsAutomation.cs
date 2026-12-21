using System.Globalization;
using System.Runtime.InteropServices;

namespace Tcode.Host.Computer;

[StructLayout(LayoutKind.Sequential)]
internal struct WindowRect
{
    public int Left, Top, Right, Bottom;
    public readonly Bounds Frame => new(Left, Top, Math.Max(0, Right - Left), Math.Max(0, Bottom - Top));
}

internal sealed unsafe partial class WindowsAutomation : IDisposable
{
    [LibraryImport("ole32.dll")]
    private static partial int CoInitializeEx(nint reserved, uint flags);

    [LibraryImport("ole32.dll")]
    private static partial void CoUninitialize();

    [LibraryImport("ole32.dll")]
    private static partial int CoCreateInstance(in Guid clsid, nint outer, uint context, in Guid iid, out nint result);

    [LibraryImport("user32.dll")]
    private static partial nint GetForegroundWindow();

    private readonly bool uninitialize;
    private readonly nint windowHandle;
    private readonly nint automation;
    private readonly nint walker;
    private readonly nint root;
    private int read;
    private readonly HashSet<nint> visiting = [];

    private readonly record struct Pattern(int Id, Guid Iid)
    {
        internal static readonly Pattern Invoke = new(10000, new("fb377fbe-8ea6-46d5-9c73-6499642d3059"));
        internal static readonly Pattern Value = new(10002, new("a94cd8b1-0844-4cd6-9d2d-640537ab39e9"));
        internal static readonly Pattern Range = new(10003, new("59213f4f-7346-49e5-b120-80555987a148"));
        internal static readonly Pattern Scroll = new(10004, new("88f4d42a-e881-459d-a77c-73bbbb7e02dc"));
        internal static readonly Pattern Expand = new(10005, new("619be086-1f4e-4ee4-bafa-210128738730"));
        internal static readonly Pattern Selection = new(10010, new("a8efa66a-0fda-421a-9194-38021f3578ea"));
        internal static readonly Pattern Text = new(10014, new("32eba289-3583-42c9-9c59-3b6d9a1e9b6a"));
        internal static readonly Pattern Toggle = new(10015, new("94cf8058-9b8d-4ab9-8bfd-4cd0a33c8c70"));
        internal static readonly Pattern ScrollItem = new(10017, new("b488300f-d015-4f19-9c29-bb595e3645ef"));
        internal static readonly Pattern Legacy = new(10018, new("828055ad-355b-4435-86d5-3b51c14a9b1b"));
    }

    private enum Property
    {
        Process = 20, ControlType = 21, Name = 23, Focused = 26, Enabled = 28, Help = 31,
        Password = 35, Window = 36, OffScreen = 38, Status = 42, Frame = 43
    }

    // IUIAutomation, IUIAutomationTreeWalker and IUIAutomationElement slots from UIAutomationClient.h, including IUnknown.
    private static nint Slot(nint instance, int index) => (*(nint**)instance)[index];

    private static void Release(nint instance)
    {
        if (instance != 0) ((delegate* unmanaged[Stdcall]<nint, uint>)Slot(instance, 2))(instance);
    }

    private static T Read<T>(nint instance, int index) where T : unmanaged
    {
        if (instance == 0) return default;
        T data = default;
        var getter = (delegate* unmanaged[Stdcall]<nint, void*, int>)Slot(instance, index);
        return getter(instance, &data) < 0 ? default : data;
    }

    private static T Read<T>(nint instance, Property property) where T : unmanaged => Read<T>(instance, (int)property);

    private static string TakeString(nint data)
    {
        if (data == 0) return "";
        try { return Marshal.PtrToStringBSTR(data); }
        finally { Marshal.FreeBSTR(data); }
    }

    private static string String(nint element, Property property) => TakeString(Read<nint>(element, property));

    private static nint Current(nint element, Pattern pattern)
    {
        var get = (delegate* unmanaged[Stdcall]<nint, int, Guid*, nint*, int>)Slot(element, 14);
        var iid = pattern.Iid;
        nint result = 0;
        return get(element, pattern.Id, &iid, &result) < 0 ? 0 : result;
    }

    private static bool Supported(nint element, Pattern pattern)
    {
        nint current = Current(element, pattern);
        Release(current);
        return current != 0;
    }

    private static nint Element(nint instance, int slot, nint argument, out int code)
    {
        var get = (delegate* unmanaged[Stdcall]<nint, nint, nint*, int>)Slot(instance, slot);
        nint result = 0;
        code = get(instance, argument, &result);
        return code < 0 ? 0 : result;
    }

    public WindowsAutomation(WindowRoot window)
    {
        windowHandle = window.Window;
        int hr = CoInitializeEx(0, 0);
        if (hr < 0 && hr != unchecked((int)0x80010106)) throw Failure("Cannot enter the COM apartment.", hr);
        uninitialize = hr >= 0;
        try
        {
            var cls = new Guid("ff48dba4-60ef-4201-aa87-54103eef594e");
            var iid = new Guid("30cbe57d-d9d0-452a-ab13-7ac5ac4825ee");
            hr = CoCreateInstance(cls, 0, 1, iid, out automation);
            if (hr < 0 || automation == 0) throw Failure("Cannot start Windows UI Automation.", hr);
            walker = Read<nint>(automation, 14);
            root = Element(automation, 6, window.Window, out hr);
            if (walker == 0 || root == 0) throw Failure("Cannot open the selected UI Automation window.", hr);
            if (Read<int>(root, Property.Process) != window.Pid) throw DesktopInput.Stale();
        }
        catch
        {
            Dispose();
            throw;
        }
    }

    private static ProtocolException Failure(string text, int hr)
        => new("observation_failed", $"{text} HRESULT 0x{hr:X8}.");

    private static string Role(int kind) => kind switch
    {
        50000 => "button", 50001 => "calendar", 50002 => "checkbox", 50003 => "combo_box",
        50004 => "text_field", 50005 => "link", 50006 => "image", 50007 or 50024 => "row",
        50008 => "list", 50009 => "menu", 50010 => "menu_bar", 50011 => "menu_item",
        50012 => "progress_indicator", 50013 => "radio_button", 50014 => "scroll_bar", 50015 => "slider",
        50016 => "incrementor", 50018 => "tab_group", 50019 => "tab", 50020 => "static_text",
        50021 or 50040 => "toolbar", 50022 => "help_tag", 50023 => "outline", 50027 => "value_indicator",
        50028 or 50036 => "table", 50029 => "cell", 50030 => "text_area", 50031 => "pop_up_button",
        50032 => "window", 50035 => "column", 50038 => "splitter", >= 50000 and <= 50040 => "group",
        _ => "unknown"
    };

    private static string Document(nint element)
    {
        var pattern = Current(element, Pattern.Text);
        if (pattern == 0) return "";
        nint range = Read<nint>(pattern, 7);
        try
        {
            if (range == 0) return "";
            var get = (delegate* unmanaged[Stdcall]<nint, int, nint*, int>)Slot(range, 12);
            nint data = 0;
            return get(range, 1_048_576, &data) < 0 ? "" : TakeString(data);
        }
        finally { Release(range); Release(pattern); }
    }

    private string Properties(nint element, string role, List<string> actions)
    {
        string value = "";
        bool press = Supported(element, Pattern.Invoke);
        foreach (var pattern in new[] { Pattern.Value, Pattern.Range, Pattern.Toggle, Pattern.Expand, Pattern.Selection, Pattern.Legacy })
        {
            var current = Current(element, pattern);
            if (current == 0) continue;
            try
            {
                if (pattern == Pattern.Value)
                {
                    value = TakeString(Read<nint>(current, 4));
                    if (Read<int>(current, 5) == 0) actions.Add("set_text");
                }
                else if (pattern == Pattern.Range)
                {
                    if (value.Length == 0) value = Read<double>(current, 4).ToString(CultureInfo.InvariantCulture);
                    if (Read<int>(current, 5) == 0)
                    {
                        if (!actions.Contains("set_text")) actions.Add("set_text");
                        actions.Add("set_value");
                    }
                }
                else if (pattern == Pattern.Toggle)
                {
                    if (value.Length == 0) value = Read<int>(current, 4) switch { 0 => "off", 1 => "on", _ => "indeterminate" };
                    actions.Add("toggle");
                    press = true;
                }
                else if (pattern == Pattern.Expand)
                {
                    if (value.Length == 0) value = Read<int>(current, 5) switch
                        { 0 => "collapsed", 1 => "expanded", 2 => "partially_expanded", _ => "leaf" };
                    actions.AddRange(["expand", "collapse"]);
                    press = true;
                }
                else if (pattern == Pattern.Selection)
                {
                    const int currentIsSelected = 6;
                    if (value.Length == 0) value = Read<int>(current, currentIsSelected) != 0 ? "true" : "false";
                    actions.Add("select");
                    press = true;
                }
                else
                {
                    if (value.Length == 0) value = TakeString(Read<nint>(current, 8));
                    press |= TakeString(Read<nint>(current, 15)).Length > 0;
                }
            }
            finally { Release(current); }
        }
        if (press) actions.Insert(0, "press");
        if (Supported(element, Pattern.Scroll)) actions.Add("scroll");
        if (Supported(element, Pattern.ScrollItem)) actions.Add("scroll_to_visible");
        if (role is "text_field" or "text_area")
        {
            if (value.Length == 0) return Document(element);
            if (value.Length >= 4095)
            {
                string document = Document(element);
                if (document.Length > value.Length && document.StartsWith(value, StringComparison.Ordinal))
                    return document;
                return WindowsDesktop.CompleteEditValue(windowHandle, Read<nint>(element, Property.Window), value);
            }
        }
        return value;
    }

    private UiNode Describe(nint element, int? index)
    {
        var frame = Read<WindowRect>(element, Property.Frame).Frame;
        string role = Role(Read<int>(element, Property.ControlType));
        bool hidden = Read<int>(element, Property.Password) != 0;
        var actions = new List<string>();
        string value = hidden ? "" : Properties(element, role, actions);
        string help = String(element, Property.Help);
        return new UiNode(role, frame)
        {
            NativeIndex = index, Title = String(element, Property.Name), Value = value,
            Description = help.Length == 0 ? String(element, Property.Status) : help,
            Actions = actions.ToArray(), Enabled = Read<int>(element, Property.Enabled) != 0,
            Focused = Read<int>(element, Property.Focused) != 0, Protected = hidden
        };
    }

    public UiNode Observe(CancellationToken cancel) => Visit(root, null, 0, cancel);

    private UiNode Visit(nint element, int? index, int depth, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var node = Describe(element, index);
        read++;
        if (node.Protected) return node;
        if (read >= UiNode.MaxNodes || depth >= UiNode.MaxDepth || !visiting.Add(element))
        {
            node.ChildrenOmitted = true;
            return node;
        }
        nint child = Element(walker, 4, element, out int code);
        int i = 0;
        try
        {
            while (child != 0 && read < UiNode.MaxNodes && i < UiNode.MaxChildren)
            {
                var descendant = Visit(child, i++, depth + 1, cancel);
                if (descendant.Children.Count > 0 || Read<int>(child, Property.OffScreen) == 0)
                    node.Children.Add(descendant);
                nint next = Element(walker, 6, child, out code);
                Release(child);
                child = next;
            }
            if (code < 0) node.ChildrenError = $"UI Automation reported 0x{code:X8}";
            node.ChildrenOmitted = child != 0;
        }
        finally
        {
            Release(child);
            visiting.Remove(element);
        }
        return node;
    }

    private nint Find(int[] path)
    {
        nint parent = root;
        try
        {
            foreach (int position in path)
            {
                nint child = Element(walker, 4, parent, out _);
                if (parent != root) Release(parent);
                parent = child;
                for (int i = 0; parent != 0 && i < position; i++)
                {
                    nint next = Element(walker, 6, parent, out _);
                    Release(parent);
                    parent = next;
                }
                if (parent == 0) throw DesktopInput.Stale();
            }
            return parent;
        }
        catch
        {
            if (parent != root) Release(parent);
            throw;
        }
    }

    private static bool Press(nint element)
    {
        foreach (var pattern in new[] { Pattern.Invoke, Pattern.Toggle, Pattern.Expand, Pattern.Selection, Pattern.Legacy })
        {
            nint current = Current(element, pattern);
            if (current == 0) continue;
            try
            {
                int slot = pattern == Pattern.Legacy || pattern == Pattern.Expand && Read<int>(current, 5) == 1 ? 4 : 3;
                var action = (delegate* unmanaged[Stdcall]<nint, int>)Slot(current, slot);
                if (action(current) >= 0) return true;
            }
            finally { Release(current); }
        }
        return false;
    }

    private static bool Set(nint element, string text)
    {
        nint value = Current(element, Pattern.Value);
        if (value != 0)
        {
            nint stringValue = Marshal.StringToBSTR(text);
            try
            {
                var apply = (delegate* unmanaged[Stdcall]<nint, nint, int>)Slot(value, 3);
                if (Read<int>(value, 5) == 0 && apply(value, stringValue) >= 0) return true;
            }
            finally { Marshal.FreeBSTR(stringValue); Release(value); }
        }
        if (!double.TryParse(text, CultureInfo.InvariantCulture, out var number) || !double.IsFinite(number)) return false;
        nint range = Current(element, Pattern.Range);
        if (range == 0) return false;
        try
        {
            var apply = (delegate* unmanaged[Stdcall]<nint, double, int>)Slot(range, 3);
            return Read<int>(range, 5) == 0 && apply(range, number) >= 0;
        }
        finally { Release(range); }
    }

    public ActionResult? Act(DesktopInput input, out nint targetWindow)
    {
        targetWindow = 0;
        if (input.Target == null) return null;
        nint element = Find(input.Target.Path);
        try
        {
            var live = Describe(element, null);
            input.RequireCurrent(live);
            targetWindow = Read<nint>(element, Property.Window);
            if (input.Kind == "press" || input is { Kind: "click", Button: "left", ClickCount: 1 })
            {
                if (Press(element)) return ActionResult.Done("The UI Automation press pattern succeeded.");
            }
            if (input.Kind == "set_text" && Set(element, input.Value))
                return ActionResult.Done("The UI Automation value pattern succeeded.");
            if (input.Kind is "set_text" or "type_text" or "keypress" && targetWindow == 0 && !live.Focused)
            {
                if (GetForegroundWindow() != windowHandle)
                    return ActionResult.Failed("The background control cannot accept keys without taking focus.");
                var focus = (delegate* unmanaged[Stdcall]<nint, int>)Slot(element, 3);
                if (focus(element) < 0) return ActionResult.Failed("The target rejected keyboard focus.");
            }
            return null;
        }
        finally { if (element != root) Release(element); }
    }

    public void Dispose()
    {
        Release(root);
        Release(walker);
        Release(automation);
        if (uninitialize) CoUninitialize();
    }
}
