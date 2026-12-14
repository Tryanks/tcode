using System.Text.Json.Nodes;
using static Tcode.Host.McpInput;

namespace Tcode.Host;

internal static class McpComputerUse
{
    public const string Instructions =
        "These tools are the way to see and operate desktop app windows; do not script the pointer or " +
        "keyboard yourself (CGEvent, cliclick, AppleScript, SendInput), which takes over the user's own " +
        "mouse and focus. act_ui uses the app's accessibility actions first and otherwise delivers input to " +
        "the target app's own process or windows, so it can act on background windows without moving the " +
        "user's pointer or typing into the app they are using, and an agent cursor shows where each action " +
        "lands while Show agent cursor is on. Use find_roots → observe_ui, query the immutable cached state " +
        "with search_ui/expand_ui/inspect_ui, then act with act_ui (press, click, set_text, type_text, " +
        "keypress, scroll, drag, move_mouse to hover) and wait_for or observe again. Every @e ref belongs to " +
        "the state_id that produced it, so use each returned successor state instead of an older state. This " +
        "server handles desktop windows only; use the tcode_preview tools for web pages.";

    private static JsonObject UiAction() => Parameters(
        Need("action", Choices("press", "click", "set_text", "type_text", "keypress", "scroll", "drag", "move_mouse"),
            "Action to perform: press, click, set_text, type_text, keypress, scroll, drag, or move_mouse."),
        May("ref", Word, "State-scoped element reference to target, when the action targets an element."),
        May("x", Numeric, "Absolute screen x-coordinate, when targeting a coordinate."),
        May("y", Numeric, "Absolute screen y-coordinate, when targeting a coordinate."),
        May("text", Word, "Text to set or type for text-entry actions."),
        May("keys", Sequence(Word), "Key names or chord components for a keypress action."),
        May("scroll_x", Numeric, "Horizontal scroll delta for a scroll action."),
        May("scroll_y", Numeric, "Vertical scroll delta for a scroll action."),
        May("path", Sequence(Sequence(Numeric)), "Absolute screen points describing a drag path."),
        May("button", Choices("left", "right", "middle"), "Mouse button to use for click or drag actions."),
        May("click_count", Whole, "Number of clicks to issue for a click action."));

    private static JsonObject UiCondition() => Parameters(
        May("ref", Word, "State-scoped element reference the condition should match."),
        May("scope_ref", Word, "State-scoped ancestor reference that limits the search scope."),
        May("text", Word, "Text the matching element should contain."),
        May("role", Word, "Accessibility role the matching element should have."),
        May("value", Word, "Accessibility value the matching element should have."),
        May("until", Choices("present", "absent"), "Whether the matching element must become present or absent."),
        May("timeout_ms", Whole, "Maximum time to wait for the condition, in milliseconds."));

    public static IReadOnlyList<McpTool> Tools { get; } =
    [
        new("find_roots",
            "Find and rank desktop window roots, returning @rN references; call this before observe_ui when " +
            "the target is not the frontmost window. This server exposes desktop windows only, so use the " +
            "tcode_preview tools for web pages. On macOS, grant Accessibility for all tools and Screen " +
            "Recording for screenshots in Tcode Settings → Computer Use; Windows needs no permissions, and " +
            "other platforms are unsupported.",
            Parameters(
                May("text", Word, "Text to match against application and window titles."),
                May("app", Word, "Application name to match."),
                May("bundle_id", Word, "Application bundle identifier to match."),
                May("pid", Whole, "Process identifier to match."),
                May("kind", Choices("window", "dialog", "sheet", "menu", "popover"),
                    "Desktop root kind to match."))),
        new("observe_ui",
            "Observe a desktop root and return a folded outline, state_id, @e element refs, and a screenshot " +
            "when requested by the observation mode. Use find_roots → observe_ui, query that cached state " +
            "with search_ui/expand_ui/inspect_ui, then use act_ui/wait_for and observe again; those cached " +
            "queries do not touch the live UI. Every @e ref belongs to its producing state_id; observations " +
            "are immutable and kept in a bounded LRU (default 8), so an evicted state or a ref from another " +
            "state requires a fresh observe_ui. This server exposes desktop windows only, so use the " +
            "tcode_preview tools for web pages. On macOS, grant Accessibility for all tools and Screen " +
            "Recording for screenshots in Tcode Settings → Computer Use; Windows needs no permissions, and " +
            "other platforms are unsupported.",
            Parameters(
                May("root", Word, "Desktop root reference to observe; omitted selects the frontmost root."),
                May("mode", Choices("semantic", "visual", "fused"),
                    "Observation source: semantic, visual, or fused."))),
        new("search_ui",
            "Search and rank elements by text and accessibility role in an immutable cached state, without " +
            "touching the live UI. The ref and state_id must come from the same observe_ui result; an " +
            "evicted state needs a fresh observe_ui. Oversized results return a preview and continuation ref " +
            "for read_text.",
            Parameters(
                Need("state_id", Word, "Identifier of the cached UI state to search."),
                May("text", Word, "Text to rank against element names, values, and descriptions."),
                May("role", Word, "Accessibility role to match."))),
        new("expand_ui",
            "Expand local outline context around an @e element in an immutable cached state, without " +
            "touching the live UI. The ref and state_id must come from the same observe_ui result; an " +
            "evicted state needs a fresh observe_ui. Oversized results return a preview and continuation ref " +
            "for read_text.",
            Parameters(
                Need("state_id", Word, "Identifier of the cached UI state containing the element."),
                Need("ref", Word, "State-scoped element reference to expand."),
                May("depth", Whole, "Maximum descendant depth to include."))),
        new("inspect_ui",
            "Inspect an @e element's full accessibility attributes, frame, and supported actions in an " +
            "immutable cached state, without touching the live UI. The ref and state_id must come from the " +
            "same observe_ui result; an evicted state needs a fresh observe_ui. Oversized results return a " +
            "preview and continuation ref for read_text.",
            Parameters(
                Need("state_id", Word, "Identifier of the cached UI state containing the element."),
                Need("ref", Word, "State-scoped element reference to inspect."))),
        new("act_ui",
            "Execute a transaction of desktop input actions against an observed state, optionally using " +
            "expect to verify semantic success. Actions: press, click (button, click_count), set_text, " +
            "type_text, keypress, scroll, drag, and move_mouse to hover. Each step uses the element's " +
            "accessibility action (AX on macOS, UI Automation on Windows) when one fits and otherwise " +
            "delivers events to the target app's own process or windows, so it works on background windows, " +
            "never moves the user's pointer, and sends keys to the target app rather than whichever app the " +
            "user has focused; each step reports its delivery. When keys for type_text, keypress or " +
            "set_text's keyboard replacement cannot be delivered to the target app, the step fails, its " +
            "message says why, and its delivery is none. Hover that an app tracks from the real pointer may " +
            "not respond to move_mouse. Every @e ref must belong to the supplied state_id; an evicted state " +
            "or a ref from another state errors and requires a fresh observe_ui. A step whose target's live " +
            "role or title no longer matches the state fails and asks for a fresh observe_ui; a successful " +
            "call returns a successor state_id to use from then on. Results report worked/didnt/unknown per " +
            "step, stop at the first failure with stopped_at, and use expect as a postcondition rather than " +
            "treating event delivery as success. Input is refused when observe-only mode is enabled " +
            "(allow_input=false) in Settings → Computer Use, and oversized output returns a preview plus a " +
            "continuation ref for read_text.",
            Parameters(
                Need("state_id", Word, "Identifier of the cached UI state against which actions are resolved."),
                Need("actions", Sequence(UiAction()), "Ordered actions to execute as one transaction."),
                May("expect", UiCondition(), "Optional postcondition used to verify the transaction outcome."),
                May("immediate", Toggle,
                    "Deliver each action at once instead of after the on-screen agent cursor, which shows " +
                    "the user where the agent acts, reaches its point. Set only when the input's timing " +
                    "matters more than showing it."))),
        new("read_text",
            "Read a bounded page of long text from an @e element or from an @o continuation returned with an " +
            "oversized result. An @e ref requires the state_id that produced it; an @o ref retains its " +
            "owning state, and a mismatched owner or evicted ref errors. Continue with the returned ref and " +
            "next offset until eof.",
            Parameters(
                May("state_id", Word,
                    "Identifier of the cached UI state containing the text; omitted uses the owning state " +
                    "encoded by the continuation."),
                Need("ref", Word, "State-scoped element or continuation reference whose text should be read."),
                May("offset", Whole, "Byte offset at which to continue reading."))),
        new("wait_for",
            "After observe_ui, wait against that state for a text, role, value, or referenced UI element to " +
            "become present or absent. Every @e ref must belong to the supplied state_id; an evicted state " +
            "or a ref from another state errors and requires a fresh observe_ui. The call touches the live " +
            "UI and returns a successor state_id; reuse that instead of the old state, then observe again " +
            "after later UI changes. Oversized output returns a preview plus a continuation ref for " +
            "read_text.",
            Parameters(
                Need("state_id", Word, "Identifier of the cached UI state that scopes the condition."),
                May("ref", Word, "State-scoped element reference the condition should match."),
                May("scope_ref", Word, "State-scoped ancestor reference that limits the search scope."),
                May("text", Word, "Text the matching element should contain."),
                May("role", Word, "Accessibility role the matching element should have."),
                May("value", Word, "Accessibility value the matching element should have."),
                May("until", Choices("present", "absent"),
                    "Whether the matching element must become present or absent."),
                May("timeout_ms", Whole, "Maximum time to wait for the condition, in milliseconds.")))
    ];
}
