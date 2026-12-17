import SwiftUI

/// Setup's background (brand/DESIGN.md, "Setup and the app"): paper white
/// with a halftone field of ink dots whose size rolls like waves.
///
/// Every dot sits on a fixed grid. Its radius comes from drifting 3D simplex
/// noise: n = |snoise(x·f, y·f, t·speed)|, then n^gamma. Ink only, greyed by
/// size (25–70 % opacity). Reduce Motion, or a hidden window, holds a still frame.
struct DotWaves: View {
    struct Params {
        /// Grid cell, in points.
        var cell: CGFloat = 9
        /// Noise frequency per point of the shorter window side (uv = p / min(w, h)).
        var frequency: Double = 1.8
        /// Noise units per second along the time axis.
        var speed: Double = 0.07
        /// Drift of the field to the right, in uv per second (waves roll across).
        var drift: Double = 0.025
        var gamma: Double = 1.7
        /// Largest dot radius, as a fraction of the cell.
        var maxRadius: CGFloat = 0.46
        /// Smallest radius drawn, in points.
        var minRadius: CGFloat = 0.45
        var minOpacity: Double = 0.25
        var maxOpacity: Double = 0.70
        var fps: Double = 24
    }

    var params = Params()
    /// A fixed time for screenshots and still frames.
    var still: Double?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @ViewState private var shown = false

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / params.fps, paused: reduceMotion || still != nil || !shown)) { ctx in
            let t = still ?? (reduceMotion ? 12 : ctx.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 100_000))
            Canvas(rendersAsynchronously: true) { g, size in
                draw(g, size: size, time: t)
            }
        }
        .background(Color.white)
        .onAppear { shown = true }
        .onDisappear { shown = false }
        .accessibilityHidden(true)
    }

    func draw(_ g: GraphicsContext, size: CGSize, time t: Double) {
        let p = params
        let unit = Double(min(size.width, size.height))
        guard unit > 0 else { return }
        let cols = Int(size.width / p.cell) + 1, rows = Int(size.height / p.cell) + 1
        let z = t * p.speed, shift = t * p.drift
        for j in 0..<rows {
            for i in 0..<cols {
                let x = (CGFloat(i) + 0.5) * p.cell, y = (CGFloat(j) + 0.5) * p.cell
                let u = Double(x) / unit - shift, v = Double(y) / unit
                let n = pow(abs(Simplex.noise(u * p.frequency, v * p.frequency, z)), p.gamma)
                let r = CGFloat(n) * p.cell * p.maxRadius * 1.6
                guard r >= p.minRadius else { continue }
                let rr = min(r, p.cell * p.maxRadius)
                let a = p.minOpacity + (p.maxOpacity - p.minOpacity) * Double(rr / (p.cell * p.maxRadius))
                g.fill(Path(ellipseIn: CGRect(x: x - rr, y: y - rr, width: rr * 2, height: rr * 2)),
                       with: .color(Color(red: 0.043, green: 0.043, blue: 0.047).opacity(a)))
            }
        }
    }
}

/// 3D simplex noise (Gustavson), output about -1...1.
enum Simplex {
    private static let grad: [(Double, Double, Double)] = [
        (1, 1, 0), (-1, 1, 0), (1, -1, 0), (-1, -1, 0), (1, 0, 1), (-1, 0, 1),
        (1, 0, -1), (-1, 0, -1), (0, 1, 1), (0, -1, 1), (0, 1, -1), (0, -1, -1),
    ]
    private static let perm: [Int] = {
        var p = Array(0..<256)
        var seed: UInt64 = 0x5EED_F11C  // fixed: the same waves on every machine
        for i in stride(from: 255, to: 0, by: -1) {
            seed = seed &* 6364136223846793005 &+ 1442695040888963407
            let j = Int((seed >> 33) % UInt64(i + 1))
            p.swapAt(i, j)
        }
        return p + p
    }()

    static func noise(_ xin: Double, _ yin: Double, _ zin: Double) -> Double {
        let f3 = 1.0 / 3.0, g3 = 1.0 / 6.0
        let s = (xin + yin + zin) * f3
        let i = Int(floor(xin + s)), j = Int(floor(yin + s)), k = Int(floor(zin + s))
        let t = Double(i + j + k) * g3
        let x0 = xin - (Double(i) - t), y0 = yin - (Double(j) - t), z0 = zin - (Double(k) - t)
        let (i1, j1, k1, i2, j2, k2): (Int, Int, Int, Int, Int, Int)
        if x0 >= y0 {
            if y0 >= z0 { (i1, j1, k1, i2, j2, k2) = (1, 0, 0, 1, 1, 0) }
            else if x0 >= z0 { (i1, j1, k1, i2, j2, k2) = (1, 0, 0, 1, 0, 1) }
            else { (i1, j1, k1, i2, j2, k2) = (0, 0, 1, 1, 0, 1) }
        } else {
            if y0 < z0 { (i1, j1, k1, i2, j2, k2) = (0, 0, 1, 0, 1, 1) }
            else if x0 < z0 { (i1, j1, k1, i2, j2, k2) = (0, 1, 0, 0, 1, 1) }
            else { (i1, j1, k1, i2, j2, k2) = (0, 1, 0, 1, 1, 0) }
        }
        let x1 = x0 - Double(i1) + g3, y1 = y0 - Double(j1) + g3, z1 = z0 - Double(k1) + g3
        let x2 = x0 - Double(i2) + 2 * g3, y2 = y0 - Double(j2) + 2 * g3, z2 = z0 - Double(k2) + 2 * g3
        let x3 = x0 - 1 + 3 * g3, y3 = y0 - 1 + 3 * g3, z3 = z0 - 1 + 3 * g3
        let ii = i & 255, jj = j & 255, kk = k & 255
        func corner(_ gi: Int, _ x: Double, _ y: Double, _ z: Double) -> Double {
            var t = 0.6 - x * x - y * y - z * z
            guard t > 0 else { return 0 }
            t *= t
            let g = grad[gi % 12]
            return t * t * (g.0 * x + g.1 * y + g.2 * z)
        }
        let n0 = corner(perm[ii + perm[jj + perm[kk]]], x0, y0, z0)
        let n1 = corner(perm[ii + i1 + perm[jj + j1 + perm[kk + k1]]], x1, y1, z1)
        let n2 = corner(perm[ii + i2 + perm[jj + j2 + perm[kk + k2]]], x2, y2, z2)
        let n3 = corner(perm[ii + 1 + perm[jj + 1 + perm[kk + 1]]], x3, y3, z3)
        return 32 * (n0 + n1 + n2 + n3)
    }
}
