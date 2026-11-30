// Draws Design/icon.png, the 1024 × 1024 app icon: the notch, struck, and the
// sound dropping out of it. Run with `swift Design/icon.swift` from the repo root.
import AppKit

let size: CGFloat = 1024
let navyTop = NSColor(srgbRed: 0x2A / 255, green: 0x3A / 255, blue: 0x66 / 255, alpha: 1)
let navyBottom = NSColor(srgbRed: 0x16 / 255, green: 0x20 / 255, blue: 0x3A / 255, alpha: 1)
let gold = NSColor(srgbRed: 0xF2 / 255, green: 0xC1 / 255, blue: 0x4E / 255, alpha: 1)

// Apple's icon grid: an 824 pt body centred on the 1024 canvas. A superellipse
// gives the continuous corners a rounded rect can't.
func squircle(in r: CGRect, exponent n: CGFloat = 5) -> CGPath {
    let path = CGMutablePath()
    let a = r.width / 2, b = r.height / 2
    for i in 0...720 {
        let t = CGFloat(i) / 720 * 2 * .pi
        let c = cos(t), s = sin(t)
        let x = r.midX + a * (c < 0 ? -1 : 1) * pow(abs(c), 2 / n)
        let y = r.midY + b * (s < 0 ? -1 : 1) * pow(abs(s), 2 / n)
        i == 0 ? path.move(to: CGPoint(x: x, y: y)) : path.addLine(to: CGPoint(x: x, y: y))
    }
    path.closeSubpath()
    return path
}

let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: Int(size), pixelsHigh: Int(size), bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
    bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
let ctx = NSGraphicsContext.current!.cgContext
// Top-left origin, so the notch hangs from y = 100.
ctx.translateBy(x: 0, y: size)
ctx.scaleBy(x: 1, y: -1)

let body = CGRect(x: 100, y: 100, width: 824, height: 824)
let shape = squircle(in: body)

ctx.saveGState()
ctx.setShadow(offset: CGSize(width: 0, height: 10), blur: 28,
              color: NSColor.black.withAlphaComponent(0.35).cgColor)
ctx.addPath(shape)
ctx.setFillColor(navyBottom.cgColor)
ctx.fillPath()
ctx.restoreGState()

ctx.saveGState()
ctx.addPath(shape)
ctx.clip()
let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB),
                          colors: [navyTop.cgColor, navyBottom.cgColor] as CFArray,
                          locations: [0, 1])!
ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: body.minY),
                       end: CGPoint(x: 0, y: body.maxY), options: [])

// The notch: black, hanging from the top edge, ears flaring into it.
let notchWidth: CGFloat = 340, notchDepth: CGFloat = 96, ear: CGFloat = 26
let radius: CGFloat = 48
let left = size / 2 - notchWidth / 2, right = size / 2 + notchWidth / 2
let top = body.minY - 4, bottom = body.minY + notchDepth
let notch = CGMutablePath()
notch.move(to: CGPoint(x: left - ear, y: top))
notch.addLine(to: CGPoint(x: right + ear, y: top))
notch.addQuadCurve(to: CGPoint(x: right, y: top + ear + 4), control: CGPoint(x: right, y: top + 4))
notch.addLine(to: CGPoint(x: right, y: bottom - radius))
notch.addQuadCurve(to: CGPoint(x: right - radius, y: bottom), control: CGPoint(x: right, y: bottom))
notch.addLine(to: CGPoint(x: left + radius, y: bottom))
notch.addQuadCurve(to: CGPoint(x: left, y: bottom - radius), control: CGPoint(x: left, y: bottom))
notch.addLine(to: CGPoint(x: left, y: top + ear + 4))
notch.addQuadCurve(to: CGPoint(x: left - ear, y: top), control: CGPoint(x: left, y: top + 4))
notch.closeSubpath()
ctx.addPath(notch)
ctx.setFillColor(NSColor(srgbRed: 0.02, green: 0.025, blue: 0.04, alpha: 1).cgColor)
ctx.fillPath()

// The struck point, and the sound leaving it, fading as it spreads.
let center = CGPoint(x: size / 2, y: 425)
ctx.setFillColor(gold.cgColor)
ctx.fillEllipse(in: CGRect(x: center.x - 58, y: center.y - 58, width: 116, height: 116))
ctx.setLineCap(.round)
ctx.setLineWidth(46)
for (r, alpha) in [(145.0, 1.0), (240.0, 0.6), (335.0, 0.28)] as [(CGFloat, CGFloat)] {
    ctx.setStrokeColor(gold.withAlphaComponent(alpha).cgColor)
    ctx.addArc(center: center, radius: r, startAngle: .pi * 0.03, endAngle: .pi * 0.97, clockwise: false)
    ctx.strokePath()
}

// A hairline of light along the top edge, as on Apple's own icons.
ctx.addPath(shape)
ctx.setStrokeColor(NSColor.white.withAlphaComponent(0.10).cgColor)
ctx.setLineWidth(4)
ctx.strokePath()
ctx.restoreGState()

NSGraphicsContext.current = nil
try! rep.representation(using: .png, properties: [:])!
    .write(to: URL(fileURLWithPath: "Design/icon.png"))
