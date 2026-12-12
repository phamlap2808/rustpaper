// Lists all on-screen windows and prints LIBRARY_WINDOW_FOUND when a
// rustpaper-owned window at the normal (layer 0) level is at least 900x600.
// Used by QA to verify the library window exists (GOAL.md AC26 / §7).
import Cocoa

let windowList = CGWindowListCopyWindowInfo([.optionAll], kCGNullWindowID) as? [[String: Any]]
let rustpaperWindows = windowList?.filter { dict in
    guard let owner = dict[kCGWindowOwnerName as String] as? String, owner == "rustpaper",
          let layer = dict[kCGWindowLayer as String] as? Int, layer == 0,
          let bounds = dict[kCGWindowBounds as String] as? [String: Any],
          let width = bounds["Width"] as? Double, let height = bounds["Height"] as? Double
    else { return false }
    return width >= 900 && height >= 600
}
if let windows = rustpaperWindows, !windows.isEmpty {
    print("LIBRARY_WINDOW_FOUND")
}
