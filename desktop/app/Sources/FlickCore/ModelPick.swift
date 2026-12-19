import Foundation

/// One model a provider offers, from `flick models --provider <vendor> --json`
/// (src/flick/model_list.py). `images` is nil when the source does not say.
public struct ModelOption: Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let isDefault: Bool
    public let images: Bool?

    public init(id: String, name: String, isDefault: Bool = false, images: Bool? = nil) {
        self.id = id
        self.name = name
        self.isDefault = isDefault
        self.images = images
    }

    /// Flick looks at the screen: a model known not to take images is marked.
    public var noImages: Bool { images == false }
}

/// The model picker's logic: asking the brain, reading its answer, searching,
/// and remembering the choice per provider.
public enum ModelPick {
    public enum Answer: Equatable, Sendable {
        case models([ModelOption], source: String)
        case failed(String)
    }

    /// More than this many models: a search field above the list.
    public static let searchAbove = 12

    public static func needsSearch(_ count: Int) -> Bool { count > searchAbove }

    /// The brain arguments for a provider, nil when it has no list (Demo, a custom command).
    public static func arguments(provider name: String, refresh: Bool = false) -> [String]? {
        let vendor = BrainLaunch.provider(named: name).vendor
        guard !["fake", "custom-cli"].contains(vendor) else { return nil }
        return ["models", "--provider", vendor, "--json"] + (refresh ? ["--refresh"] : [])
    }

    /// Reads the brain's JSON. An error, an empty list or text that is not
    /// the list is a failure with words to show, never an empty list.
    public static func parse(_ data: Data, exitCode: Int32 = 0) -> Answer {
        guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            return .failed("The answer was not a list of models.")
        }
        if let why = object["error"] as? String, !why.isEmpty { return .failed(why) }
        guard exitCode == 0, let rows = object["models"] as? [[String: Any]] else {
            return .failed("The answer was not a list of models.")
        }
        let options: [ModelOption] = rows.compactMap { row in
            guard let id = row["id"] as? String, !id.isEmpty else { return nil }
            return ModelOption(id: id, name: (row["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? id,
                               isDefault: row["default"] as? Bool ?? false, images: row["images"] as? Bool)
        }
        guard !options.isEmpty else { return .failed("The list was empty.") }
        return .models(options, source: object["source"] as? String ?? "")
    }

    /// Search over name and id, any case; blank shows everything.
    public static func filter(_ options: [ModelOption], query: String) -> [ModelOption] {
        let q = query.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !q.isEmpty else { return options }
        return options.filter { $0.name.lowercased().contains(q) || $0.id.lowercased().contains(q) }
    }

    /// True when `model` is the provider's "Default" row.
    public static func isDefault(model: String, provider name: String) -> Bool {
        let m = model.trimmingCharacters(in: .whitespacesAndNewlines)
        return m.isEmpty || m == BrainLaunch.provider(named: name).defaultModel
    }

    /// True when the model is not "Default" and not in the loaded list: the
    /// text field of "Other…" shows it.
    public static func isOther(model: String, provider name: String, options: [ModelOption]) -> Bool {
        !isDefault(model: model, provider: name) && !options.contains { $0.id == model }
    }

    // MARK: The choice per provider

    static let memoryKey = "modelByProvider"

    public static func remember(_ model: String, provider name: String, in defaults: UserDefaults) {
        var all = defaults.dictionary(forKey: memoryKey) as? [String: String] ?? [:]
        all[BrainLaunch.provider(named: name).vendor] = model
        defaults.set(all, forKey: memoryKey)
    }

    /// What was chosen last for this provider, else its default.
    public static func recall(provider name: String, in defaults: UserDefaults) -> String {
        let p = BrainLaunch.provider(named: name)
        let kept = (defaults.dictionary(forKey: memoryKey) as? [String: String])?[p.vendor]
        return kept.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : $0 } ?? p.defaultModel
    }
}
