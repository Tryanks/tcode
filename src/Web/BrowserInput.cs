using System.Runtime.InteropServices.JavaScript;

namespace Tcode;

internal static partial class BrowserInput
{
    private sealed record Tap(JSObject Input, int Pointer, double X, double Y, double Start);

    private static Tap? pending;
    private static bool composing;

    [JSImport("globalThis.document.addEventListener")]
    private static partial void Listen(string type, [JSMarshalAs<JSType.Function<JSType.Object>>] Action<JSObject> action, bool capture);
    [JSImport("globalThis.Event.prototype.preventDefault.call")]
    private static partial void PreventDefault(JSObject evt);
    [JSImport("globalThis.HTMLElement.prototype.blur.call")]
    private static partial void Blur(JSObject input);
    [JSImport("globalThis.HTMLElement.prototype.focus.call")]
    private static partial void Focus(JSObject input);
    [JSImport("globalThis.Object.is")]
    private static partial bool Same(JSObject? left, JSObject? right);

    internal static void Install()
    {
        Listen("compositionstart", _ => { composing = true; pending = null; }, true);
        Listen("compositionend", _ => composing = false, true);
        Listen("pointerdown", BeginTap, true);
        Listen("pointerup", CompleteTap, false);
        Listen("pointercancel", _ => pending = null, true);
        foreach (string type in new[] { "mousedown", "mouseup", "auxclick" })
            Listen(type, SuppressMiddlePaste, true);
    }

    private static void SuppressMiddlePaste(JSObject evt)
    {
        if (evt.GetPropertyAsInt32("button") == 1) PreventDefault(evt);
    }

    private static JSObject Document => JSHost.GlobalThis.GetPropertyAsJSObject("document")!;

    private static bool KeyboardDismissed()
    {
        var viewport = JSHost.GlobalThis.GetPropertyAsJSObject("visualViewport");
        var root = Document.GetPropertyAsJSObject("documentElement");
        return viewport != null && root != null && Math.Abs(viewport.GetPropertyAsDouble("scale") - 1) < .001 &&
            Math.Abs(viewport.GetPropertyAsDouble("height") - root.GetPropertyAsDouble("clientHeight")) < 1 &&
            Math.Abs(viewport.GetPropertyAsDouble("width") - root.GetPropertyAsDouble("clientWidth")) < 1;
    }

    private static void BeginTap(JSObject evt)
    {
        pending = null;
        if (composing || !evt.GetPropertyAsBoolean("isTrusted") || evt.GetPropertyAsString("pointerType") != "touch" ||
            !evt.GetPropertyAsBoolean("isPrimary") || !KeyboardDismissed()) return;
        var input = Document.GetPropertyAsJSObject("activeElement");
        if (input?.GetPropertyAsString("tagName") != "TEXTAREA" || input.GetPropertyAsBoolean("readOnly")) return;
        if (input.GetPropertyAsDouble("clientWidth") > 1 && !Same(evt.GetPropertyAsJSObject("target"), input)) return;
        pending = new(input, evt.GetPropertyAsInt32("pointerId"), evt.GetPropertyAsDouble("clientX"),
            evt.GetPropertyAsDouble("clientY"), evt.GetPropertyAsDouble("timeStamp"));
    }

    private static void CompleteTap(JSObject evt)
    {
        var tap = pending;
        pending = null;
        if (tap == null || composing || !evt.GetPropertyAsBoolean("isTrusted") ||
            tap.Pointer != evt.GetPropertyAsInt32("pointerId") || evt.GetPropertyAsDouble("timeStamp") - tap.Start > 500 ||
            Math.Abs(evt.GetPropertyAsDouble("clientX") - tap.X) > 8 || Math.Abs(evt.GetPropertyAsDouble("clientY") - tap.Y) > 8 ||
            !Same(tap.Input, Document.GetPropertyAsJSObject("activeElement")) || !KeyboardDismissed()) return;
        Blur(tap.Input);
        if (tap.Input.GetPropertyAsBoolean("isConnected") && Same(Document.GetPropertyAsJSObject("activeElement"),
                Document.GetPropertyAsJSObject("body"))) Focus(tap.Input);
    }
}
