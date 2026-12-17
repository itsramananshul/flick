import SwiftUI

struct Sail: Shape {
    func path(in rect: CGRect) -> Path {
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: rect.midX + (x - 53) * rect.height / 80,
                    y: rect.midY + (y - 51) * rect.height / 80)
        }
        var path = Path()
        path.move(to: p(24,14))
        path.addCurve(to: p(82,56), control1: p(50,26), control2: p(70,40))
        path.addCurve(to: p(56,62), control1: p(70,56), control2: p(62,58))
        path.addCurve(to: p(44,88), control1: p(52,70), control2: p(48,78))
        path.addCurve(to: p(24,14), control1: p(36,64), control2: p(30,40))
        path.closeSubpath()
        return path.union(path.strokedPath(.init(lineWidth: rect.height * 0.075, lineJoin: .round)))
    }
}

