import AppKit
import SwiftUI

private struct ChromeOutline: Shape {
    let thickness: CGFloat
    let panel: CGRect

    func path(in bounds: CGRect) -> Path {
        let edge = min(thickness, bounds.height, bounds.width)
        var points = [
            CGPoint(x: 0, y: 0),
            CGPoint(x: bounds.maxX, y: 0),
            CGPoint(x: bounds.maxX, y: edge),
        ]
        if !panel.isEmpty && panel.minY == edge {
            points += [
                CGPoint(x: panel.maxX, y: edge),
                CGPoint(x: panel.maxX, y: panel.maxY),
                CGPoint(x: panel.minX, y: panel.maxY),
                CGPoint(x: panel.minX, y: edge),
            ]
        }
        points.append(CGPoint(x: edge, y: edge))
        if !panel.isEmpty && panel.minX == edge {
            points += [
                CGPoint(x: edge, y: panel.minY),
                CGPoint(x: panel.maxX, y: panel.minY),
                CGPoint(x: panel.maxX, y: panel.maxY),
                CGPoint(x: edge, y: panel.maxY),
            ]
        }
        points += [
            CGPoint(x: edge, y: bounds.maxY),
            CGPoint(x: 0, y: bounds.maxY),
        ]
        var outline = Path()
        let first = points[0]
        let second = points[1]
        outline.move(to: CGPoint(x: (first.x + second.x) / 2, y: (first.y + second.y) / 2))
        for index in 1...points.count {
            let previous = points[index - 1]
            let corner = points[index % points.count]
            let next = points[(index + 1) % points.count]
            // Match the rectangular cutout in the webpage at the inside edges.
            let outer = (corner.x == 0 || corner.x == bounds.maxX)
                && (corner.y == 0 || corner.y == bounds.maxY)
            let radius = outer ? min(12, hypot(corner.x - previous.x, corner.y - previous.y) / 2,
                                     hypot(next.x - corner.x, next.y - corner.y) / 2) : 0
            if radius > 0 {
                outline.addArc(tangent1End: corner, tangent2End: next, radius: radius)
            } else {
                outline.addLine(to: corner)
            }
        }
        outline.closeSubpath()
        return outline
    }
}

private struct Chrome: View {
    let thickness: CGFloat
    let panel: CGRect

    var body: some View {
        let outline = ChromeOutline(thickness: thickness, panel: panel)
        ZStack {
            LinearGradient(colors: [Color(red: 0.09, green: 0.12, blue: 0.19),
                                    Color(red: 0.05, green: 0.06, blue: 0.10)],
                           startPoint: .topLeading, endPoint: .bottomTrailing)
            if #available(macOS 26.0, *) {
                GlassEffectContainer(spacing: 0) {
                    Color.clear
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .glassEffect(.regular.tint(.black.opacity(0.40)), in: outline)
                }
            } else {
                outline.fill(.regularMaterial)
            }
        }
    }
}

private final class ChromeHost: NSHostingView<Chrome> {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

@MainActor
@_cdecl("browsem_glass_create")
func createGlass() -> UnsafeMutableRawPointer {
    let view = ChromeHost(rootView: Chrome(thickness: 0, panel: .zero))
    view.sizingOptions = []
    view.safeAreaRegions = []
    view.appearance = NSAppearance(named: .darkAqua)
    view.setAccessibilityHidden(true)
    return Unmanaged.passRetained(view).toOpaque()
}

@MainActor
@_cdecl("browsem_glass_update")
func updateGlass(
    _ pointer: UnsafeMutableRawPointer, _ thickness: Double,
    _ x: Double, _ y: Double, _ width: Double, _ height: Double
) {
    let view = Unmanaged<ChromeHost>.fromOpaque(pointer).takeUnretainedValue()
    view.rootView = Chrome(
        thickness: thickness, panel: CGRect(x: x, y: y, width: width, height: height)
    )
}
