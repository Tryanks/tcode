import UIKit

public typealias SpeechCallback = @convention(c) (UInt64, UInt32, UnsafePointer<UInt8>?, Int) -> Void
public typealias CameraCallback = @convention(c) (UInt64, UnsafePointer<UInt8>?, Int, UnsafePointer<UInt8>?, Int) -> Void
private var speechResult: SpeechCallback?
private var scanResult: CameraCallback?

@_cdecl("tcode_mobile_speech_begin")
public func beginSpeech(_ id: UInt64, _ language: UnsafePointer<UInt8>?, _ length: Int, _ callback: @escaping SpeechCallback) {
    precondition(Thread.isMainThread)
    speechResult = callback
    tcodeSpeechStart(id, language, length)
}

func tcode_ios_speech_event(_ id: UInt64, _ kind: UInt32, _ bytes: UnsafePointer<UInt8>?, _ count: Int) {
    speechResult?(id, kind, bytes, count)
}

func tcode_ios_speech_availability_changed() {
    speechResult?(0, 7, nil, 0)
}

@_cdecl("tcode_mobile_camera_scan")
public func scanCode(_ id: UInt64, _ cancel: UnsafePointer<UInt8>?, _ cancelLength: Int,
                     _ hint: UnsafePointer<UInt8>?, _ hintLength: Int, _ callback: @escaping CameraCallback) {
    precondition(Thread.isMainThread)
    scanResult = callback
    tcodeIosHostStartCameraScan(id, cancel, cancelLength, hint, hintLength)
}

func tcode_ios_camera_scan_completed(_ id: UInt64, _ value: UnsafePointer<UInt8>?, _ valueLength: Int,
                                     _ error: UnsafePointer<UInt8>?, _ errorLength: Int) {
    scanResult?(id, value, valueLength, error, errorLength)
}
