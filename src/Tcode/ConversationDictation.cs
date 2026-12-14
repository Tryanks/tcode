using System.Globalization;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal sealed class DictationRange
{
    private string previous;
    private int start;
    private int length;

    internal DictationRange(string text, (int Anchor, int Caret) range)
    {
        previous = text;
        start = Math.Clamp(Math.Min(range.Anchor, range.Caret), 0, text.Length);
        length = Math.Clamp(Math.Max(range.Anchor, range.Caret), start, text.Length) - start;
    }

    internal (string Text, int Caret)? Revise(string current, string speech, bool settled)
    {
        if (current != previous)
        {
            int left = 0;
            while (left < Math.Min(previous.Length, current.Length) && previous[left] == current[left]) left++;
            int right = 0;
            while (right < Math.Min(previous.Length, current.Length) - left &&
                previous[^(right + 1)] == current[^(right + 1)]) right++;
            if (previous.Length - right <= start) start += current.Length - previous.Length;
            else if (left < start + length) return null;
        }
        previous = current[..start] + speech + current[(start + length)..];
        int caret = start + speech.Length;
        if (settled) start = caret;
        length = settled ? 0 : speech.Length;
        return (previous, caret);
    }
}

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
        private readonly Signal<float> level = new(0);
        private NativeDictationSession? session;
        private DictationRange? range;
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
                int side = Design.Compact ? 44 : 32;
                var button = Design.IconButton(status.Value == "" ? "mic" : "square", label, Toggle, 16, side)
                    .Enabled(() => !draft.Busy.Value).TestId("conversation-dictation");
                return status.Value switch
                {
                    "preparing" or "finishing" => Row(ProgressRing().Width(14).Height(14), button).AlignItems(Align.Center),
                    "ready" => Row(Spacer().Width(3).Height(() => 3 + level.Value * 20)
                        .CornerRadius(2).Background(Design.Blue), button).Gap(3).AlignItems(Align.Center),
                    _ => button
                };
            });
        }

        private void Toggle()
        {
            if (session != null)
            {
                if (status.Value == "finishing") Cancel();
                else Finish();
                return;
            }
            if (editor.IsComposing || owner.ViewOnly || host != owner.HostId || id != owner.SessionId ||
                Flag(owner.SessionStatus, "conversation_read_only")) return;
            var language = owner.language;
            if (language is null or "" or "system") language = CultureInfo.CurrentUICulture.Name;
            var locale = language.StartsWith("zh", StringComparison.OrdinalIgnoreCase) ? "zh-CN" :
                language.StartsWith("ja", StringComparison.OrdinalIgnoreCase) ? "ja-JP" : "en-US";
            range = new(draft.Text.Value, editor.Selection);
            status.Value = "preparing";
            try
            {
                NativeDictationSession? started = null;
                started = NativeDictationSession.Start(locale, next => owner.window.Post(next), evt =>
                {
                    if (started != session || Unmounted.IsCancellationRequested) return;
                    if (owner.HostId != host || id != owner.SessionId || owner.ViewOnly ||
                        Flag(owner.SessionStatus, "conversation_read_only")) { Cancel(); return; }
                    Receive(evt);
                });
                session = started;
                draft.FinishSpeech = FinishForSubmit;
                editor.Focus();
            }
            catch (Exception error) { Fail(error is NotSupportedException ? SpeechEventKind.Unavailable : SpeechEventKind.Error, error.Message); }
        }

        private void Cancel()
        {
            var capture = session;
            session = null;
            if (draft.FinishSpeech == FinishForSubmit) draft.FinishSpeech = null;
            submit = null;
            range = null;
            capture?.Dispose();
            status.Value = "";
            level.Value = 0;
        }

        private void Finish()
        {
            try { status.Value = "finishing"; session?.Finish(); }
            catch (Exception error) { Fail(SpeechEventKind.Error, error.Message); }
        }

        private void FinishForSubmit(bool steer)
        {
            submit ??= steer;
            if (status.Value != "finishing") Finish();
        }

        private void Fail(SpeechEventKind kind, string detail)
        {
            Cancel();
            if (kind == SpeechEventKind.Disabled && OperatingSystem.IsMacOS())
            {
                _ = OfferDictationSettings();
                return;
            }
            owner.Error = kind switch
            {
                SpeechEventKind.Denied => owner.L("composer.voice_permission"),
                SpeechEventKind.Unavailable => owner.L("composer.voice_unavailable"),
                _ => owner.L("composer.voice_error").Replace("%{error}", detail)
            };
        }

        private async Task OfferDictationSettings()
        {
            if (await Dialog.Show(owner.L("composer.voice_unavailable"), owner.L("composer.voice_enable_dictation"),
                owner.L("composer.voice_open_dictation_settings"), close: owner.L("settings.cancel")) != ContentDialogResult.Primary) return;
            try
            {
                if (!await UriLauncher.Open(new Uri("x-apple.systempreferences:com.apple.preference.keyboard?Dictation")))
                    owner.Error = owner.L("composer.voice_enable_dictation");
            }
            catch (Exception error) { owner.Error = error.Message; }
        }

        private void Receive(SpeechEvent evt)
        {
            switch (evt.Kind)
            {
                case SpeechEventKind.Ready:
                    if (status.Value == "preparing") status.Value = "ready";
                    break;
                case SpeechEventKind.Level:
                    level.Value = Math.Clamp(evt.Level, 0, 1);
                    break;
                case SpeechEventKind.Hypothesis: case SpeechEventKind.Phrase:
                    if (editor.IsComposing || range?.Revise(draft.Text.Value, evt.Text, evt.Kind == SpeechEventKind.Phrase) is not { } result)
                    {
                        Cancel();
                        return;
                    }
                    owner.UpdateMessageText(id, draft, result.Text);
                    owner.window.Post(() =>
                    {
                        if (editor.IsMounted && !editor.IsComposing && editor.Text == result.Text)
                            editor.Select(result.Caret, result.Caret);
                    });
                    break;
                case SpeechEventKind.Finished:
                    var steer = submit;
                    Cancel();
                    if (steer.HasValue) _ = owner.SubmitMessage(host, id, draft, steer.Value);
                    else owner.UpdateMessageText(id, draft, draft.Text.Value);
                    break;
                case SpeechEventKind.Cancelled:
                    Cancel();
                    break;
                default:
                    Fail(evt.Kind, evt.Text);
                    break;
            }
        }
    }
#endif
}
