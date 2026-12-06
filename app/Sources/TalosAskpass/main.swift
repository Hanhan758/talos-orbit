import AppKit
import Darwin
import Foundation

private func writeCancellationMarker(_ rawPath: String?) {
    guard let rawPath, rawPath.hasPrefix("/"), !rawPath.utf8.contains(0) else { return }
    let components = rawPath.split(separator: "/", omittingEmptySubsequences: true).map(String.init)
    guard components.count >= 2, components.last == "authorization-cancelled",
          !components.contains("."), !components.contains("..") else { return }
    var parent = Darwin.open("/", O_RDONLY | O_DIRECTORY | O_CLOEXEC)
    guard parent >= 0 else { return }
    defer { Darwin.close(parent) }
    for component in components.dropLast() {
        let child = component.withCString {
            Darwin.openat(parent, $0, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        }
        guard child >= 0 else { return }
        Darwin.close(parent)
        parent = child
    }
    var metadata = stat()
    guard Darwin.fstat(parent, &metadata) == 0,
          metadata.st_uid == Darwin.getuid(),
          metadata.st_mode & mode_t(S_IFMT) == mode_t(S_IFDIR),
          metadata.st_mode & mode_t(0o777) == mode_t(0o700) else { return }
    let filename = components.last!
    let marker = filename.withCString {
        Darwin.openat(parent, $0, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, mode_t(0o600))
    }
    guard marker >= 0 else { return }
    defer { Darwin.close(marker) }
    let state = Array("cancelled\n".utf8)
    state.withUnsafeBytes { buffer in
        guard let address = buffer.baseAddress else { return }
        var offset = 0
        while offset < buffer.count {
            let count = Darwin.write(marker, address.advanced(by: offset), buffer.count - offset)
            if count < 0 && errno == EINTR { continue }
            guard count > 0 else { return }
            offset += count
        }
    }
    _ = Darwin.fsync(marker)
}

let application = NSApplication.shared
application.setActivationPolicy(.accessory)
let alert = NSAlert()
alert.messageText = "TALOS Mac 维护需要管理员授权"
alert.informativeText = "输入本机管理员密码以执行你已确认的维护动作。密码仅交给本机 sudo，不会保存。"
alert.alertStyle = .informational
alert.addButton(withTitle: "授权本次操作")
alert.addButton(withTitle: "取消")

let secureInput = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 320, height: 28))
secureInput.placeholderString = "管理员密码"
secureInput.setAccessibilityLabel("管理员密码")
alert.accessoryView = secureInput
alert.window.initialFirstResponder = secureInput
application.activate(ignoringOtherApps: true)

let answer = alert.runModal()
if answer == .alertFirstButtonReturn && !secureInput.stringValue.isEmpty {
    let bytes = Data((secureInput.stringValue + "\n").utf8)
    secureInput.stringValue = ""
    FileHandle.standardOutput.write(bytes)
    exit(0)
}
secureInput.stringValue = ""
writeCancellationMarker(ProcessInfo.processInfo.environment["TALOS_ASKPASS_CANCELLED_FILE"])
exit(1)
