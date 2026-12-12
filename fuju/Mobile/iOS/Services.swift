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

public typealias PairCallback = @convention(c) (UnsafePointer<UInt8>?, Int) -> Void
private var installedPairs = false
private var launchObserver: NSObjectProtocol?

@_cdecl("tcode_mobile_pair_install")
public func installPairDelivery(_ callback: @escaping PairCallback) {
    // Fuju owns the window scene delegate and delivers file URLs. Observe its URL callbacks
    // as well so both cold-launch invitations and links opened in an existing scene reach Tcode.
    func install() {
        guard !installedPairs, let delegate = NSClassFromString("FujuSceneDelegate") else { return }
        let connected = NSSelectorFromString("scene:willConnectToSession:options:")
        let received = NSSelectorFromString("scene:openURLContexts:")
        guard let willConnect = class_getInstanceMethod(delegate, connected),
              let openURLs = class_getInstanceMethod(delegate, received) else { return }
        installedPairs = true
        func deliver(_ contexts: Set<UIOpenURLContext>) {
            for context in contexts where context.url.scheme == "tcode" && context.url.host == "pair" {
                withUTF8(context.url.absoluteString, callback)
            }
        }
        typealias Connect = @convention(c) (AnyObject, Selector, UIScene, UISceneSession, UIScene.ConnectionOptions) -> Void
        let connect = unsafeBitCast(method_getImplementation(willConnect), to: Connect.self)
        let connectWithPairs: @convention(block) (AnyObject, UIScene, UISceneSession, UIScene.ConnectionOptions) -> Void =
            { receiver, scene, session, options in
                deliver(options.urlContexts)
                connect(receiver, connected, scene, session, options)
            }
        method_setImplementation(willConnect, imp_implementationWithBlock(connectWithPairs))

        typealias Open = @convention(c) (AnyObject, Selector, UIScene, NSSet) -> Void
        let open = unsafeBitCast(method_getImplementation(openURLs), to: Open.self)
        let openWithPairs: @convention(block) (AnyObject, UIScene, NSSet) -> Void = { receiver, scene, contexts in
            if let links = contexts as? Set<UIOpenURLContext> { deliver(links) }
            open(receiver, received, scene, contexts)
        }
        method_setImplementation(openURLs, imp_implementationWithBlock(openWithPairs))
        if let token = launchObserver { NotificationCenter.default.removeObserver(token); launchObserver = nil }
    }
    install()
    if !installedPairs {
        launchObserver = NotificationCenter.default.addObserver(forName: UIApplication.didFinishLaunchingNotification,
                                                               object: nil, queue: .main) { _ in install() }
    }
}
