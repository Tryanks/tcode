using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
#if !TCODE_BROWSER && !IOS && !ANDROID
using System.Diagnostics;
#endif

namespace Tcode;

public sealed partial class Workspace
{
    private Node VoiceInput(TextEditorNode editor, string host, string id, MessageDraft draft)
    {
#if !TCODE_BROWSER && !ANDROID
        if (OperatingSystem.IsWindows() || OperatingSystem.IsMacOS() || OperatingSystem.IsIOS())
            return new VoiceControl(this, editor, host, id, draft);
#endif
        return Row();
    }

#if !TCODE_BROWSER && !ANDROID
    private sealed class VoiceControl(Workspace owner, TextEditorNode editor, string host, string id, MessageDraft draft) : Component
    {
        private readonly Signal<string> status = new("");
        private NativeDictationSession? session;
        private string previous = "", hypothesis = "";
        private int insertion;
        private bool? submit;

        protected override Node Build()
        {
            Unmounted.Register(Cancel);
            return Dynamic(() =>
            {
                string label = owner.L(status.Value switch
                {
                    "preparing" => "composer.voice_preparing", "ready" => "composer.voice_stop",
                    "finishing" => "composer.voice_stop_waiting", _ => "composer.voice_start"
                });
                return Fuju.Fluent.FluentUI.SubtleButton(status.Value == "" ? "◉" : "■", Toggle)
                    .AccessibleName(label).ToolTip(label).Width(32).TestId("conversation-dictation");
            });
        }

        private void Toggle()
        {
            if (session == null)
            {
                var language = owner.language;
                if (language is null or "" or "system") language = CultureInfo.CurrentUICulture.Name;
                var locale = language.StartsWith("zh", StringComparison.OrdinalIgnoreCase) ? "zh-CN" :
                    language.StartsWith("ja", StringComparison.OrdinalIgnoreCase) ? "ja-JP" : "en-US";
                try
                {
                    var (anchor, caret) = editor.Selection;
                    previous = draft.Text.Value;
                    insertion = Math.Clamp(Math.Min(anchor, caret), 0, previous.Length);
                    hypothesis = previous[insertion..Math.Clamp(Math.Max(anchor, caret), insertion, previous.Length)];
                    status.Value = "preparing";
                    NativeDictationSession? started = null;
                    started = NativeDictationSession.Start(locale, evt => owner.window.Post(() =>
                    {
                        if (started != session || Unmounted.IsCancellationRequested || id != owner.SessionId) return;
                        Receive(evt);
                    }));
                    session = started;
                    draft.FinishSpeech = FinishForSubmit;
                }
                catch (Exception error) { Cancel(); owner.Error = error.Message; }
            }
            else if (status.Value == "finishing") Cancel();
            else Finish();
        }

        private void Cancel()
        {
            var capture = session;
            session = null;
            draft.FinishSpeech = null;
            submit = null;
            capture?.Dispose();
            status.Value = "";
        }

        private void Finish()
        {
            try { status.Value = "finishing"; session?.Finish(); }
            catch (Exception error) { Cancel(); owner.Error = error.Message; }
        }

        private void FinishForSubmit(bool steer)
        {
            submit = steer;
            if (status.Value != "finishing") Finish();
        }

        private void Receive(JsonNode evt)
        {
            switch (Field(evt, "type"))
            {
                case "ready":
                    if (status.Value == "preparing") status.Value = "ready";
                    break;
                case "hypothesis": case "phrase":
                    if (!WriteTranscript(Field(evt, "text"), Field(evt, "type") == "phrase")) Cancel();
                    break;
                case "error":
                    Cancel();
                    owner.Error = owner.L("composer.voice_error").Replace("%{error}", Field(evt, "message"));
                    break;
                case "finished":
                    var steer = submit;
                    Cancel();
                    if (steer.HasValue) _ = owner.SubmitMessage(host, id, draft, steer.Value);
                    break;
            }
        }

        private bool WriteTranscript(string text, bool final)
        {
            var current = draft.Text.Value;
            // An edit before the dictated range shifts it. An edit inside it belongs to the writer.
            if (current != previous)
            {
                int left = 0;
                while (left < Math.Min(previous.Length, current.Length) && previous[left] == current[left]) left++;
                int right = 0;
                while (right < Math.Min(previous.Length, current.Length) - left &&
                    previous[^(right + 1)] == current[^(right + 1)]) right++;
                if (previous.Length - right <= insertion) insertion += current.Length - previous.Length;
                else if (left < insertion + hypothesis.Length) return false;
            }
            if (final && text.Length == 0) text = hypothesis;
            previous = current[..insertion] + text + current[(insertion + hypothesis.Length)..];
            owner.UpdateMessageText(id, draft, previous);
            hypothesis = final ? "" : text;
            if (final) insertion += text.Length;
            return true;
        }
    }
#endif
}

#if !TCODE_BROWSER && !IOS && !ANDROID
internal sealed partial class Connection
{
    internal static Process StartDictation(string locale) => Launch("--dictate", locale);
}

internal sealed class NativeDictationSession : IDisposable
{
    private readonly Process child;
    private int stopped;

    private NativeDictationSession(Process child) => this.child = child;

    internal static NativeDictationSession Start(string locale, Action<JsonNode> onEvent)
    {
        var session = new NativeDictationSession(Connection.StartDictation(locale));
        _ = session.ReadEvents(onEvent);
        return session;
    }

    private async Task ReadEvents(Action<JsonNode> onEvent)
    {
        try
        {
            var diagnostic = child.StandardError.ReadToEndAsync();
            while (await child.StandardOutput.ReadLineAsync().ConfigureAwait(false) is { } line)
            {
                if (JsonNode.Parse(line) is not { } evt) continue;
                onEvent(evt);
                if ((string?)evt["type"] is "finished" or "error") return;
            }
            var why = (await diagnostic.ConfigureAwait(false)).Trim();
            if (Volatile.Read(ref stopped) == 0) throw new IOException(why.Length == 0 ? "Dictation session closed." : why);
        }
        catch (Exception error)
        {
            if (Volatile.Read(ref stopped) == 0)
                onEvent(new JsonObject { ["type"] = "error", ["message"] = error.Message });
        }
        finally
        {
            await child.WaitForExitAsync().ConfigureAwait(false);
            child.Dispose();
        }
    }

    internal void Finish() => child.StandardInput.Close();

    public void Dispose()
    {
        if (Interlocked.Exchange(ref stopped, 1) != 0) return;
        try { if (!child.HasExited) child.Kill(); }
        catch (InvalidOperationException) { }
        catch (System.ComponentModel.Win32Exception) { }
    }
}
#endif
