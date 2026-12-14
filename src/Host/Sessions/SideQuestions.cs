using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private async Task<JsonObject> AskSideQuestion(HostCall call)
    {
        var r = Writable(call);
        var question = call.Args.Required("question").Trim();
        if (question.Length == 0) throw new ProtocolException("decode_error", "Enter a side question.");
        if (!Flag(Caps(r.Provider)["side_questions"]))
            throw Unavailable("This thread cannot take a side question.");
        if (r.PendingRewind != null || r.Applying != null || r.DispatchBlocked) throw Busy();
        ValidateTarget(r, false);
        ValidateSelection(r);
        string? space = call.Peer.SpaceId ?? (string?)r.Extras["turn_space"];
        if (!Allowed(r, space)) throw new ProtocolException("out_of_scope", "This operation is unavailable in this space.");
        // Match an existing process exactly. Never interrupt a turn or rebind a
        // shared session just to answer an auxiliary question.
        if (r.Process == null && r.Launch == null) Put(r.Extras, "turn_space", space);
        await EnsureStarted(r);
        if (!Alive(r)) throw Unanswered();
        host.CheckAccess(call, "command");
        long generation = r.Generation;
        var process = Live(r);
        if (process is not ISideQuestions source || r.BoundSpace != space || !Allowed(r, space) ||
            r.Binding?.Provider != r.Provider || r.Binding?.ProfileId != (string?)r.Meta["profile_id"] ||
            r.Binding?.Cwd != r.State.Cwd || process.ConfigurationChanged)
            throw Unavailable("This thread cannot take a side question with the current account.");
        process.RequireInputAllowed();
        using var pending = CancellationTokenSource.CreateLinkedTokenSource(call.Cancel, r.Lifetime?.Token ?? host.Stopping);
        SideAnswer answer;
        try
        {
            answer = await source.AskAsync(question, pending.Token);
        }
        catch (OperationCanceledException) when (call.Cancel.IsCancellationRequested) { throw; }
        catch (Exception e) when (pending.IsCancellationRequested || r.Process != process ||
                                  e is EndOfStreamException or ObjectDisposedException) { throw Unanswered(); }
        catch (Exception e) { throw new ProtocolException("side_question_failed", e.Message); }
        if (!Alive(r) || r.Generation != generation || r.Process != process || pending.IsCancellationRequested) throw Unanswered();
        host.CheckAccess(call, "command");
        if (Writable(call) != r || !Allowed(r, space)) throw Unanswered();
        return answer.Response();

        static ProtocolException Unanswered() => new("side_question_unanswered", "The provider stopped before it answered.");
    }
}
