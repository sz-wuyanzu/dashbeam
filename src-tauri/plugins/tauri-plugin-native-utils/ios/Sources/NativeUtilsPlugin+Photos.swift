import Foundation
import Photos
import PhotosUI
import Tauri
import UIKit
import UniformTypeIdentifiers

// Photo library permission (explicit readWrite request + limited access picker)
// and multi-image selection (up to 9) with HEIC/HEIF -> JPEG normalization.

extension NativeUtilsPlugin {
  @objc func check_photo_permission(_ invoke: Invoke) {
    let status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
    invoke.resolve(mapPhotoPermission(status))
  }

  @objc func request_photo_permission(_ invoke: Invoke) {
    PHPhotoLibrary.requestAuthorization(for: .readWrite) { status in
      invoke.resolve(mapPhotoPermission(status))
    }
  }

  @objc func manage_limited_photos(_ invoke: Invoke) {
    Task { @MainActor in
      let current = PHPhotoLibrary.authorizationStatus(for: .readWrite)
      guard current == .limited, let parentVC = self.manager.viewController else {
        return invoke.resolve(mapPhotoPermission(current))
      }

      if #available(iOS 15, *) {
        PHPhotoLibrary.shared().presentLimitedLibraryPicker(from: parentVC) { _ in
          let updated = PHPhotoLibrary.authorizationStatus(for: .readWrite)
          invoke.resolve(mapPhotoPermission(updated))
        }
      } else {
        PHPhotoLibrary.shared().presentLimitedLibraryPicker(from: parentVC)
        invoke.resolve(mapPhotoPermission(current))
      }
    }
  }

  @objc func open_app_settings(_ invoke: Invoke) {
    Task { @MainActor in
      guard let url = URL(string: UIApplication.openSettingsURLString) else {
        return invoke.reject("Unable to construct app settings URL")
      }
      UIApplication.shared.open(url, options: [:]) { _ in
        invoke.resolve()
      }
    }
  }

  @objc func select_send_images(_ invoke: Invoke) {
    let args: SelectImagesArgs
    do {
      args = try invoke.parseArgs(SelectImagesArgs.self)
    } catch {
      return invoke.reject(error.localizedDescription)
    }
    let clampedMax = max(1, min(9, args.maxCount))

    Task { @MainActor in
      guard let parentVC = self.manager.viewController else {
        return invoke.reject("Unable to get parent view controller")
      }

      let session = PhotoPickingSession(maxCount: clampedMax) { results in
        self.photoPickingSession = nil
        guard let results, !results.isEmpty else {
          return invoke.resolve(false)
        }
        self.startPhotoCopy(of: results, channel: args.channel)
        invoke.resolve(true)
      }
      self.photoPickingSession = session
      session.start(on: parentVC)
    }
  }

  @MainActor
  private func startPhotoCopy(of results: [PHPickerResult], channel: Channel) {
    let folder = newCacheFolder()

    let task = Task.detached {
      do {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try channel.send(
          CopyProgress(
            copiedBytes: "0",
            totalBytes: "0",
            cachedPath: folder.path,
            cachedPaths: nil,
            completed: false,
            progress: 0
          ))

        var cachedPaths = [String]()
        var totalCopied: Int64 = 0

        for (index, result) in results.enumerated() {
          try Task.checkCancellation()
          let itemDir = folder.appendingPathComponent(String(index))
          try FileManager.default.createDirectory(at: itemDir, withIntermediateDirectories: true)
          let stagedURL = try await loadAndNormalizeImage(
            provider: result.itemProvider,
            into: itemDir,
            index: index
          )
          let size = Int64(try totalSize(of: stagedURL))
          totalCopied += size
          cachedPaths.append(stagedURL.path)
          let fraction = Double(index + 1) / Double(results.count)
          try channel.send(
            CopyProgress(
              copiedBytes: String(totalCopied),
              totalBytes: String(totalCopied),
              cachedPath: nil,
              cachedPaths: nil,
              completed: false,
              progress: min(0.99, fraction)
            ))
        }

        let jsonPaths = String(
          data: try JSONEncoder().encode(cachedPaths),
          encoding: .utf8
        )
        try channel.send(
          CopyProgress(
            copiedBytes: String(totalCopied),
            totalBytes: String(totalCopied),
            cachedPath: nil,
            cachedPaths: jsonPaths,
            completed: true,
            progress: 1
          ))
      } catch is CancellationError {
        // `cancel_job` cleans up the folder.
      } catch {
        try? FileManager.default.removeItem(at: folder)
        try? channel.send(CopyFailure(error: error.localizedDescription))
      }
      await MainActor.run { _ = self.jobs.removeValue(forKey: channel.id) }
    }
    jobs[channel.id] = (task, folder)
  }
}

private func mapPhotoPermission(_ status: PHAuthorizationStatus) -> PhotoPermissionResponse {
  switch status {
  case .authorized:
    return PhotoPermissionResponse(status: "granted", canRequest: false)
  case .limited:
    return PhotoPermissionResponse(status: "limited", canRequest: false)
  case .notDetermined:
    return PhotoPermissionResponse(status: "prompt", canRequest: true)
  case .denied:
    return PhotoPermissionResponse(status: "permanently_denied", canRequest: false)
  case .restricted:
    return PhotoPermissionResponse(status: "unavailable", canRequest: false)
  @unknown default:
    return PhotoPermissionResponse(status: "denied", canRequest: false)
  }
}

@MainActor
class PhotoPickingSession: NSObject, PHPickerViewControllerDelegate {
  private let maxCount: Int
  private let completion: ([PHPickerResult]?) -> Void
  private var completed = false

  init(maxCount: Int, completion: @escaping ([PHPickerResult]?) -> Void) {
    self.maxCount = maxCount
    self.completion = completion
  }

  func start(on viewController: UIViewController) {
    var config = PHPickerConfiguration(photoLibrary: .shared())
    config.filter = .images
    config.selectionLimit = maxCount
    config.preferredAssetRepresentationMode = .current
    let picker = PHPickerViewController(configuration: config)
    picker.delegate = self
    viewController.present(picker, animated: true)
  }

  func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
    picker.dismiss(animated: true)
    guard !completed else { return }
    completed = true
    completion(results.isEmpty ? nil : results)
  }
}

private func isHeicFile(_ url: URL) -> Bool {
  let ext = url.pathExtension.lowercased()
  return ext == "heic" || ext == "heif"
}

private func loadAndNormalizeImage(
  provider: NSItemProvider,
  into directory: URL,
  index: Int
) async throws -> URL {
  let tempCopy: URL = try await withCheckedThrowingContinuation { continuation in
    provider.loadFileRepresentation(forTypeIdentifier: UTType.image.identifier) { url, error in
      if let error {
        return continuation.resume(throwing: error)
      }
      guard let url else {
        return continuation.resume(
          throwing: NSError(
            domain: "DashBeamPhotoPicker",
            code: -1,
            userInfo: [NSLocalizedDescriptionKey: "No image representation available"]
          ))
      }
      do {
        let baseName = url.lastPathComponent.isEmpty ? "photo-\(index + 1).jpg" : url.lastPathComponent
        let dest = directory.appendingPathComponent(baseName)
        if FileManager.default.fileExists(atPath: dest.path) {
          try FileManager.default.removeItem(at: dest)
        }
        try FileManager.default.copyItem(at: url, to: dest)
        continuation.resume(returning: dest)
      } catch {
        continuation.resume(throwing: error)
      }
    }
  }

  // Convert HEIC/HEIF to JPEG with normalized orientation so Windows/Android
  // webviews and Rust thumbnail decoding work reliably.
  if isHeicFile(tempCopy), let image = UIImage(contentsOfFile: tempCopy.path),
    let jpegData = normalizeAndEncodeJpeg(image, quality: 0.92)
  {
    let stem = tempCopy.deletingPathExtension().lastPathComponent
    let jpegURL = directory.appendingPathComponent("\(stem).jpg")
    try jpegData.write(to: jpegURL, options: .atomic)
    try? FileManager.default.removeItem(at: tempCopy)
    return jpegURL
  }

  return tempCopy
}

private func normalizeAndEncodeJpeg(_ image: UIImage, quality: CGFloat) -> Data? {
  if image.imageOrientation == .up {
    return image.jpegData(compressionQuality: quality)
  }
  let format = UIGraphicsImageRendererFormat.default()
  format.scale = image.scale
  let renderer = UIGraphicsImageRenderer(size: image.size, format: format)
  let normalized = renderer.image { _ in
    image.draw(in: CGRect(origin: .zero, size: image.size))
  }
  return normalized.jpegData(compressionQuality: quality)
}
