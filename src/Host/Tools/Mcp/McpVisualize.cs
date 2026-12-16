using System.Text.Json.Nodes;
using static Tcode.Host.McpInput;

namespace Tcode.Host;

internal static class McpVisualize
{
    public const string Instructions =
        "Proactively call `tcode_visualize` (`visualize`) whenever a chart, metric dashboard, architecture " +
        "overview, comparison matrix, timeline, or visual explainer communicates clearer than prose or ASCII " +
        "art. Prefer standard Markdown tables for plain tables and Mermaid fences for simple node-edge " +
        "diagrams; use `visualize` for rich static layouts and custom inline SVG graphics. Do not announce " +
        "the tool or restate the visual in prose: focus text only on key takeaways or decisions. The tool's " +
        "own description says how to pass a page and how it should look.";

    public static IReadOnlyList<McpTool> Tools { get; } =
    [
        new("visualize",
            "Show a self-contained static HTML + CSS + inline SVG visual directly in this conversation " +
            "thread. It is drawn straight into the reply column, on the thread's own background, with no " +
            "frame, title bar or padding around it. Pass the page inline as `html`; that is how a visual is " +
            "shown. `path` is only for a page a script has already written to a file and that is too large " +
            "to repeat in the call, over about 100 KB; never write a file just to pass its path. Every " +
            "device showing the thread then reads that file from the host each time it shows the visual, " +
            "which is slower than an inline page and fails once the file is moved or deleted, so the file " +
            "must stay in place. Do not announce the tool or restate everything shown in the visual; keep " +
            "prose focused on what it helps the user see or decide. Use Markdown tables for simple tables " +
            "and Mermaid for simple node-edge graphs; use `visualize` for richer charts, metric dashboards, " +
            "architecture overviews, comparison matrices, timelines, and visual explainers. Layout: fluid " +
            "width (roughly 360px on phone to 720px on desktop), let content determine height (avoid `vh` " +
            "and `height: 100%`). Leave the outermost element with no background, border, banner title, " +
            "margin or padding: start with the content. Look: flat and quiet, like the app around it. Do not " +
            "draw cards: no box with its own background, border or shadow around a group of content, at any " +
            "level, and no padding or margin added to make one. Set groups apart with whitespace, a small " +
            "heading, or a 1px `var(--border)` rule between them, and let numbers, tables and charts sit " +
            "directly on the thread's background. Colour is for data (a chart series, a status), not " +
            "decoration: no decorative gradients, glows or heavy shadows, and text stays `var(--foreground)` " +
            "or `var(--muted-foreground)`. Prefer few sizes and weights, generous spacing, and alignment " +
            "over boxes inside boxes. Styling: Flexbox, CSS Grid (including `repeat(auto-fit, minmax(..., " +
            "1fr))`), tables, `light-dark()`, `color-mix()`, `@media (prefers-color-scheme)`, theme CSS " +
            "variables (`--background`, `--foreground`, `--card`, `--muted`, `--muted-foreground`, " +
            "`--border`, `--primary`, `--accent`, `--destructive`, `--success`, `--warning`, `--info`, " +
            "`--chart-1`..`--chart-6`, `--font-sans`, `--font-mono`, `--radius`), and inline `<svg " +
            "viewBox=\"...\">` (which also resolves `var(--...)` and `currentColor`). Static only: no " +
            "JavaScript and no external URLs.",
            Parameters(
                Need("title", Word,
                    "Short name of the visual. It is not drawn with the page; it names the call where the " +
                    "page cannot be shown."),
                May("html", Word,
                    "Self-contained static HTML fragment with optional `<style>` and inline `<svg>`: the way " +
                    "to pass a page. JavaScript and external URLs are not executed or fetched."),
                May("path", Word,
                    "Absolute path of an HTML file on the host, only for a page a script has already written " +
                    "and that is too large to repeat inline (over about 100 KB). Each device reads the file " +
                    "from the host every time it shows the visual, so leave the file in place; its contents " +
                    "are not returned to you. Ignored when `html` is given.")))
    ];
}
