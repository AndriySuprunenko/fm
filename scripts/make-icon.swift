// Draws the fm app icon (1024×1024 PNG): a dark rounded square showing the
// three panes (1 : 4 : 3) with a highlighted row, like the app itself.
//
// Usage: swift scripts/make-icon.swift assets/icon.png

import AppKit

let out = CommandLine.arguments.count > 1 ? CommandLine.arguments[1] : "icon.png"
let size: CGFloat = 1024

let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: Int(size), pixelsHigh: Int(size),
    bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
    colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
NSGraphicsContext.saveGraphicsState()
NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)

func rgb(_ hex: UInt32, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat((hex >> 16) & 0xff) / 255, green: CGFloat((hex >> 8) & 0xff) / 255,
            blue: CGFloat(hex & 0xff) / 255, alpha: alpha)
}

// macOS icon grid: an 824 pt rounded square centered in 1024, with a shadow.
let tile = NSRect(x: 100, y: 100, width: 824, height: 824)
let tilePath = NSBezierPath(roundedRect: tile, xRadius: 185, yRadius: 185)
NSGraphicsContext.saveGraphicsState()
let shadow = NSShadow()
shadow.shadowColor = rgb(0x000000, 0.35)
shadow.shadowBlurRadius = 28
shadow.shadowOffset = NSSize(width: 0, height: -12)
shadow.set()
rgb(0x1b1f27).setFill()
tilePath.fill()
NSGraphicsContext.restoreGraphicsState()
NSGradient(starting: rgb(0x262c38), ending: rgb(0x14171d))!.draw(in: tilePath, angle: -90)

// Path bar along the top.
let inner = tile.insetBy(dx: 70, dy: 70)
let barHeight: CGFloat = 46
let bar = NSRect(x: inner.minX, y: inner.maxY - barHeight, width: inner.width, height: barHeight)
rgb(0x6ea0ff, 0.9).setFill()
var x = bar.minX
for w in [CGFloat(70), 110, 90] {
    NSBezierPath(roundedRect: NSRect(x: x, y: bar.minY + 12, width: w, height: 22), xRadius: 11, yRadius: 11).fill()
    x += w + 26
}

// Three panes, 1 : 4 : 3.
let panesTop = bar.minY - 28
let panes = NSRect(x: inner.minX, y: inner.minY, width: inner.width, height: panesTop - inner.minY)
let gap: CGFloat = 18
let unit = (panes.width - 2 * gap) / 8
let columns = [
    NSRect(x: panes.minX, y: panes.minY, width: unit, height: panes.height),
    NSRect(x: panes.minX + unit + gap, y: panes.minY, width: unit * 4, height: panes.height),
    NSRect(x: panes.minX + unit * 5 + gap * 2, y: panes.minY, width: unit * 3, height: panes.height),
]
for c in columns {
    rgb(0xffffff, 0.06).setFill()
    NSBezierPath(roundedRect: c, xRadius: 26, yRadius: 26).fill()
}

// Rows: a few lines per pane, with the cursor row highlighted in the middle.
let rowHeight: CGFloat = 30
let rowGap: CGFloat = 26
func rows(in col: NSRect, count: Int, widths: [CGFloat], color: NSColor, highlight: Int? = nil) {
    for i in 0..<count {
        let y = col.maxY - 40 - CGFloat(i) * (rowHeight + rowGap) - rowHeight
        let frame = NSRect(x: col.minX + 22, y: y, width: (col.width - 44) * widths[i % widths.count], height: rowHeight)
        if i == highlight {
            rgb(0x6ea0ff).setFill()
            NSBezierPath(roundedRect: NSRect(x: col.minX + 12, y: y - 10, width: col.width - 24, height: rowHeight + 20),
                         xRadius: 16, yRadius: 16).fill()
            rgb(0x10131a).setFill()
        } else {
            color.setFill()
        }
        NSBezierPath(roundedRect: frame, xRadius: rowHeight / 2, yRadius: rowHeight / 2).fill()
    }
}
rows(in: columns[0], count: 5, widths: [1.0], color: rgb(0x6ea0ff, 0.55))
rows(in: columns[1], count: 9, widths: [0.55, 0.8, 0.45, 0.7, 0.6, 0.85, 0.5], color: rgb(0xd8dee9, 0.75), highlight: 2)
rows(in: columns[2], count: 7, widths: [0.8, 0.95, 0.6, 0.9, 0.7], color: rgb(0x78c878, 0.6))

NSGraphicsContext.restoreGraphicsState()
let png = rep.representation(using: .png, properties: [:])!
try! png.write(to: URL(fileURLWithPath: out))
print("wrote \(out)")
