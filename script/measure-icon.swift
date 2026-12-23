// Measure app icons as macOS hands them out, in numbers, on a Mac:
//   swift script/measure-icon.swift <Jnana.app> <other.app>...
// For each app at 512 and 128 px: the box of the opaque tile, the box of
// anything drawn at all, and the alpha just outside each edge (the outer
// shadow). For the first app, which must be Jnana, also the background's
// brightness under the mark and beside it (lower under it: the layers' shadow).
// It reads the apps and writes nothing but text.
import AppKit

func render(_ path: String, _ size: Int) -> NSBitmapImageRep {
    let image = NSWorkspace.shared.icon(forFile: path)
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    image.draw(in: NSRect(x: 0, y: 0, width: size, height: size), from: .zero, operation: .copy, fraction: 1)
    NSGraphicsContext.restoreGraphicsState()
    return rep
}

// Rows count from the top.
func alpha(_ rep: NSBitmapImageRep, _ x: Int, _ y: Int) -> CGFloat {
    guard x >= 0, y >= 0, x < rep.pixelsWide, y < rep.pixelsHigh else { return 0 }
    return rep.colorAt(x: x, y: y)?.alphaComponent ?? 0
}

func box(_ rep: NSBitmapImageRep, above: CGFloat) -> (x0: Int, y0: Int, x1: Int, y1: Int)? {
    var (x0, y0, x1, y1) = (Int.max, Int.max, -1, -1)
    for y in 0..<rep.pixelsHigh {
        for x in 0..<rep.pixelsWide where alpha(rep, x, y) > above {
            (x0, y0, x1, y1) = (min(x0, x), min(y0, y), max(x1, x), max(y1, y))
        }
    }
    return x1 < 0 ? nil : (x0, y0, x1, y1)
}

func brightness(_ rep: NSBitmapImageRep, _ x: Int, _ y: Int) -> Int {
    guard let c = rep.colorAt(x: x, y: y) else { return 0 }
    return Int((255 * (0.2126 * c.redComponent + 0.7152 * c.greenComponent + 0.0722 * c.blueComponent)).rounded())
}

let apps = Array(CommandLine.arguments.dropFirst())
if apps.isEmpty {
    print("usage: swift script/measure-icon.swift <Jnana.app> <other.app>...")
    exit(2)
}
for (index, path) in apps.enumerated() {
    guard FileManager.default.fileExists(atPath: path) else {
        print("\(path): not found")
        continue
    }
    for size in [512, 128] {
        let rep = render(path, size)
        print("\n\((path as NSString).lastPathComponent) at \(size) px")
        guard let tile = box(rep, above: 0.98), let drawn = box(rep, above: 0.004) else {
            print("  no opaque pixels")
            continue
        }
        print("  tile (opaque)  x \(tile.x0)...\(tile.x1)  y \(tile.y0)...\(tile.y1)  (\(tile.x1 - tile.x0 + 1) x \(tile.y1 - tile.y0 + 1))")
        print("  anything drawn x \(drawn.x0)...\(drawn.x1)  y \(drawn.y0)...\(drawn.y1)")
        let (midX, midY) = ((tile.x0 + tile.x1) / 2, (tile.y0 + tile.y1) / 2)
        // Distances as at 512 px, scaled to this size.
        let steps = [2, 6, 12, 20].map { max(1, $0 * size / 512) }
        func outside(_ at: (Int) -> (Int, Int)) -> String {
            steps.map { d in
                let (x, y) = at(d)
                return "\(d)px=\(String(format: "%.3f", Double(alpha(rep, x, y))))"
            }.joined(separator: "  ")
        }
        print("  alpha above    \(outside { (midX, tile.y0 - $0) })")
        print("  alpha below    \(outside { (midX, tile.y1 + $0) })")
        print("  alpha left     \(outside { (tile.x0 - $0, midY) })")
        print("  alpha right    \(outside { (tile.x1 + $0, midY) })")
        if index == 0 {
            // The mark's lowest corner is 87 % down the tile, in the middle;
            // the same row 12 % in from the left is bare background.
            let (w, h) = (Double(tile.x1 - tile.x0 + 1), Double(tile.y1 - tile.y0 + 1))
            let beside = tile.x0 + Int(0.12 * w)
            // The ink tile is dark to begin with, so both numbers are shown: a
            // shadow can only take away what is there.
            let under = [0.875, 0.89, 0.91, 0.94].map { f -> String in
                let y = tile.y0 + Int(f * h)
                return "\(Int(f * 100))%=\(brightness(rep, midX, y))/\(brightness(rep, beside, y))"
            }.joined(separator: "  ")
            print("  brightness under the mark / beside it (0-255): \(under)")
        }
    }
}
