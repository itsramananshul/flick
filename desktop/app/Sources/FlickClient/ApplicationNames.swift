import Foundation
import FlickCore

/// Exact names published by the application, including those for locales
/// other than the current user's. No substring or frontmost-app fallback.
enum ApplicationNames {
    /// How a name matched a bundle. `identity`: its filename, bundle
    /// identifier, or a name in its own Info.plist. `localized`: only a
    /// translated name from one of its InfoPlist.strings.
    enum Match: Equatable { case identity, localized }

    static func match(_ query: String, url: URL) -> Match? {
        func equal(_ candidate: String?) -> Bool {
            candidate?.caseInsensitiveCompare(query) == .orderedSame
        }
        if equal(url.lastPathComponent) || equal(url.deletingPathExtension().lastPathComponent) { return .identity }
        guard let bundle = Bundle(url: url) else { return nil }
        if equal(bundle.bundleIdentifier) { return .identity }
        let keys = ["CFBundleDisplayName", "CFBundleName"]
        if keys.contains(where: { equal(bundle.infoDictionary?[$0] as? String) }) { return .identity }
        if translatedNames(of: url, bundle: bundle).contains(where: equal) { return .localized }
        return nil
    }

    /// Every translated display name in the app's InfoPlist.strings. Reading
    /// them for each app took most of a second per "open" (a name that is no
    /// app's own, like "Chrome"), so they are kept per app until it changes.
    static func translatedNames(of url: URL, bundle: Bundle? = nil) -> [String] {
        let stamp = (try? url.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate
        if let hit = translated.get(url.path), hit.stamp == stamp { return hit.names }
        guard let bundle = bundle ?? Bundle(url: url) else { return [] }
        var names: [String] = []
        for key in ["CFBundleDisplayName", "CFBundleName"] {
            for tag in bundle.localizations {
                let value: String?
                if #available(macOS 15.4, *), tag != "Base" {
                    value = bundle.localizedString(forKey: key, value: nil, table: "InfoPlist",
                                                   localizations: [Locale.Language(identifier: tag)])
                } else {
                    value = bundle.url(forResource: tag, withExtension: "lproj")
                        .flatMap { Bundle(url: $0) }?.localizedString(forKey: key, value: nil, table: "InfoPlist")
                }
                if let value, value != key, !names.contains(value) { names.append(value) }
            }
        }
        translated.set(url.path, (stamp, names))
        return names
    }

    /// Reads every installed app's translated names ahead of the first
    /// "open", off the main thread.
    static func warm() { _ = warming }

    private static let warming: Void = DispatchQueue.global(qos: .utility).async {
        for url in appBundles() { _ = translatedNames(of: url) }
    }

    private static let translated = TranslatedNames()

    private final class TranslatedNames: @unchecked Sendable {
        private let lock = NSLock()
        private var byPath: [String: (stamp: Date?, names: [String])] = [:]
        func get(_ path: String) -> (stamp: Date?, names: [String])? { lock.withLock { byPath[path] } }
        func set(_ path: String, _ value: (stamp: Date?, names: [String])) { lock.withLock { byPath[path] = value } }
    }

    static func matches(_ query: String, url: URL) -> Bool { match(query, url: url) != nil }

    /// Fallback when the ordinary filename and running-app lookups miss.
    /// A localized name never wins over another app's identity: when any
    /// bundle matches by filename, bundle identifier or Info.plist name, only
    /// those count. Two matches at the deciding level resolve to nothing.
    static func installed(_ name: String, directories: [String] = OpenTarget.appDirectories(
        home: FileManager.default.homeDirectoryForCurrentUser.path
    )) -> OpenTarget? {
        let fm = FileManager.default
        let query = name.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty, !query.contains("/"), !query.hasPrefix("~") else { return nil }
        var identity: [URL] = [], localized: [URL] = []
        for dir in directories {
            let urls = (try? fm.contentsOfDirectory(at: URL(fileURLWithPath: dir), includingPropertiesForKeys: nil)) ?? []
            for url in urls where url.pathExtension.lowercased() == "app" {
                switch match(query, url: url) {
                case .identity?: identity.append(url)
                case .localized?: localized.append(url)
                case nil: break
                }
            }
        }
        let hits = identity.isEmpty ? localized : identity
        guard hits.count == 1, let url = hits.first else { return nil }
        return .app(path: url.path)
    }

    /// The installed app whose name `query` is almost ("Sofari" for Safari,
    /// "Spotfy" for Spotify): spoken names are often a letter off. Only a
    /// clear winner counts: at least 80% alike, and 8 points ahead of the
    /// next name. Names under 5 letters never match fuzzily.
    static func closest(_ query: String, among urls: [URL]) -> OpenTarget? {
        func key(_ s: String) -> String { s.lowercased().filter { $0.isLetter || $0.isNumber } }
        let q = key(query)
        guard q.count >= 5, q.count <= 40 else { return nil }
        let scored = urls.map { (similarity(q, key($0.deletingPathExtension().lastPathComponent)), $0) }
            .sorted { $0.0 > $1.0 }
        guard let best = scored.first, best.0 >= 0.8, best.0 - (scored.dropFirst().first?.0 ?? 0) >= 0.08 else { return nil }
        return .app(path: best.1.path)
    }

    /// 1 - edit distance / the longer length.
    static func similarity(_ a: String, _ b: String) -> Double {
        let a = Array(a), b = Array(b)
        if a == b { return 1 }
        guard !a.isEmpty, !b.isEmpty else { return 0 }
        var row = Array(0...b.count)
        for i in 1...a.count {
            var prev = row[0]
            row[0] = i
            for j in 1...b.count {
                let cur = row[j]
                row[j] = min(row[j] + 1, row[j - 1] + 1, prev + (a[i - 1] == b[j - 1] ? 0 : 1))
                prev = cur
            }
        }
        return 1 - Double(row[b.count]) / Double(max(a.count, b.count))
    }

    /// Every .app in the usual folders (not their contents' names: fast).
    static func appBundles(directories: [String] = OpenTarget.appDirectories(
        home: FileManager.default.homeDirectoryForCurrentUser.path
    )) -> [URL] {
        directories.flatMap { dir in
            ((try? FileManager.default.contentsOfDirectory(at: URL(fileURLWithPath: dir), includingPropertiesForKeys: nil)) ?? [])
                .filter { $0.pathExtension.lowercased() == "app" }
        }
    }
}
