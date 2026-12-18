import Foundation

/// What a click at a point presses, from the element Accessibility finds
/// there (`ax.query` with `at`, capability `ax.hit`). The brain's safety
/// gate asks before a click on a Close or Quit button, and the element table
/// can leave one out. Pure rules, so they are testable without the
/// Accessibility API.
public enum PointTarget {
    /// Ancestors that may stand for the element under the point (the icon
    /// or text inside a button is the button).
    public static let depth = 4

    static let pressed: Set<String> = [
        "AXButton", "AXMenuItem", "AXMenuBarItem", "AXMenuButton", "AXPopUpButton", "AXTab", "AXLink",
        "AXCheckBox", "AXRadioButton", "AXDisclosureTriangle",
    ]

    /// The nearest pressable element from `hit` upwards, else `hit` itself.
    /// nil when any of them is a password field: never named.
    public static func pick<N: ContextNode>(from hit: N) -> N? {
        var chain: [(node: N, role: String)] = []
        var next: N? = hit
        while let n = next, chain.count <= depth {
            let role = n.role
            if ElementContext.isSecure(role: role, subrole: n.subrole) { return nil }
            if !chain.isEmpty, role == "AXWindow" || role == "AXApplication" { break }
            chain.append((n, role))
            next = n.parent
        }
        return chain.first { pressed.contains($0.role) }?.node ?? hit
    }

    /// A window's red button often has no title or description. Its subrole
    /// is the same in every language, so it is named here.
    public static func label(_ label: String, title: String, subrole: String) -> String {
        subrole == "AXCloseButton" && label.isEmpty && title.isEmpty ? "close button" : label
    }
}
