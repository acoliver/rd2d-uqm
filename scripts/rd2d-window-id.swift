#!/usr/bin/env swift
import AppKit
import CoreGraphics
import Foundation

// Resolve exactly one on-screen layer-0 window for a PID and its expected
// client geometry. The geometry is required so an extra same-PID window cannot
// be mistaken for the proof window: discovery succeeds only when the unique
// layer-0 candidate matches the expected size.
//
// The expected size is the client area in pixels, as the game reports it.
// Window bounds are in points and include the title bar, so a candidate
// matches when, at the backing scale of some attached screen, its bounds equal
// either the client area alone (a borderless or full-screen window) or the
// frame of a titled window around that client area.
guard CommandLine.arguments.count == 4 else {
    FileHandle.standardError.write("usage: rd2d-window-id <pid> <expected-width> <expected-height>\n".data(using: .utf8)!)
    exit(2)
}
guard let pid = Int(CommandLine.arguments[1]) else {
    FileHandle.standardError.write("invalid PID\n".data(using: .utf8)!)
    exit(2)
}
guard let expectedWidth = Double(CommandLine.arguments[2]), expectedWidth > 0,
      let expectedHeight = Double(CommandLine.arguments[3]), expectedHeight > 0 else {
    FileHandle.standardError.write("expected geometry must be positive numbers\n".data(using: .utf8)!)
    exit(2)
}

let titled: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable]
var scales = Set(NSScreen.screens.map { Double($0.backingScaleFactor) })
scales.insert(1)
// Each acceptable (width, height) in points.
var accepted: [(Double, Double)] = []
for scale in scales {
    let client = NSRect(x: 0, y: 0, width: expectedWidth / scale, height: expectedHeight / scale)
    let frame = NSWindow.frameRect(forContentRect: client, styleMask: titled)
    accepted.append((Double(client.width), Double(client.height)))
    accepted.append((Double(frame.width), Double(frame.height)))
}

let opts: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let infoList = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else {
    exit(1)
}

var matches: [Int] = []
var seen: [String] = []
for info in infoList {
    guard let ownerPID = info[kCGWindowOwnerPID as String] as? Int,
          let layer = info[kCGWindowLayer as String] as? Int,
          let bounds = info[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double,
          let height = bounds["Height"] as? Double,
          let windowNumber = info[kCGWindowNumber as String] as? Int else { continue }
    guard ownerPID == pid && layer == 0 && width >= 100 && height >= 100 else { continue }
    seen.append("\(Int(width))x\(Int(height))")
    if accepted.contains(where: { abs(width - $0.0) <= 2 && abs(height - $0.1) <= 2 }) {
        matches.append(windowNumber)
    }
}
guard matches.count == 1, let windowNumber = matches.first else {
    let sizes = seen.isEmpty ? "none" : seen.joined(separator: ", ")
    FileHandle.standardError.write("expected one unique on-screen window for pid \(pid) with client \(Int(expectedWidth))x\(Int(expectedHeight)) px, found \(matches.count) (layer-0 windows in points: \(sizes))\n".data(using: .utf8)!)
    exit(1)
}
print(windowNumber)
exit(0)
