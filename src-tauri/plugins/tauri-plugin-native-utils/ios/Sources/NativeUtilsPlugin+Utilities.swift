import Tauri
import UIKit

// Clipboard text and idle-timer helpers used by the mobile KVM touchpad.

extension NativeUtilsPlugin {
  @objc func read_clipboard_text(_ invoke: Invoke) {
    Task { @MainActor in
      invoke.resolve(ClipboardTextResponse(text: UIPasteboard.general.string))
    }
  }

  @objc func write_clipboard_text(_ invoke: Invoke) {
    let args: WriteClipboardTextArgs
    do {
      args = try invoke.parseArgs(WriteClipboardTextArgs.self)
    } catch {
      return invoke.reject(error.localizedDescription)
    }

    Task { @MainActor in
      UIPasteboard.general.string = args.text
      invoke.resolve()
    }
  }

  @objc func set_keep_screen_on(_ invoke: Invoke) {
    let args: SetKeepScreenOnArgs
    do {
      args = try invoke.parseArgs(SetKeepScreenOnArgs.self)
    } catch {
      return invoke.reject(error.localizedDescription)
    }

    Task { @MainActor in
      UIApplication.shared.isIdleTimerDisabled = args.enabled
      invoke.resolve()
    }
  }
}
