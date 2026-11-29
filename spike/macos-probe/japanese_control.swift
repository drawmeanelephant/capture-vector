import AppKit
import Foundation

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "/tmp/cv-japanese-control.jsonl"
let initial = CommandLine.arguments.count > 2 ? CommandLine.arguments[2] : "caf"
let app = NSApplication.shared
app.setActivationPolicy(.regular)
let window = NSWindow(
    contentRect: NSRect(x: 350, y: 200, width: 800, height: 400),
    styleMask: [.titled, .closable, .resizable],
    backing: .buffered,
    defer: false
)
window.title = "Capture Vector Japanese control"
let text = NSTextView(frame: NSRect(x: 0, y: 0, width: 800, height: 400))
text.string = initial
text.setSelectedRange(NSRange(location: (initial as NSString).length, length: 0))
window.contentView = text
window.makeKeyAndOrderFront(nil)
window.makeFirstResponder(text)
app.activate(ignoringOtherApps: true)

func rangeFields(_ range: NSRange) -> [String: Any] {
    if range.location == NSNotFound {
        return ["location": -1, "length": 0]
    }
    return ["location": range.location, "length": range.length]
}

func writeState() {
    let marked = text.markedRange()
    let selected = text.selectedRange()
    let value: [String: Any] = [
        "at": Date().timeIntervalSince1970,
        "string": text.string,
        "marked": rangeFields(marked),
        "selected": rangeFields(selected),
    ]
    guard let data = try? JSONSerialization.data(withJSONObject: value, options: [.sortedKeys]) else { return }
    let line = data + Data("\n".utf8)
    if let handle = try? FileHandle(forWritingTo: URL(fileURLWithPath: out)) {
        handle.seekToEndOfFile()
        try? handle.write(contentsOf: line)
        try? handle.close()
    } else {
        try? line.write(to: URL(fileURLWithPath: out), options: .atomic)
    }
}

FileManager.default.createFile(atPath: out, contents: Data())
Timer.scheduledTimer(withTimeInterval: 0.05, repeats: true) { _ in writeState() }
app.run()
