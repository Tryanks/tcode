import UIKit

/// A failure Rust names by its code (`no_camera`, `camera_denied`,
/// `cannot_open`, `unreadable`) and shows in the app's language.
struct MobileHostServiceError: LocalizedError {
    let code: String

    init(_ code: String) {
        self.code = code
    }

    var errorDescription: String? { code }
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

func topPresenter() -> UIViewController? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let scene = scenes.first { $0.activationState == .foregroundActive }
        ?? scenes.first { $0.activationState == .foregroundInactive }
    var presenter = scene?.windows.first(where: { $0.isKeyWindow })?.rootViewController
    while let presented = presenter?.presentedViewController { presenter = presented }
    return presenter
}
