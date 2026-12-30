// Draws the app's icon at every size a Mac wants:
// swift app/icon/make.swift && iconutil -c icns app/icon/segue.iconset -o app/icon/segue.icns
//
// The mark is the one in mark.svg. Here its edges are put on whole pixels, so
// that the gap between its halves stays sharp when it is small.
import AppKit

let folder = URL(fileURLWithPath: CommandLine.arguments[0]).deletingLastPathComponent()
let set = folder.appendingPathComponent("segue.iconset")
try FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)

func color(_ hex: Int) -> CGColor {
    let part = { (shift: Int) in CGFloat((hex >> shift) & 255) / 255 }
    return CGColor(srgbRed: part(16), green: part(8), blue: part(0), alpha: 1)
}

func draw(_ pixels: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
        bytesPerRow: 0, bitsPerPixel: 0)!
    let c = NSGraphicsContext(bitmapImageRep: rep)!.cgContext
    let size = CGFloat(pixels)
    // Apple's shape has a margin, but a tiny icon needs all the room it can get.
    let margin = pixels <= 32 ? size / 16 : (size * 100 / 1024).rounded()
    let tile = CGRect(x: 0, y: 0, width: size, height: size).insetBy(dx: margin, dy: margin)
    let radius = tile.width * 0.225
    c.saveGState()
    c.addPath(CGPath(roundedRect: tile, cornerWidth: radius, cornerHeight: radius, transform: nil))
    c.clip()
    let shade = CGGradient(
        colorsSpace: CGColorSpace(name: CGColorSpace.sRGB)!,
        colors: [color(0x353D3D), color(0x1B2020)] as CFArray, locations: [0, 1])!
    c.drawLinearGradient(
        shade, start: CGPoint(x: 0, y: tile.maxY), end: CGPoint(x: 0, y: tile.minY), options: [])
    c.restoreGState()

    // In mark.svg each half has a radius of 50, the gap is 8.4 and the right
    // half sits 34 lower.
    let unit = tile.height * (pixels <= 32 ? 0.7 : 0.6) / 134
    let gap = max(1, (8.4 * unit).rounded())
    let left = ((size - gap) / 2).rounded(.down)
    let r = 50 * unit
    let half = { (x: CGFloat, y: CGFloat, clockwise: Bool, fill: Int) in
        c.move(to: CGPoint(x: x, y: y + r))
        c.addArc(
            center: CGPoint(x: x, y: y), radius: r, startAngle: .pi / 2, endAngle: -.pi / 2,
            clockwise: clockwise)
        c.closePath()
        c.setFillColor(color(fill))
        c.fillPath()
    }
    half(left, size / 2 + 17 * unit, false, 0x6FE0A2)
    half(left + gap, size / 2 - 17 * unit, true, 0xF0F4F2)
    return rep.representation(using: .png, properties: [:])!
}

for points in [16, 32, 128, 256, 512] {
    try draw(points).write(to: set.appendingPathComponent("icon_\(points)x\(points).png"))
    try draw(points * 2).write(to: set.appendingPathComponent("icon_\(points)x\(points)@2x.png"))
}
