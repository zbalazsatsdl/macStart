#!/bin/sh
# Rebuilds resources/MacStart.icns from resources/icon.svg. Only needed after a
# change to the drawing. The bar shows the SVG itself.
set -eu
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
set="$work/MacStart.iconset"
mkdir "$set"

cat > "$work/draw.swift" <<'SWIFT'
import Cocoa
let image = NSImage(contentsOfFile: CommandLine.arguments[1])!
for size in [16, 32, 128, 256, 512] {
    for scale in [1, 2] {
        let pixels = size * scale
        let bitmap = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
            samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
            bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: bitmap)
        image.draw(in: NSRect(x: 0, y: 0, width: pixels, height: pixels))
        let name = "icon_\(size)x\(size)\(scale == 2 ? "@2x" : "").png"
        let file = URL(fileURLWithPath: CommandLine.arguments[2]).appendingPathComponent(name)
        try! bitmap.representation(using: .png, properties: [:])!.write(to: file)
    }
}
SWIFT
swift "$work/draw.swift" resources/icon.svg "$set"
iconutil --convert icns --output resources/MacStart.icns "$set"
echo "Built resources/MacStart.icns"
