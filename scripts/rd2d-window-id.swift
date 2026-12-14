#!/usr/bin/env swift
import CoreGraphics
import Foundation

// Resolve exactly one on-screen layer-0 window for a PID and optional expected
// client geometry. The proof harness passes the expected size so an extra
// same-PID window cannot be mistaken for the proof window: discovery succeeds
// only when the unique layer-0 candidate matches the expected identity.
guard CommandLine.arguments.count >= 2, CommandLine.arguments.count <= 4 else {
    FileHandle.standardError.write("usage: rd2d-window-id <pid> [expected-width expected-height]\n".data(using: .utf8)!)
    exit(2)
}
guard let pid = Int(CommandLine.arguments[1]) else {
    FileHandle.standardError.write("invalid PID\n".data(using: .utf8)!)
    exit(2)
}
var expectedWidth: Double?
var expectedHeight: Double?
if CommandLine.arguments.count == 4 {
    guard let width = Double(CommandLine.arguments[2]), width > 0,
          let height = Double(CommandLine.arguments[3]), height > 0 else {
        FileHandle.standardError.write("expected geometry must be positive numbers\n".data(using: .utf8)!)
        exit(2)
    }
    expectedWidth = width
    expectedHeight = height
}

let opts: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let infoList = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else {
    exit(1)
}

var matches: [Int] = []
for info in infoList {
    guard let ownerPID = info[kCGWindowOwnerPID as String] as? Int,
          let layer = info[kCGWindowLayer as String] as? Int,
          let bounds = info[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double,
          let height = bounds["Height"] as? Double,
          let windowNumber = info[kCGWindowNumber as String] as? Int else { continue }
    if ownerPID == pid && layer == 0 && width >= 100 && height >= 100 {
        if let expectedWidth, let expectedHeight {
            if abs(width - expectedWidth) <= 2, abs(height - expectedHeight) <= 2 {
                matches.append(windowNumber)
            }
        } else {
            matches.append(windowNumber)
        }
    }
}
guard matches.count == 1, let windowNumber = matches.first else {
    FileHandle.standardError.write("expected one unique on-screen window for pid \(pid), found \(matches.count)\n".data(using: .utf8)!)
    exit(1)
}
print(windowNumber)
exit(0)