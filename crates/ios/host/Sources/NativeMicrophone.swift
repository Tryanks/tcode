import AVFoundation
import UIKit

@MainActor
enum MicrophoneCaptures {
    static var captures: [UInt64: NativeMicrophone] = [:] {
        didSet { UIApplication.shared.isIdleTimerDisabled = !captures.isEmpty }
    }

    static func endAll() {
        for capture in Array(captures.values) { capture.end() }
    }
}

@MainActor
final class NativeMicrophone {
    let id: UInt64
    private var engine: AVAudioEngine?
    private var opening: Task<Void, Never>?
    private var observers: [NSObjectProtocol] = []
    private var ended = false

    init(id: UInt64) { self.id = id }

    func start() {
        for notification in [UIApplication.didEnterBackgroundNotification,
                             AVAudioSession.interruptionNotification,
                             AVAudioSession.mediaServicesWereResetNotification,
                             .AVAudioEngineConfigurationChange] {
            observers.append(NotificationCenter.default.addObserver(forName: notification, object: nil, queue: .main) { [weak self] note in
                let changed = note.object as AnyObject?
                MainActor.assumeIsolated {
                    guard let self else { return }
                    if notification == .AVAudioEngineConfigurationChange, changed !== self.engine { return }
                    self.end()
                }
            })
        }
        opening = Task { [weak self] in
            let allowed = await AVAudioApplication.requestRecordPermission()
            guard let self, !self.ended else { return }
            guard allowed else { return self.end(denied: true) }
            do { try self.open() } catch { self.end(error: error.localizedDescription) }
        }
    }

    private func open() throws {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.record, mode: .default, options: [.duckOthers])
        try session.setActive(true)
        let engine = AVAudioEngine()
        self.engine = engine
        let format = engine.inputNode.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { return end() }
        let id = self.id
        engine.inputNode.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            guard let channel = buffer.floatChannelData?[0] else { return }
            let samples = Array(UnsafeBufferPointer(start: channel, count: Int(buffer.frameLength)))
            DispatchQueue.main.async {
                samples.withUnsafeBufferPointer { tcode_ios_microphone_heard(id, $0.baseAddress, $0.count) }
            }
        }
        engine.prepare()
        try engine.start()
        tcode_ios_microphone_opened(id, format.sampleRate)
    }

    func end(denied: Bool = false, error: String? = nil) {
        guard !ended else { return }
        ended = true
        opening?.cancel()
        observers.forEach(NotificationCenter.default.removeObserver)
        observers.removeAll()
        if let engine {
            engine.stop()
            engine.inputNode.removeTap(onBus: 0)
            self.engine = nil
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
        MicrophoneCaptures.captures.removeValue(forKey: id)
        let id = self.id
        DispatchQueue.main.async {
            if let error {
                withUTF8(error) { tcode_ios_microphone_ended(id, 0, $0, $1) }
            } else {
                tcode_ios_microphone_ended(id, denied ? 1 : 0, nil, 0)
            }
        }
    }
}

@_cdecl("tcode_ios_host_microphone_start")
public func tcodeMicrophoneStart(_ id: UInt64) {
    MainActor.assumeIsolated {
        endDictation()
        MicrophoneCaptures.endAll()
        let capture = NativeMicrophone(id: id)
        MicrophoneCaptures.captures[id] = capture
        capture.start()
    }
}

@_cdecl("tcode_ios_host_microphone_stop")
public func tcodeMicrophoneStop(_ id: UInt64) {
    MainActor.assumeIsolated { MicrophoneCaptures.captures[id]?.end() }
}
