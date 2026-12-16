using System.Text.Json.Nodes;
using static Tcode.Host.McpInput;

namespace Tcode.Host;

internal static class McpPreview
{
    public const string Instructions =
        "Drive the Tcode embedded preview browser: open/navigate URLs, inspect and automate the page, resize " +
        "its canvas, press keys, scroll, wait for page conditions, and capture screenshots. For browser " +
        "work, call preview_status first and preview_open when no automation-capable preview is attached; " +
        "use another browser only if preview_open explicitly reports unsupported or unavailable.";

    public static IReadOnlyList<McpTool> Tools { get; } =
    [
        new("preview_open",
            "Open the Tcode preview browser, optionally at a URL, and return its status. For browser work, " +
            "call preview_status first and call preview_open if no automation-capable preview is attached " +
            "before concluding the browser is unavailable. Do not fall back to Chrome, Playwright, or " +
            "another browser merely because the preview is initially closed or a first call fails; fall back " +
            "only when preview_open explicitly reports unsupported or unavailable.",
            Parameters(
                May("url", Word, "URL to load. When omitted, the tool just shows the current webview."))),
        new("preview_navigate",
            "Navigate the Tcode preview browser to a URL and return its status.",
            Parameters(
                Need("url", Word, "Absolute URL (or `localhost:PORT`) to navigate the preview to."))),
        new("preview_status",
            "Report the preview browser's current URL, title, and loading state; call this first for browser " +
            "work. If no automation-capable preview is attached, call preview_open before concluding the " +
            "browser is unavailable. Do not fall back to Chrome, Playwright, or another browser merely " +
            "because the preview is initially closed or a first call fails; fall back only when preview_open " +
            "explicitly reports unsupported or unavailable. Includes load_error with the platform error when " +
            "the last navigation failed, e.g. an untrusted certificate, and the console messages since the " +
            "page last navigated: counts, with the latest errors, each marked engine or script by where it " +
            "was recorded.",
            Parameters()),
        new("preview_evaluate",
            "Evaluate a JavaScript expression in the preview page and return its value.",
            Parameters(
                Need("js", Word, "A JS expression; its value is returned (must be JSON-serializable)."))),
        new("preview_click",
            "Click an element in the preview page: its ref from preview_snapshot, or the first match of a " +
            "CSS selector.",
            Parameters(
                May("ref", Word, "The element's ref from preview_snapshot, such as `e7`."),
                May("selector", Word, "A CSS selector, whose first match is used, instead of a ref."))),
        new("preview_type",
            "Type text into a field in the preview page: its ref from preview_snapshot, or the first match " +
            "of a CSS selector.",
            Parameters(
                May("ref", Word, "The field's ref from preview_snapshot, such as `e7`."),
                May("selector", Word, "A CSS selector, whose first match is used, instead of a ref."),
                Need("text", Word, "Text to set as the field's value."))),
        new("preview_resize",
            "Resize the preview canvas. mode is fill or fixed. Fixed mode accepts width/height or one " +
            "preset: iphone-se, iphone-xr, iphone-12-pro, iphone-14-pro-max, pixel-7, galaxy-s20-ultra, " +
            "ipad-mini, ipad-air, ipad-pro-12-9, surface-pro-7.",
            Parameters(
                Need("mode", Word,
                    "Canvas mode: `fill` uses the whole panel; `fixed` uses a device-sized canvas."),
                May("width", Whole, "Fixed canvas width in CSS pixels."),
                May("height", Whole, "Fixed canvas height in CSS pixels."),
                May("preset", Word, "Named device preset, as an alternative to width and height."),
                May("orientation", Word, "`portrait` (default) or `landscape`."))),
        new("preview_press",
            "Press a key in the preview page, optionally with Alt, Control, Meta, or Shift modifiers.",
            Parameters(
                Need("key", Word, "A `KeyboardEvent.key` value such as `Enter`, `Escape`, `Tab`, `a`, or `F5`."),
                May("modifiers", Sequence(Word), "Zero or more of `Alt`, `Control`, `Meta`, and `Shift`."))),
        new("preview_scroll",
            "Scroll the preview window, or a container by its ref from preview_snapshot or a CSS selector, " +
            "by deltaX and deltaY.",
            Parameters(
                May("deltaX", Numeric, "Horizontal scroll delta in CSS pixels."),
                May("deltaY", Numeric, "Vertical scroll delta in CSS pixels."),
                May("ref", Word,
                    "A scroll container's ref from preview_snapshot; with neither ref nor selector the " +
                    "window scrolls."),
                May("selector", Word, "A scroll container's CSS selector."))),
        new("preview_wait_for",
            "Wait for a selector, document-text substring, and/or URL substring in the preview page; the " +
            "wait follows the page across navigations and ends early when a load fails.",
            Parameters(
                May("selector", Word, "CSS selector that must match an element."),
                May("text", Word, "Substring that must appear in the document text."),
                May("urlIncludes", Word, "Substring that must appear in the current URL."),
                May("timeoutMs", Whole, "Maximum wait in milliseconds (default 15000)."))),
        new("preview_snapshot",
            "Snapshot the preview page as an accessibility outline: one line per element, `@e7 button " +
            "\"Save\"`, with its value and state; same-origin frames and open shadow roots inline. Act on " +
            "elements by their ref (`e7`). Refs last for the document; after the user acts on the page, take " +
            "a new snapshot.",
            Parameters()),
        new("preview_screenshot",
            "Capture a PNG of the preview page: what is on screen, one element by its ref from " +
            "preview_snapshot, or with fullPage the whole document. A kind of picture this client's browser " +
            "cannot take is refused with the reason.",
            Parameters(
                May("ref", Word, "An element's ref from preview_snapshot, to capture only it."),
                May("fullPage", Toggle, "Capture the whole document, beyond what is on screen.")))
    ];
}
