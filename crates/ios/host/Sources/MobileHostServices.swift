import AVFoundation
import Photos
import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// A failure Rust names by its code (`no_camera`, `camera_denied`,
/// `cannot_open`, `unreadable`) and shows in the app's language.
private struct MobileHostServiceError: LocalizedError {
    let code: String

    init(_ code: String) {
        self.code = code
    }

    var errorDescription: String? { code }
}

/// A string Rust lent for the duration of a call.
private func borrowedString(_ bytes: UnsafePointer<UInt8>?, _ length: Int) -> String {
    guard let bytes, length > 0 else { return "" }
    return String(decoding: UnsafeBufferPointer(start: bytes, count: length), as: UTF8.self)
}

@discardableResult
private func copyUTF8(
    _ value: String,
    to destination: UnsafeMutablePointer<UInt8>?,
    capacity: Int
) -> Int {
    let bytes = Array(value.utf8)
    guard let destination, capacity >= bytes.count else { return bytes.count }
    bytes.withUnsafeBufferPointer { buffer in
        if let source = buffer.baseAddress, !bytes.isEmpty {
            destination.update(from: source, count: bytes.count)
        }
    }
    return bytes.count
}

private func topPresenter() -> UIViewController? {
    var presenter = GPUIHostBridge.controller
        ?? GPUIHostBridge.view?.window?.rootViewController
    while let presented = presenter?.presentedViewController {
        presenter = presented
    }
    return presenter
}

@_cdecl("tcode_ios_host_device_name")
public func tcodeIosHostDeviceName(
    _ destination: UnsafeMutablePointer<UInt8>?,
    _ capacity: Int
) -> Int {
    copyUTF8(UIDevice.current.name, to: destination, capacity: capacity)
}

@_cdecl("tcode_ios_host_device_platform")
public func tcodeIosHostDevicePlatform(
    _ destination: UnsafeMutablePointer<UInt8>?,
    _ capacity: Int
) -> Int {
    let device = UIDevice.current
    return copyUTF8(
        "\(device.systemName) \(device.systemVersion)",
        to: destination,
        capacity: capacity
    )
}

@_cdecl("tcode_ios_host_system_locale")
public func tcodeIosHostSystemLocale(
    _ destination: UnsafeMutablePointer<UInt8>?,
    _ capacity: Int
) -> Int {
    let locale = Locale.preferredLanguages.first ?? Locale.current.identifier
    return copyUTF8(locale, to: destination, capacity: capacity)
}

/// Scan one QR code. `cancel` and `hint` are the scanner's button and
/// instruction in the app's language.
@_cdecl("tcode_ios_host_start_camera_scan")
public func tcodeIosHostStartCameraScan(
    _ requestId: UInt64,
    _ cancelBytes: UnsafePointer<UInt8>?,
    _ cancelLength: Int,
    _ hintBytes: UnsafePointer<UInt8>?,
    _ hintLength: Int
) {
    let cancel = borrowedString(cancelBytes, cancelLength)
    let hint = borrowedString(hintBytes, hintLength)
    func begin() {
        guard let device = AVCaptureDevice.default(
            .builtInWideAngleCamera,
            for: .video,
            position: .back
        ) ?? AVCaptureDevice.default(for: .video) else {
            completeCamera(
                requestId,
                result: .failure(MobileHostServiceError("no_camera"))
            )
            return
        }
        guard let presenter = topPresenter() else {
            completeCamera(
                requestId,
                result: .failure(MobileHostServiceError("cannot_open"))
            )
            return
        }
        let scanner = QRScannerViewController(
            device: device,
            cancel: cancel,
            hint: hint
        ) { result in
            completeCamera(requestId, result: result)
        }
        scanner.modalPresentationStyle = .fullScreen
        presenter.present(scanner, animated: true)
    }

    switch AVCaptureDevice.authorizationStatus(for: .video) {
    case .authorized:
        begin()
    case .notDetermined:
        AVCaptureDevice.requestAccess(for: .video) { granted in
            DispatchQueue.main.async {
                if granted {
                    begin()
                } else {
                    completeCamera(
                        requestId,
                        result: .failure(MobileHostServiceError("camera_denied"))
                    )
                }
            }
        }
    default:
        completeCamera(
            requestId,
            result: .failure(MobileHostServiceError("camera_denied"))
        )
    }
}

private var pickers: [UInt64: AttachmentPickerDelegate] = [:]

@_cdecl("tcode_ios_host_pick_media")
public func tcodeIosHostPickMedia(_ requestId: UInt64) {
    guard let presenter = topPresenter() else {
        finishPick(requestId, error: "cannot_open")
        return
    }
    var configuration = PHPickerConfiguration(photoLibrary: .shared())
    configuration.filter = .any(of: [.images, .videos])
    configuration.selectionLimit = 0
    configuration.preferredAssetRepresentationMode = .current
    let delegate = AttachmentPickerDelegate(requestId: requestId)
    pickers[requestId] = delegate
    let picker = PHPickerViewController(configuration: configuration)
    picker.delegate = delegate
    presenter.present(picker, animated: true)
}

@_cdecl("tcode_ios_host_pick_files")
public func tcodeIosHostPickFiles(_ requestId: UInt64) {
    guard let presenter = topPresenter() else {
        finishPick(requestId, error: "cannot_open")
        return
    }
    let delegate = AttachmentPickerDelegate(requestId: requestId)
    pickers[requestId] = delegate
    let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: true)
    picker.allowsMultipleSelection = true
    picker.delegate = delegate
    presenter.present(picker, animated: true)
}

private func finishPick(_ requestId: UInt64, error: String? = nil) {
    pickers[requestId] = nil
    if let error {
        withUTF8(error) { bytes, length in
            tcode_ios_pick_finished(requestId, bytes, length)
        }
    } else {
        tcode_ios_pick_finished(requestId, nil, 0)
    }
}

private enum PickedItem {
    case bytes(String, String, Data)
    case file(String, FileHandle, UInt64)
    case failed(String, String)

    static func open(_ url: URL, name: String) -> PickedItem {
        do {
            let handle = try FileHandle(forReadingFrom: url)
            return .file(name, handle, try handle.seekToEnd())
        } catch {
            return .failed(name, error.localizedDescription)
        }
    }

    static func importedCopy(_ url: URL) -> PickedItem {
        defer {
            let files = FileManager.default
            var relationship = FileManager.URLRelationship.other
            try? files.getRelationship(&relationship, ofDirectoryAt: files.temporaryDirectory, toItemAt: url)
            if relationship == .contains {
                try? files.removeItem(at: url)
            }
        }
        let name = url.lastPathComponent
        let type = UTType(filenameExtension: url.pathExtension)
        if type?.conforms(to: .image) != true {
            return open(url, name: name)
        }
        do {
            return .bytes(name, type?.preferredMIMEType ?? "application/octet-stream", try Data(contentsOf: url))
        } catch {
            return .failed(name, error.localizedDescription)
        }
    }

    private static let passthrough: [(UTType, String, String)] = [
        (.png, "image/png", "png"),
        (.jpeg, "image/jpeg", "jpg"),
        (.gif, "image/gif", "gif"),
        (.webP, "image/webp", "webp"),
    ]

    static func media(_ provider: NSItemProvider, index: Int) async -> PickedItem {
        let livePhoto = provider.hasItemConformingToTypeIdentifier(UTType.livePhoto.identifier)
        let movie = livePhoto ? nil : provider.registeredContentTypes.first { $0.conforms(to: .movie) }
        let suggested = provider.suggestedName ?? "\(movie == nil ? "photo" : "video")-\(index + 1)"
        let name = suggested as NSString
        let type = UTType(filenameExtension: name.pathExtension)
        let stem = type?.conforms(to: movie == nil ? .image : .movie) == true
            ? name.deletingPathExtension : suggested
        return await withCheckedContinuation { continuation in
            if let movie {
                provider.loadFileRepresentation(forTypeIdentifier: movie.identifier) { url, error in
                    guard let url else {
                        continuation.resume(returning: .failed(stem, error?.localizedDescription ?? "unreadable"))
                        return
                    }
                    let ext = url.pathExtension.isEmpty ? movie.preferredFilenameExtension ?? "mov" : url.pathExtension
                    continuation.resume(returning: open(url, name: "\(stem).\(ext)"))
                }
                return
            }
            for (type, mime, ext) in passthrough
            where provider.hasItemConformingToTypeIdentifier(type.identifier) {
                _ = provider.loadDataRepresentation(for: type) { data, error in
                    if let data {
                        continuation.resume(returning: .bytes("\(stem).\(ext)", mime, data))
                    } else {
                        continuation.resume(returning: .failed(stem, error?.localizedDescription ?? "unreadable"))
                    }
                }
                return
            }
            provider.loadObject(ofClass: UIImage.self) { object, error in
                if let image = object as? UIImage, let data = image.jpegData(compressionQuality: 0.9) {
                    continuation.resume(returning: .bytes("\(stem).jpg", "image/jpeg", data))
                } else {
                    continuation.resume(returning: .failed(stem, error?.localizedDescription ?? "unreadable"))
                }
            }
        }
    }

    @MainActor
    func deliver(to requestId: UInt64) {
        switch self {
        case let .bytes(name, mime, data):
            withUTF8(name) { nameBytes, nameLength in
                withUTF8(mime) { mimeBytes, mimeLength in
                    data.withUnsafeBytes { buffer in
                        tcode_ios_picked_bytes(
                            requestId, nameBytes, nameLength, mimeBytes, mimeLength,
                            buffer.bindMemory(to: UInt8.self).baseAddress, buffer.count
                        )
                    }
                }
            }
        case let .file(name, handle, size):
            withUTF8(name) { bytes, length in
                withExtendedLifetime(handle) {
                    tcode_ios_picked_file(requestId, bytes, length, handle.fileDescriptor, size)
                }
            }
        case let .failed(name, error):
            withUTF8(name) { nameBytes, nameLength in
                withUTF8(error) { bytes, length in
                    tcode_ios_pick_failed(requestId, nameBytes, nameLength, bytes, length)
                }
            }
        }
    }
}

private final class AttachmentPickerDelegate: NSObject, UIDocumentPickerDelegate, PHPickerViewControllerDelegate {
    private let requestId: UInt64

    init(requestId: UInt64) {
        self.requestId = requestId
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        finishPick(requestId)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        Task.detached(priority: .userInitiated) { [requestId] in
            for url in urls {
                await PickedItem.importedCopy(url).deliver(to: requestId)
            }
            await MainActor.run { finishPick(requestId) }
        }
    }

    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        Task { @MainActor [requestId] in
            for (index, result) in results.enumerated() {
                let item = await PickedItem.media(result.itemProvider, index: index)
                item.deliver(to: requestId)
            }
            finishPick(requestId)
        }
    }
}

@_cdecl("tcode_ios_host_save_image")
public func tcodeIosHostSaveImage(
    _ requestId: UInt64,
    _ nameBytes: UnsafePointer<UInt8>?,
    _ nameLength: Int,
    _ dataBytes: UnsafePointer<UInt8>?,
    _ dataLength: Int
) {
    let name = borrowedString(nameBytes, nameLength)
    let data = dataBytes.map { Data(bytes: $0, count: dataLength) } ?? Data()
    PHPhotoLibrary.requestAuthorization(for: .addOnly) { status in
        guard status == .authorized || status == .limited else {
            finishSave(requestId, saved: false, error: "photos_denied")
            return
        }
        PHPhotoLibrary.shared().performChanges({
            let options = PHAssetResourceCreationOptions()
            options.originalFilename = name
            PHAssetCreationRequest.forAsset()
                .addResource(with: .photo, data: data, options: options)
        }) { saved, error in
            finishSave(
                requestId,
                saved: saved,
                error: saved ? nil : error?.localizedDescription ?? "PHPhotoLibrary"
            )
        }
    }
}

private var exporters: [UInt64: ExportDelegate] = [:]

private final class ExportDelegate: NSObject, UIDocumentPickerDelegate {
    private let requestId: UInt64

    init(requestId: UInt64) {
        self.requestId = requestId
    }

    func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
        finishSave(requestId, saved: false)
    }

    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        finishSave(requestId, saved: true)
    }
}

@_cdecl("tcode_ios_host_save_file")
public func tcodeIosHostSaveFile(
    _ requestId: UInt64,
    _ pathBytes: UnsafePointer<UInt8>?,
    _ pathLength: Int
) {
    guard let presenter = topPresenter() else {
        finishSave(requestId, saved: false, error: "cannot_open")
        return
    }
    let file = URL(fileURLWithPath: borrowedString(pathBytes, pathLength))
    let delegate = ExportDelegate(requestId: requestId)
    exporters[requestId] = delegate
    let picker = UIDocumentPickerViewController(forExporting: [file], asCopy: true)
    picker.delegate = delegate
    presenter.present(picker, animated: true)
}

private func finishSave(_ requestId: UInt64, saved: Bool, error: String? = nil) {
    DispatchQueue.main.async {
        exporters[requestId] = nil
        guard let error else {
            tcode_ios_save_finished(requestId, saved ? 1 : 0, nil, 0)
            return
        }
        withUTF8(error) { bytes, length in
            tcode_ios_save_finished(requestId, 0, bytes, length)
        }
    }
}

/// `nil` is the scanner closed without a code.
private func completeCamera(_ requestId: UInt64, result: Result<String?, Error>) {
    switch result {
    case .success(nil):
        tcode_ios_camera_scan_completed(requestId, nil, 0, nil, 0)
    case .success(let value?):
        withUTF8(value) { valueBytes, valueLength in
            tcode_ios_camera_scan_completed(
                requestId,
                valueBytes,
                valueLength,
                nil,
                0
            )
        }
    case .failure(let error):
        withUTF8(error.localizedDescription) { errorBytes, errorLength in
            tcode_ios_camera_scan_completed(
                requestId,
                nil,
                0,
                errorBytes,
                errorLength
            )
        }
    }
}

private final class QRScannerViewController: UIViewController,
    AVCaptureMetadataOutputObjectsDelegate
{
    private let device: AVCaptureDevice
    private let cancelTitle: String
    private let hint: String
    private let completion: (Result<String?, Error>) -> Void
    private let session = AVCaptureSession()
    private let previewLayer = AVCaptureVideoPreviewLayer()
    private var finished = false

    init(
        device: AVCaptureDevice,
        cancel: String,
        hint: String,
        completion: @escaping (Result<String?, Error>) -> Void
    ) {
        self.device = device
        self.cancelTitle = cancel
        self.hint = hint
        self.completion = completion
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("QRScannerViewController must be created programmatically")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black

        previewLayer.videoGravity = .resizeAspectFill
        previewLayer.session = session
        view.layer.addSublayer(previewLayer)

        let frame = UIView()
        frame.isUserInteractionEnabled = false
        frame.layer.cornerRadius = 24
        frame.layer.borderWidth = 3
        frame.layer.borderColor = UIColor.systemBlue.cgColor
        frame.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(frame)

        let cancel = UIButton(type: .system)
        cancel.setTitle(cancelTitle, for: .normal)
        cancel.setTitleColor(.white, for: .normal)
        cancel.titleLabel?.font = .systemFont(ofSize: 17, weight: .semibold)
        cancel.backgroundColor = UIColor.black.withAlphaComponent(0.45)
        cancel.layer.cornerRadius = 18
        cancel.addTarget(self, action: #selector(cancelScan), for: .touchUpInside)
        cancel.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(cancel)

        let label = UILabel()
        label.text = hint
        label.textColor = .white
        label.font = .systemFont(ofSize: 17, weight: .semibold)
        label.textAlignment = .center
        label.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(label)

        NSLayoutConstraint.activate([
            frame.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            frame.centerYAnchor.constraint(equalTo: view.centerYAnchor),
            frame.widthAnchor.constraint(equalTo: view.widthAnchor, multiplier: 0.78),
            frame.heightAnchor.constraint(equalTo: frame.widthAnchor),
            cancel.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor, constant: 12),
            cancel.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 20),
            cancel.widthAnchor.constraint(equalToConstant: 72),
            cancel.heightAnchor.constraint(equalToConstant: 44),
            label.bottomAnchor.constraint(equalTo: frame.topAnchor, constant: -20),
            label.centerXAnchor.constraint(equalTo: view.centerXAnchor),
        ])

        configureSession()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        previewLayer.frame = view.bounds
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        if session.isRunning {
            DispatchQueue.global(qos: .userInitiated).async { [session] in
                session.stopRunning()
            }
        }
    }

    private func configureSession() {
        do {
            let input = try AVCaptureDeviceInput(device: device)
            let output = AVCaptureMetadataOutput()
            session.beginConfiguration()
            guard session.canAddInput(input), session.canAddOutput(output) else {
                session.commitConfiguration()
                finish(.failure(MobileHostServiceError("cannot_open")))
                return
            }
            session.addInput(input)
            session.addOutput(output)
            output.setMetadataObjectsDelegate(self, queue: .main)
            output.metadataObjectTypes = [.qr]
            session.commitConfiguration()
            DispatchQueue.global(qos: .userInitiated).async { [session] in
                session.startRunning()
            }
        } catch {
            finish(.failure(error))
        }
    }

    @objc private func cancelScan() {
        finish(.success(nil))
    }

    func metadataOutput(
        _ output: AVCaptureMetadataOutput,
        didOutput metadataObjects: [AVMetadataObject],
        from connection: AVCaptureConnection
    ) {
        guard let object = metadataObjects.first as? AVMetadataMachineReadableCodeObject,
              let value = object.stringValue
        else { return }
        finish(.success(value))
    }

    private func finish(_ result: Result<String?, Error>) {
        guard !finished else { return }
        finished = true
        dismiss(animated: true) { [completion] in completion(result) }
    }
}

@_cdecl("tcode_ios_host_set_app_background_dark")
public func tcodeHostSetAppBackgroundDark(_ dark: UInt8) {
    GPUIHostBridge.controller?.setAppBackgroundDark(dark != 0)
}
