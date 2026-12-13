#!/usr/bin/env swift
import CoreGraphics
import Foundation

guard CommandLine.arguments.count == 2, let pid = Int(CommandLine.arguments[1]) else {
    FileHandle.standardError.write("usage: rd2d-window-id <pid>\n".data(using: .utf8)!)
    exit(2)
}

let opts: CGWindowListOption = [.optionOnScreenOnly, .excludeDesktopElements]
guard let infoList = CGWindowListCopyWindowInfo(opts, kCGNullWindowID) as? [[String: Any]] else {
    exit(1)
}

for info in infoList {
    guard let ownerPID = info[kCGWindowOwnerPID as String] as? Int,
          let layer = info[kCGWindowLayer as String] as? Int,
          let bounds = info[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double,
          let height = bounds["Height"] as? Double,
          let windowNumber = info[kCGWindowNumber as String] as? Int else { continue }
    if ownerPID == pid && layer == 0 && width >= 100 && height >= 100 {
        print(windowNumber)
        exit(0)
    }
}
exit(1)