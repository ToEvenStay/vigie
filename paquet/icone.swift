// Dessine l'icône de Vigie. Usage : swift icone.swift <dossier.iconset>
import AppKit

let out = CommandLine.arguments[1]
try FileManager.default.createDirectory(atPath: out, withIntermediateDirectories: true)

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8,
        samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(px) / 1024
    func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) -> NSBezierPath {
        NSBezierPath(roundedRect: NSRect(x: x * s, y: y * s, width: w * s, height: h * s), xRadius: r * s, yRadius: r * s)
    }
    NSGradient(starting: NSColor(srgbRed: 0.13, green: 0.17, blue: 0.23, alpha: 1),
               ending: NSColor(srgbRed: 0.22, green: 0.29, blue: 0.38, alpha: 1))!
        .draw(in: box(100, 100, 824, 824, 185), angle: 90)
    // Trois baies ; le voyant du haut est allumé.
    for (i, y) in [614, 442, 270].enumerated() {
        NSColor(white: 1, alpha: 0.93).setFill()
        box(252, CGFloat(y), 520, 140, 34).fill()
        (i == 0 ? NSColor(srgbRed: 0.16, green: 0.72, blue: 0.40, alpha: 1) : NSColor(white: 0.62, alpha: 1)).setFill()
        box(660, CGFloat(y) + 42, 56, 56, 28).fill()
        NSColor(white: 0.62, alpha: 1).setFill()
        box(308, CGFloat(y) + 58, 200, 24, 12).fill()
    }
    return rep.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try draw(size).write(to: URL(fileURLWithPath: "\(out)/icon_\(size)x\(size).png"))
    try draw(size * 2).write(to: URL(fileURLWithPath: "\(out)/icon_\(size)x\(size)@2x.png"))
}
