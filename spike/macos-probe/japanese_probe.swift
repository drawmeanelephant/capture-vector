import AppKit
import ApplicationServices
import Carbon
import CoreGraphics
import Foundation

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

func printJSON(_ value: Any) {
    guard JSONSerialization.isValidJSONObject(value),
          let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) else {
        fail("could not encode JSON")
    }
    print(String(decoding: data, as: UTF8.self))
}

func sourceID(_ source: TISInputSource) -> String {
    guard let raw = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return "" }
    return Unmanaged<CFString>.fromOpaque(raw).takeUnretainedValue() as String
}

func sourceProperty<T>(_ source: TISInputSource, _ key: CFString) -> T? {
    guard let raw = TISGetInputSourceProperty(source, key) else { return nil }
    return Unmanaged<CFTypeRef>.fromOpaque(raw).takeUnretainedValue() as? T
}

func inputSources() -> [TISInputSource] {
    TISCreateInputSourceList(nil, true).takeRetainedValue() as! [TISInputSource]
}

func findSource(_ id: String) -> TISInputSource? {
    inputSources().first { sourceID($0) == id }
}

func currentSource() -> String {
    sourceID(TISCopyCurrentKeyboardInputSource().takeRetainedValue())
}

func frontmost() -> [String: Any] {
    guard let app = NSWorkspace.shared.frontmostApplication else { return [:] }
    return [
        "pid": app.processIdentifier,
        "bundle": app.bundleIdentifier ?? "",
        "name": app.localizedName ?? "",
    ]
}

func sessionState() -> [String: Any] {
    guard let raw = CGSessionCopyCurrentDictionary() as? [String: Any] else { return [:] }
    var out: [String: Any] = [:]
    for key in [
        "kCGSSessionUserNameKey",
        "kCGSSessionScreenIsLocked",
        "kCGSSessionOnConsoleKey",
        "kCGSSessionLoginDoneKey",
        "kCGSSessionUserIDKey",
        "kCGSSessionSecureInputPID",
    ] {
        if let value = raw[key] { out[key] = value }
    }
    return out
}

func windowRows(_ pid: Int32?) -> [[String: Any]] {
    let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    return info.filter { pid == nil || $0[kCGWindowOwnerPID as String] as? Int32 == pid }.map { window in
        var out: [String: Any] = [:]
        for (key, name) in [
            (kCGWindowNumber as String, "number"),
            (kCGWindowOwnerPID as String, "ownerPid"),
            (kCGWindowOwnerName as String, "ownerName"),
            (kCGWindowName as String, "name"),
            (kCGWindowLayer as String, "layer"),
            (kCGWindowAlpha as String, "alpha"),
            (kCGWindowIsOnscreen as String, "onscreen"),
        ] {
            if let value = window[key] { out[name] = value }
        }
        if let bounds = window[kCGWindowBounds as String] as? [String: Any] { out["bounds"] = bounds }
        return out
    }
}

func environment() -> [String: Any] {
    var inputMethods: [[String: Any]] = []
    for source in inputSources() {
        let id = sourceID(source)
        guard id.contains("Kotoeri") else { continue }
        inputMethods.append([
            "id": id,
            "enabled": (sourceProperty(source, kTISPropertyInputSourceIsEnabled) as Bool?) ?? false,
            "selected": (sourceProperty(source, kTISPropertyInputSourceIsSelected) as Bool?) ?? false,
        ])
    }
    return [
        "accessibilityTrusted": AXIsProcessTrusted(),
        "screenCaptureAccess": CGPreflightScreenCaptureAccess(),
        "frontmost": frontmost(),
        "session": sessionState(),
        "inputSource": currentSource(),
        "kotoeriSources": inputMethods,
    ]
}

func postKey(_ code: UInt16, _ modifiers: [String]) {
    var flags: CGEventFlags = []
    for flag in modifiers {
        switch flag {
        case "cmd": flags.insert(.maskCommand)
        case "alt": flags.insert(.maskAlternate)
        case "shift": flags.insert(.maskShift)
        case "ctrl": flags.insert(.maskControl)
        default: fail("Unknown modifier: \(flag)")
        }
    }
    let source = CGEventSource(stateID: .privateState)
    func post(_ key: UInt16, _ down: Bool, _ eventFlags: CGEventFlags, modifier: Bool = false) {
        guard let event = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down) else {
            fail("Could not create keyboard event")
        }
        if modifier { event.type = .flagsChanged }
        event.flags = eventFlags
        event.post(tap: .cghidEventTap)
        Thread.sleep(forTimeInterval: 0.04)
    }
    let modifierKeys: [(CGEventFlags, UInt16)] = [
        (.maskCommand, 55),
        (.maskShift, 56),
        (.maskAlternate, 58),
        (.maskControl, 59),
    ].filter { flags.contains($0.0) }
    for (_, key) in modifierKeys { post(key, true, flags, modifier: true) }
    for down in [true, false] { post(code, down, flags) }
    for (_, key) in modifierKeys { post(key, false, [], modifier: true) }
}

let args = Array(CommandLine.arguments.dropFirst())
guard let command = args.first else {
    fail("Expected environment/frontmost/session/windows/source/enable-source/select-source/activate/key")
}

switch command {
case "environment":
    printJSON(environment())
case "frontmost":
    printJSON(frontmost())
case "session":
    printJSON(sessionState())
case "windows":
    let pid = args.count > 1 ? Int32(args[1]) : nil
    printJSON(windowRows(pid))
case "source":
    if args.count == 1 {
        print(currentSource())
    } else {
        guard let source = findSource(args[1]) else { fail("Input source is not installed: \(args[1])") }
        guard TISSelectInputSource(source) == noErr else { fail("Input source is not enabled: \(args[1])") }
        print(currentSource())
    }
case "enable-source":
    guard args.count == 2, let source = findSource(args[1]) else { fail("Input source is not installed: \(args.dropFirst().first ?? "")") }
    let status = TISEnableInputSource(source)
    printJSON(["id": args[1], "status": status])
case "disable-source":
    guard args.count == 2, let source = findSource(args[1]) else { fail("Input source is not installed: \(args.dropFirst().first ?? "")") }
    let status = TISDisableInputSource(source)
    printJSON(["id": args[1], "status": status])
case "select-source":
    guard args.count == 2, let source = findSource(args[1]) else { fail("Input source is not installed: \(args.dropFirst().first ?? "")") }
    let status = TISSelectInputSource(source)
    printJSON(["id": args[1], "status": status, "current": currentSource()])
case "activate":
    guard args.count == 2, let pid = Int32(args[1]), let app = NSRunningApplication(processIdentifier: pid) else {
        fail("Expected live app PID")
    }
    app.activate(options: [.activateAllWindows, .activateIgnoringOtherApps])
    Thread.sleep(forTimeInterval: 0.25)
    printJSON(frontmost())
case "key":
    guard args.count > 1, let code = UInt16(args[1]) else { fail("Expected virtual key code") }
    postKey(code, Array(args.dropFirst(2)))
case "kotoeri":
    printJSON((inputSources().compactMap { source -> [String: Any]? in
        let id = sourceID(source)
        guard id.contains("Kotoeri") else { return nil }
        return [
            "id": id,
            "enabled": (sourceProperty(source, kTISPropertyInputSourceIsEnabled) as Bool?) ?? false,
            "selected": (sourceProperty(source, kTISPropertyInputSourceIsSelected) as Bool?) ?? false,
        ]
    }))
default:
    fail("Unknown command: \(command)")
}
