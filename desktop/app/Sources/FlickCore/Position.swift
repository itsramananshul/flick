import Foundation

/// The value of `set #N "35%"`, `set #N "0:12"` or `set #N "7"`: where a
/// slider, a timeline or a volume control goes.
public enum Position: Equatable, Sendable {
    case percent(Double)
    case seconds(Double)
    case number(Double)

    public init?(_ text: String) {
        let t = text.trimmingCharacters(in: .whitespaces)
        if t.hasSuffix("%") {
            guard let v = Self.number(String(t.dropLast())), (0...100).contains(v) else { return nil }
            self = .percent(v)
        } else if t.contains(":") {
            let parts = t.split(separator: ":", omittingEmptySubsequences: false).map { Self.number(String($0)) }
            guard (2...3).contains(parts.count), !parts.contains(nil) else { return nil }
            let v = parts.compactMap { $0 }
            guard v.allSatisfy({ $0 >= 0 }), v.dropFirst().allSatisfy({ $0 < 60 }) else { return nil }
            self = .seconds(v.reduce(0) { $0 * 60 + $1 })
        } else if let v = Self.number(t) {
            self = .number(v)
        } else {
            return nil
        }
    }

    private static func number(_ s: String) -> Double? {
        let t = s.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: ",", with: ".")
        guard t.range(of: #"^-?\d{1,9}(\.\d{1,6})?$"#, options: .regularExpression) != nil else { return nil }
        return Double(t)
    }

    /// The value in the control's own units; nil when it does not reach that far.
    public func target(min lo: Double, max hi: Double) -> Double? {
        guard lo.isFinite, hi.isFinite, hi > lo else { return nil }
        switch self {
        case .percent(let p): return lo + (hi - lo) * p / 100
        case .seconds(let v), .number(let v): return (lo...hi).contains(v) ? v : nil
        }
    }

    /// How near counts as there: half a percent of the range, and for a time half a second.
    public func tolerance(min lo: Double, max hi: Double) -> Double {
        if case .seconds = self { return Swift.max(0.5, (hi - lo) * 0.001) }
        return (hi - lo) * 0.005
    }

    /// "12 of 0 to 63.4", with what the control itself says ("0:12") in front.
    public static func shown(_ value: Double, min lo: Double, max hi: Double, says: String?) -> String {
        func f(_ v: Double) -> String { String(format: "%g", (v * 100).rounded() / 100) }
        let plain = "\(f(value)) (it runs from \(f(lo)) to \(f(hi)))"
        guard let says = says?.trimmingCharacters(in: .whitespacesAndNewlines), !says.isEmpty, Double(says) == nil else { return plain }
        return "\(says.prefix(60)): \(plain)"
    }
}
