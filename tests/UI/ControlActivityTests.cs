using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class ControlActivityTests
{
    [TestMethod]
    public void TheActivityPageFiltersBothEndsOfAnActionAndOpensTheTarget()
    {
        var log = new JsonArray();
        for (int index = 0; index < 53; index++)
        {
            bool input = index == 0;
            log.Add(new JsonObject
            {
                ["at"] = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() - 1000 * index,
                ["target_thread_id"] = input ? "hidden" : "b",
                ["target_title"] = input ? "Closed project" : "South",
                ["action"] = new JsonObject
                {
                    ["actor_thread_id"] = "a", ["actor_title"] = "North",
                    ["action"] = input ? "terminal_input" : "rename",
                    ["detail"] = input ? "private input" : "Route " + index
                }
            });
        }
        using var ui = new ThreadSidebar(new Size(1280, 900), log);
        ui.Ready();
        var app = ui.App;
        void Press(string id)
        {
            ui.Wait(() => ui.Has(id));
            var control = app.FindByTestId(id);
            Scroller.BringIntoView(control);
            app.RunUntilIdle();
            app.Click(control);
        }
        void Select(string filter, string choice)
        {
            Press("activity-" + filter);
            ui.Wait(() => app.FindAllAccessible(SemanticRole.ListBoxOption).Any(item => item.Name == choice));
            app.Click(app.FindByRole(SemanticRole.ListBoxOption, choice));
            app.RunUntilIdle();
        }
        ui.Shell.Page = "settings";
        Press("settings-nav-control");
        ui.Wait(() => ui.Has("activity-row-49"));
        Assert.IsFalse(ui.Has("activity-row-50"));
        Assert.IsFalse(ui.TextStarts("by North · private input"));
        Press("activity-more");
        ui.Wait(() => ui.Text("by North · Route 52"));
        Select("thread", "South");
        ui.Wait(() => ui.Has("activity-row-49") && !ui.Has("activity-row-50"));
        Select("kind", "type into a terminal");
        ui.Wait(() => ui.Text("No activity matches these filters."));
        Select("thread", "North");
        ui.Wait(() => ui.Has("activity-row-0"));
        Assert.IsFalse(ui.Has("activity-row-1"));
        Select("kind", "rename");
        ui.Wait(() => ui.Has("activity-row-49"));
        Press("activity-row-0");
        ui.Wait(() => ui.Title("South"));
    }
}
