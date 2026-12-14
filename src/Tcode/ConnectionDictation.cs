#if !TCODE_BROWSER && !ANDROID
#if TCODE_WINDOWS
using System.Globalization;
using System.Speech.Recognition;
#endif

namespace Tcode;

internal enum SpeechEventKind { Ready, Hypothesis, Phrase, Level, Finished, Cancelled, Denied, Unavailable, Disabled, Error }
internal readonly record struct SpeechEvent(SpeechEventKind Kind, string Text = "", float Level = 0);

internal abstract class NativeDictationSession(Action<Action> dispatch, Action<SpeechEvent> receive) : IDisposable
{
    private int disposed;
    private static int recording;

    internal static NativeDictationSession Start(string locale, Action<Action> dispatch, Action<SpeechEvent> receive)
    {
        NativeDictationSession session;
#if TCODE_WINDOWS
        if (OperatingSystem.IsWindows()) session = new WindowsDictation(dispatch, receive);
        else
#endif
        if (OperatingSystem.IsMacOS() || OperatingSystem.IsIOS()) session = new AppleDictation(dispatch, receive);
        else throw new PlatformNotSupportedException();
        if (Interlocked.CompareExchange(ref recording, 1, 0) != 0) throw new NotSupportedException();
        try { session.Begin(locale); }
        catch
        {
            session.Dispose();
            throw;
        }
        return session;
    }

    protected void Post(Action action)
    {
        if (Volatile.Read(ref disposed) != 0) return;
        dispatch(() =>
        {
            if (Volatile.Read(ref disposed) != 0) return;
            try { action(); }
            catch (Exception error) { receive(new(SpeechEventKind.Error, error.Message)); }
        });
    }

    protected void Emit(SpeechEvent message) => Post(() => receive(message));

    protected abstract void Begin(string locale);
    protected abstract void End();
    internal abstract void Finish();

    public void Dispose()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        try { End(); }
        finally { Interlocked.Exchange(ref recording, 0); }
    }
}

#if TCODE_WINDOWS
[System.Runtime.Versioning.SupportedOSPlatform("windows")]
internal sealed class WindowsDictation(Action<Action> dispatch, Action<SpeechEvent> receive) : NativeDictationSession(dispatch, receive)
{
    private SpeechRecognitionEngine? engine;
    private string separator = "";
    private bool separate;

    protected override void Begin(string locale)
    {
        var requested = CultureInfo.GetCultureInfo(locale);
        var installed = SpeechRecognitionEngine.InstalledRecognizers();
        var recognizer = installed.FirstOrDefault(r => r.Culture.Name == requested.Name) ??
            installed.FirstOrDefault(r => r.Culture.TwoLetterISOLanguageName == requested.TwoLetterISOLanguageName)
            ?? throw new NotSupportedException();
        separator = requested.TwoLetterISOLanguageName is "zh" or "ja" ? "" : " ";
        engine = new SpeechRecognitionEngine(recognizer);
        engine.LoadGrammar(new DictationGrammar());
        engine.InitialSilenceTimeout = TimeSpan.FromMinutes(10);
        engine.SpeechHypothesized += Hypothesis;
        engine.SpeechRecognized += Recognized;
        engine.AudioLevelUpdated += Level;
        engine.RecognizeCompleted += Completed;
        try
        {
            engine.SetInputToDefaultAudioDevice();
            engine.RecognizeAsync(RecognizeMode.Multiple);
            Emit(new(SpeechEventKind.Ready));
        }
        catch (UnauthorizedAccessException) { Emit(new(SpeechEventKind.Denied)); }
    }

    private string Format(string text) => separate && text.Length != 0 ? separator + text : text;

    private void Hypothesis(object? sender, SpeechHypothesizedEventArgs args) =>
        Emit(new(SpeechEventKind.Hypothesis, Format(args.Result.Text)));

    private void Recognized(object? sender, SpeechRecognizedEventArgs args)
    {
        if (args.Result.Text.Length == 0) return;
        Emit(new(SpeechEventKind.Phrase, Format(args.Result.Text)));
        separate = true;
    }

    private void Level(object? sender, AudioLevelUpdatedEventArgs args) =>
        Emit(new(SpeechEventKind.Level, Level: args.AudioLevel / 100f));

    private void Completed(object? sender, RecognizeCompletedEventArgs args) =>
        Emit(args.Error != null ? new(SpeechEventKind.Error, args.Error.Message)
            : new(args.Cancelled ? SpeechEventKind.Cancelled : SpeechEventKind.Finished));

    internal override void Finish() => engine?.RecognizeAsyncStop();

    protected override void End()
    {
        if (engine == null) return;
        engine.SpeechHypothesized -= Hypothesis;
        engine.SpeechRecognized -= Recognized;
        engine.AudioLevelUpdated -= Level;
        engine.RecognizeCompleted -= Completed;
        engine.Dispose();
        engine = null;
    }
}
#endif
#endif
