import UIKit

final class HostWindow: NSObject, UIGestureRecognizerDelegate {
    static let shared = HostWindow()
    private(set) weak var view: UIView?
    private(set) weak var pasteTarget: UIPasteConfigurationSupporting?
    private var paste: UIPasteControl?
    var dark: Bool? { didSet { setBackground() } }

    func attach(_ view: UIView, pasteTarget: UIPasteConfigurationSupporting?) {
        self.view = view
        self.pasteTarget = pasteTarget
        let edge = UIScreenEdgePanGestureRecognizer(target: self, action: #selector(back(_:)))
        edge.edges = .left
        edge.delegate = self
        view.addGestureRecognizer(edge)
        view.registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: UIView, _: UITraitCollection) in
            HostWindow.reportAppearance(view)
        }
        HostWindow.reportAppearance(view)
        setBackground()
    }

    private static func reportAppearance(_ view: UIView) {
        tcode_ios_appearance_changed(view.traitCollection.userInterfaceStyle == .dark ? 1 : 0)
    }

    func showPasteControl(_ frame: CGRect) {
        guard !frame.isEmpty, let view, let target = pasteTarget else {
            paste?.removeFromSuperview()
            paste = nil
            return
        }
        if paste == nil {
            let configuration = UIPasteControl.Configuration()
            configuration.displayMode = .labelOnly
            configuration.baseForegroundColor = .label
            configuration.baseBackgroundColor = .secondarySystemBackground
            configuration.cornerStyle = .fixed
            configuration.cornerRadius = 8
            let control = UIPasteControl(configuration: configuration)
            control.target = target
            view.addSubview(control)
            paste = control
        }
        paste?.frame = frame
    }

    private func setBackground() {
        guard let view, let dark else { return }
        let appearance = UITraitCollection(userInterfaceStyle: dark ? .dark : .light)
        let color = UIColor(named: "LaunchBackground", in: nil, compatibleWith: appearance)
        view.window?.backgroundColor = color
    }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        tcode_ios_can_swipe_back() != 0
    }

    @objc private func back(_ recognizer: UIScreenEdgePanGestureRecognizer) {
        guard let view else { return }
        let phase: UInt8
        switch recognizer.state {
        case .began: phase = 0
        case .changed: phase = 1
        case .ended: phase = 2
        case .cancelled, .failed: phase = 3
        default: return
        }
        tcode_ios_edge_back(phase, Float(recognizer.translation(in: view).x),
                           Float(recognizer.velocity(in: view).x))
    }
}

@_cdecl("tcode_ios_host_paste")
public func showPaste(_ x: Float, _ y: Float, _ width: Float, _ height: Float) {
    HostWindow.shared.showPasteControl(CGRect(x: CGFloat(x), y: CGFloat(y),
                                             width: CGFloat(width), height: CGFloat(height)))
}

@_cdecl("tcode_ios_host_attach")
public func attachHost(_ raw: UnsafeMutableRawPointer, _ target: UnsafeMutableRawPointer?) {
    let view = Unmanaged<UIView>.fromOpaque(raw).takeUnretainedValue()
    let input = target.flatMap {
        Unmanaged<AnyObject>.fromOpaque($0).takeUnretainedValue() as? UIPasteConfigurationSupporting
    }
    HostWindow.shared.attach(view, pasteTarget: input)
}

func withUTF8(
    _ string: String,
    _ body: (UnsafePointer<UInt8>?, Int) -> Void
) {
    let bytes = Array(string.utf8)
    bytes.withUnsafeBufferPointer { buffer in
        body(buffer.baseAddress, buffer.count)
    }
}

@_cdecl("tcode_ios_host_haptic_long_press")
public func tcodeHostHapticLongPress() {
    UIImpactFeedbackGenerator(style: .medium).impactOccurred()
}

@_cdecl("tcode_ios_host_haptic_threshold")
public func tcodeHostHapticThreshold() {
    UIImpactFeedbackGenerator(style: .light).impactOccurred()
}

@_cdecl("tcode_ios_host_haptic_selection")
public func tcodeHostHapticSelection() {
    UISelectionFeedbackGenerator().selectionChanged()
}

@_cdecl("tcode_ios_host_open_url")
public func tcodeHostOpenURL(_ bytes: UnsafePointer<UInt8>?, _ length: Int) {
    guard let bytes,
          let value = String(bytes: UnsafeBufferPointer(start: bytes, count: length), encoding: .utf8),
          let url = URL(string: value)
    else { return }
    UIApplication.shared.open(url)
}
