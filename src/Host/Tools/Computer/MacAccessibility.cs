using System.Runtime.InteropServices;

namespace Tcode.Host.Computer;

internal sealed unsafe partial class MacDesktop
{
    [LibraryImport(Accessibility)] private static partial byte AXIsProcessTrusted();
    [LibraryImport(Accessibility)] private static partial nint AXUIElementCreateApplication(int pid);
    [LibraryImport(Accessibility)] private static partial int AXUIElementSetMessagingTimeout(nint app, float seconds);
    [LibraryImport(Accessibility)] private static partial int AXUIElementCopyAttributeValue(nint element, nint name, out nint value);
    [LibraryImport(Accessibility)] private static partial int AXUIElementGetAttributeValueCount(nint element, nint name, out nint count);
    [LibraryImport(Accessibility)] private static partial int AXUIElementCopyAttributeValues(nint element, nint name,
        nint index, nint count, out nint values);
    [LibraryImport(Accessibility)] private static partial int AXUIElementSetAttributeValue(nint element, nint name, nint value);
    [LibraryImport(Accessibility)] private static partial int AXUIElementCopyActionNames(nint element, out nint values);
    [LibraryImport(Accessibility)] private static partial int AXUIElementPerformAction(nint element, nint action);
    [LibraryImport(Accessibility)] private static partial nuint AXUIElementGetTypeID();
    [LibraryImport(Accessibility)] private static partial nuint AXValueGetTypeID();
    [LibraryImport(Accessibility)] private static partial byte AXValueGetValue(nint value, uint kind, out Point result);

    private static Owned Attribute(nint element, string field)
    {
        using var key = NativeText(field);
        return AXUIElementCopyAttributeValue(element, key.Handle, out var value) == 0 ? new(value) : default;
    }

    private static string Field(nint element, string field)
    {
        using var item = Attribute(element, field);
        return Value(item.Handle);
    }

    private static bool Set(nint element, string name, nint value)
    {
        using var key = NativeText(name);
        return AXUIElementSetAttributeValue(element, key.Handle, value) == 0;
    }

    private static Owned Children(nint element, int limit, out bool omitted, out string? error)
    {
        using var attribute = NativeText("AXChildren");
        omitted = false;
        error = null;
        int code = AXUIElementGetAttributeValueCount(element, attribute.Handle, out var count);
        if (code == 0 && count > 0)
        {
            omitted = count > limit;
            if (limit == 0) return default;
            code = AXUIElementCopyAttributeValues(element, attribute.Handle, 0, (nint)Math.Min((long)count, limit), out var list);
            if (code == 0) return new(list);
        }
        if (code is not (0 or -25205 or -25212)) error = $"Accessibility error {code}";
        return default;
    }

    private static Bounds ElementFrame(nint element)
    {
        using var position = Attribute(element, "AXPosition");
        using var size = Attribute(element, "AXSize");
        if (position.Handle == 0 || size.Handle == 0 || CFGetTypeID(position.Handle) != AXValueGetTypeID() ||
            CFGetTypeID(size.Handle) != AXValueGetTypeID() || AXValueGetValue(position.Handle, 1, out var point) == 0 ||
            AXValueGetValue(size.Handle, 2, out var dimensions) == 0) return default;
        var frame = new Bounds(point.X, point.Y, dimensions.X, dimensions.Y);
        return frame.HasArea ? frame : default;
    }

    private static Owned Window(WindowRoot root, bool observe)
    {
        if (AXIsProcessTrusted() == 0) throw new ProtocolException("accessibility_denied", "Grant Accessibility to Tcode.");
        using var app = new Owned(AXUIElementCreateApplication(root.Pid));
        if (app.Handle == 0) return default;
        AXUIElementSetMessagingTimeout(app.Handle, observe ? 2f : 0.25f);
        if (observe && new[] { "chrome", "chromium", "edge", "brave", "electron", "vscode" }.Any(key =>
            root.Bundle.Contains(key, StringComparison.OrdinalIgnoreCase)))
            Set(app.Handle, "AXManualAccessibility", Constants.True);
        using var windows = Attribute(app.Handle, "AXWindows");
        nint best = 0;
        double lowest = double.PositiveInfinity;
        int count = Math.Min(200, Count(windows.Handle));
        for (int i = 0; i < count; i++)
        {
            nint window = CFArrayGetValueAtIndex(windows.Handle, i);
            if (window == 0 || CFGetTypeID(window) != AXUIElementGetTypeID()) continue;
            if (long.TryParse(Field(window, "AXWindowNumber"), out long number) && number > 0)
            {
                if (number == root.Window) return new(CFRetain(window));
                continue;
            }
            string title = Field(window, "AXTitle");
            var frame = ElementFrame(window);
            if (!frame.HasArea) continue;
            var box = root.Frame;
            double distance = Math.Abs(frame.X - box.X) + Math.Abs(frame.Y - box.Y) +
                Math.Abs(frame.W - box.W) + Math.Abs(frame.H - box.H);
            if (distance > 32 && (title.Length == 0 || title != root.Title || !frame.Intersects(box))) continue;
            double score = distance + (title == root.Title ? 0 : 16);
            if (score < lowest) { best = window; lowest = score; }
            else if (score == lowest) best = 0;
        }
        return best != 0 ? new(CFRetain(best)) : default;
    }

    private static Owned RequiredWindow(WindowRoot root)
    {
        Verify(root);
        var window = Window(root, true);
        if (window.Handle == 0)
            throw new ProtocolException("root_not_found", "No unique accessibility window matched this root. Call find_roots again.");
        return window;
    }

    private static string[] Actions(nint element)
    {
        if (AXUIElementCopyActionNames(element, out var list) != 0 || list == 0) return [];
        using var actions = new Owned(list);
        var names = new List<string>();
        for (int i = 0; i < Count(actions.Handle); i++)
        {
            string name = Value(CFArrayGetValueAtIndex(actions.Handle, i));
            if (name.Length > 0) names.Add(name);
        }
        return names.ToArray();
    }

    private static UiNode Describe(nint element, int? index)
    {
        string role = Field(element, "AXRole");
        bool secure = Field(element, "AXSubrole") == "AXSecureTextField";
        string title = Field(element, "AXTitle");
        if (title.Length == 0) title = Field(element, "AXLabel");
        string description = new[] { "AXDescription", "AXHelp", "AXRoleDescription" }
            .Select(field => Field(element, field)).FirstOrDefault(s => s.Length > 0 && s != title) ?? "";
        return new UiNode(role, ElementFrame(element))
        {
            NativeIndex = index, Title = title, Description = description, Actions = secure ? [] : Actions(element),
            Value = secure ? "" : Field(element, "AXValue"), Enabled = Field(element, "AXEnabled") != "false",
            Focused = Field(element, "AXFocused") == "true", Protected = secure
        };
    }

    public UiNode Observe(WindowRoot root, CancellationToken cancel)
    {
        using var window = RequiredWindow(root);
        var ancestors = new List<nint>();
        int read = 0;
        UiNode Visit(nint element, int? index)
        {
            cancel.ThrowIfCancellationRequested();
            var node = Describe(element, index);
            read++;
            if (node.Protected) return node;
            if (ancestors.Count == UiNode.MaxDepth || read == UiNode.MaxNodes)
            {
                node.ChildrenOmitted = true;
                return node;
            }
            ancestors.Add(element);
            using var children = Children(element, Math.Min(UiNode.MaxNodes - read, UiNode.MaxChildren), out var omitted,
                out var error);
            node.ChildrenError = error;
            node.ChildrenOmitted = omitted;
            for (int i = 0; i < Count(children.Handle); i++)
            {
                if (read == UiNode.MaxNodes) { node.ChildrenOmitted = true; break; }
                var child = CFArrayGetValueAtIndex(children.Handle, i);
                if (child == 0 || CFGetTypeID(child) != AXUIElementGetTypeID() ||
                    ancestors.Any(ancestor => CFEqual(ancestor, child) != 0)) continue;
                node.Children.Add(Visit(child, i));
            }
            ancestors.RemoveAt(ancestors.Count - 1);
            return node;
        }
        return Visit(window.Handle, null);
    }

    private static Owned Target(nint window, DesktopInput action)
    {
        nint current = CFRetain(window);
        try
        {
            foreach (int index in action.Target!.Path)
            {
                using var children = Children(current, index + 1, out _, out _);
                if (Count(children.Handle) <= index) throw DesktopInput.Stale();
                var child = CFArrayGetValueAtIndex(children.Handle, index);
                if (child == 0 || CFGetTypeID(child) != AXUIElementGetTypeID()) throw DesktopInput.Stale();
                CFRelease(current);
                current = CFRetain(child);
            }
            action.RequireCurrent(Describe(current, null));
            return new(current);
        }
        catch
        {
            CFRelease(current);
            throw;
        }
    }

    private static ActionResult? Semantic(WindowRoot root, DesktopInput action)
    {
        if (action.Target == null) return null;
        using var window = RequiredWindow(root);
        using var target = Target(window.Handle, action);
        if (action.Kind is "press" || action is { Kind: "click", Button: "left", ClickCount: 1 })
        {
            using var press = NativeText("AXPress");
            if (AXUIElementPerformAction(target.Handle, press.Handle) == 0)
                return ActionResult.Done("Accessibility performed AXPress.");
        }
        if (action.Kind == "set_text")
        {
            using var text = NativeText(action.Value);
            if (Set(target.Handle, "AXValue", text.Handle)) return ActionResult.Done("Accessibility set the value.");
        }
        if (action.Kind is "set_text" or "type_text" or "keypress" &&
            Field(target.Handle, "AXFocused") != "true" && !Set(target.Handle, "AXFocused", Constants.True))
            return ActionResult.Failed("The target rejected keyboard focus.");
        return null;
    }
}
