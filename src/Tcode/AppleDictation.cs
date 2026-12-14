#if !TCODE_BROWSER && !ANDROID
using System.Collections.Concurrent;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Text;

namespace Tcode;

internal sealed unsafe partial class AppleDictation(Action<Action> dispatch, Action<SpeechEvent> receive)
    : NativeDictationSession(dispatch, receive)
{
    private const string ObjC = "/usr/lib/libobjc.A.dylib";

    [LibraryImport(ObjC, EntryPoint = "objc_getClass", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Class(string name);
    [LibraryImport(ObjC, EntryPoint = "sel_registerName", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint Sel(string selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Send(nint target, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Send(nint target, nint selector, nint arg);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Send(nint target, nint selector, nint first, nint second);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial byte Flag(nint target, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial void Set(nint target, nint selector, byte flag);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial double Rate(nint target, nint selector);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial void Install(nint target, nint selector, nuint bus, uint frames, nint format, Block* tap);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial byte StartEngine(nint target, nint selector, out nint error);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial byte SetCategory(nint target, nint selector, nint category, nint mode, nuint options, out nint error);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial byte SetActive(nint target, nint selector, byte active, nuint options, out nint error);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend")]
    private static partial nint Observe(nint center, nint selector, nint name, nint sender, nint queue, Block* callback);
    [LibraryImport(ObjC, EntryPoint = "objc_msgSend", StringMarshalling = StringMarshalling.Utf8)]
    private static partial nint String(nint target, nint selector, string text);

    private static nint NSString(string text) => String(Class("NSString"), Sel("stringWithUTF8String:"), text);
    private static string Text(nint value) => Marshal.PtrToStringUTF8(Send(value, Sel("UTF8String"))) ?? "";

    [StructLayout(LayoutKind.Sequential)]
    private readonly struct Block(nint callback, nint descriptor, long owner)
    {
        public readonly nint Isa = Blocks.Stack;
        public readonly int Flags = 1 << 30;
        public readonly int Reserved = 0;
        public readonly nint Callback = callback;
        public readonly nint Descriptor = descriptor;
        public readonly long Owner = owner;
    }

    private static class Blocks
    {
        internal static readonly nint Stack = NativeLibrary.GetExport(NativeLibrary.Load("/usr/lib/libSystem.B.dylib"), "_NSConcreteStackBlock");
        internal static readonly nint Authorization = Descriptor("v16@?0q8");
        internal static readonly nint Permission = Descriptor("v12@?0B8");
        internal static readonly nint Data = Descriptor("v24@?0@8@16");
        internal static readonly nint Notification = Descriptor("v16@?0@8");

        private static nint Descriptor(string signature)
        {
            var storage = (nint*)RuntimeHelpers.AllocateTypeAssociatedMemory(typeof(AppleDictation),
                3 * sizeof(nint) + signature.Length + 1);
            storage[0] = 0;
            storage[1] = sizeof(Block);
            storage[2] = (nint)(storage + 3);
            Encoding.ASCII.GetBytes(signature + '\0', new Span<byte>(storage + 3, signature.Length + 1));
            return (nint)storage;
        }
    }

    private static readonly ConcurrentDictionary<long, AppleDictation> Active = new();
    private static long nextId;
    private readonly long id = Interlocked.Increment(ref nextId);
    private readonly List<nint> observers = [];
    private readonly object tapGate = new();
    private nint engine, input, request, recognizer, task, audioSession, append;
    private bool tapped, finishing;
    private long lastLevel;

    protected override void Begin(string locale)
    {
        if (!NativeLibrary.TryLoad("/System/Library/Frameworks/Speech.framework/Speech", out _) ||
            !NativeLibrary.TryLoad("/System/Library/Frameworks/AVFoundation.framework/AVFoundation", out _))
            throw new NotSupportedException();
        var language = Send(Class("NSLocale"), Sel("localeWithLocaleIdentifier:"), NSString(locale));
        recognizer = Send(Send(Class("SFSpeechRecognizer"), Sel("alloc")), Sel("initWithLocale:"), language);
        if (recognizer == 0 || Class("AVCaptureDevice") == 0) throw new NotSupportedException();
        Active[id] = this;
        var callback = new Block((nint)(delegate* unmanaged<Block*, nint, void>)&Authorized, Blocks.Authorization, id);
        Send(Class("SFSpeechRecognizer"), Sel("requestAuthorization:"), (nint)(&callback));
    }

    [UnmanagedCallersOnly]
    private static void Authorized(Block* block, nint status)
    {
        if (!Active.TryGetValue(block->Owner, out var session)) return;
        if (status != 3) { session.Emit(new(SpeechEventKind.Denied)); return; }
        session.Post(session.RequestMicrophone);
    }

    private void RequestMicrophone()
    {
        if (finishing) return;
        var callback = new Block((nint)(delegate* unmanaged<Block*, byte, void>)&Microphone, Blocks.Permission, id);
        Send(Class("AVCaptureDevice"), Sel("requestAccessForMediaType:completionHandler:"), NSString("soun"), (nint)(&callback));
    }

    [UnmanagedCallersOnly]
    private static void Microphone(Block* block, byte granted)
    {
        if (!Active.TryGetValue(block->Owner, out var session)) return;
        if (granted == 0) session.Emit(new(SpeechEventKind.Denied));
        else session.Post(session.Record);
    }

    private void Record()
    {
        if (finishing) return;
        if (Flag(recognizer, Sel("supportsOnDeviceRecognition")) == 0)
        {
            Emit(new(SpeechEventKind.Unavailable));
            return;
        }
        if (OperatingSystem.IsIOS())
        {
            var audio = Send(Class("AVAudioSession"), Sel("sharedInstance"));
            if (SetCategory(audio, Sel("setCategory:mode:options:error:"), NSString("AVAudioSessionCategoryRecord"),
                NSString("AVAudioSessionModeMeasurement"), 0, out var problem) == 0 ||
                SetActive(audio, Sel("setActive:withOptions:error:"), 1, 0, out problem) == 0)
            {
                Error(problem);
                return;
            }
            audioSession = audio;
            var callback = new Block((nint)(delegate* unmanaged<Block*, nint, void>)&Interrupted, Blocks.Notification, id);
            var center = Send(Class("NSNotificationCenter"), Sel("defaultCenter"));
            foreach (string notification in new[] { "UIApplicationDidEnterBackgroundNotification",
                "AVAudioSessionInterruptionNotification", "AVAudioSessionMediaServicesWereResetNotification" })
                observers.Add(Observe(center, Sel("addObserverForName:object:queue:usingBlock:"), NSString(notification), 0, 0, &callback));
        }
        engine = Send(Class("AVAudioEngine"), Sel("new"));
        input = Send(engine, Sel("inputNode"));
        var format = Send(input, Sel("outputFormatForBus:"), 0);
        if (format == 0 || Rate(format, Sel("sampleRate")) <= 0 || Send(format, Sel("channelCount")) == 0)
        {
            Emit(new(SpeechEventKind.Unavailable));
            return;
        }
        request = Send(Class("SFSpeechAudioBufferRecognitionRequest"), Sel("new"));
        Set(request, Sel("setRequiresOnDeviceRecognition:"), 1);
        Set(request, Sel("setShouldReportPartialResults:"), 1);
        var result = new Block((nint)(delegate* unmanaged<Block*, nint, nint, void>)&Recognized, Blocks.Data, id);
        task = Send(Send(recognizer, Sel("recognitionTaskWithRequest:resultHandler:"), request, (nint)(&result)), Sel("retain"));
        if (task == 0) { Emit(new(SpeechEventKind.Unavailable)); return; }
        append = Sel("appendAudioPCMBuffer:");
        var tap = new Block((nint)(delegate* unmanaged<Block*, nint, nint, void>)&Append, Blocks.Data, id);
        Install(input, Sel("installTapOnBus:bufferSize:format:block:"), 0, 1024, format, &tap);
        tapped = true;
        Send(engine, Sel("prepare"));
        if (StartEngine(engine, Sel("startAndReturnError:"), out var error) == 0) Error(error);
        else Emit(new(SpeechEventKind.Ready));
    }

    [UnmanagedCallersOnly]
    private static void Interrupted(Block* block, nint notification)
    {
        if (Active.TryGetValue(block->Owner, out var session)) session.Emit(new(SpeechEventKind.Cancelled));
    }

    [UnmanagedCallersOnly]
    private static void Append(Block* block, nint buffer, nint time)
    {
        if (!Active.TryGetValue(block->Owner, out var session)) return;
        lock (session.tapGate)
        {
            if (session.request == 0 || session.finishing) return;
            Send(session.request, session.append, buffer);
        }
        long now = Environment.TickCount64;
        if (now - session.lastLevel < 80) return;
        session.lastLevel = now;
        var channels = (float**)Send(buffer, Sel("floatChannelData"));
        if (channels == null || channels[0] == null) return;
        int count = (int)Math.Min(2048L, (long)Send(buffer, Sel("frameLength")));
        if (count <= 0) return;
        float energy = 0;
        for (int i = 0; i < count; i++) energy += channels[0][i] * channels[0][i];
        if (float.IsFinite(energy)) session.Emit(new(SpeechEventKind.Level, Level: 6 * MathF.Sqrt(energy / count)));
    }

    [UnmanagedCallersOnly]
    private static void Recognized(Block* block, nint result, nint error)
    {
        if (!Active.TryGetValue(block->Owner, out var session)) return;
        if (result != 0)
        {
            string text = Text(Send(Send(result, Sel("bestTranscription")), Sel("formattedString")));
            bool final = Flag(result, Sel("isFinal")) != 0;
            if (text.Length > 0) session.Emit(new(final ? SpeechEventKind.Phrase : SpeechEventKind.Hypothesis, text));
            if (final) { session.Emit(new(SpeechEventKind.Finished)); return; }
        }
        if (error != 0) session.Error(error);
    }

    private void Error(nint error)
    {
        if (error == 0) { Emit(new(SpeechEventKind.Unavailable)); return; }
        var code = Send(error, Sel("code"));
        string domain = Text(Send(error, Sel("domain")));
        var kind = code == 201 && domain == "kLSRErrorDomain" ? SpeechEventKind.Disabled : SpeechEventKind.Error;
        Emit(new(kind, Text(Send(error, Sel("localizedDescription")))));
    }

    private void StopAudio()
    {
        lock (tapGate) finishing = true;
        if (tapped)
        {
            tapped = false;
            Send(input, Sel("removeTapOnBus:"), 0);
        }
        if (engine != 0) Send(engine, Sel("stop"));
        if (audioSession != 0)
        {
            var center = Send(Class("NSNotificationCenter"), Sel("defaultCenter"));
            foreach (var observer in observers) Send(center, Sel("removeObserver:"), observer);
            observers.Clear();
            SetActive(audioSession, Sel("setActive:withOptions:error:"), 0, 1, out _);
            audioSession = 0;
        }
    }

    internal override void Finish()
    {
        if (finishing) return;
        StopAudio();
        if (request != 0) Send(request, Sel("endAudio"));
        else Emit(new(SpeechEventKind.Finished));
    }

    protected override void End()
    {
        Active.TryRemove(id, out _);
        StopAudio();
        if (task != 0) Send(task, Sel("cancel"));
        foreach (var owned in new[] { engine, task, request, recognizer })
            if (owned != 0) Send(owned, Sel("release"));
        engine = task = request = recognizer = 0;
    }
}
#endif
