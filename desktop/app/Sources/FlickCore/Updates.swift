import CryptoKit
import Foundation

/// A release version: MAJOR.MINOR.PATCH with an optional pre-release part.
/// A leading "v" (a tag) is accepted; build metadata after "+" is ignored.
public struct ReleaseVersion: Comparable, CustomStringConvertible, Sendable {
    public let major: Int
    public let minor: Int
    public let patch: Int
    public let pre: [String]

    public init?(_ text: String) {
        var s = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if s.first == "v" || s.first == "V" { s.removeFirst() }
        if let plus = s.firstIndex(of: "+") { s = String(s[..<plus]) }
        var pre: [String] = []
        if let dash = s.firstIndex(of: "-") {
            pre = s[s.index(after: dash)...].split(separator: ".", omittingEmptySubsequences: false).map(String.init)
            guard !pre.contains(where: \.isEmpty) else { return nil }
            s = String(s[..<dash])
        }
        let parts = s.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 3, let a = Int(parts[0]), let b = Int(parts[1]), let c = Int(parts[2]),
              a >= 0, b >= 0, c >= 0 else { return nil }
        (major, minor, patch, self.pre) = (a, b, c, pre)
    }

    public var description: String { "\(major).\(minor).\(patch)" + (pre.isEmpty ? "" : "-" + pre.joined(separator: ".")) }
    public var isPrerelease: Bool { !pre.isEmpty }

    public static func < (l: Self, r: Self) -> Bool {
        if (l.major, l.minor, l.patch) != (r.major, r.minor, r.patch) {
            return (l.major, l.minor, l.patch) < (r.major, r.minor, r.patch)
        }
        // A pre-release sorts before its release (semver 11).
        if l.pre.isEmpty || r.pre.isEmpty { return !l.pre.isEmpty && r.pre.isEmpty }
        for (a, b) in zip(l.pre, r.pre) where a != b {
            switch (Int(a), Int(b)) {
            case let (x?, y?): return x < y
            case (_?, nil): return true
            case (nil, _?): return false
            default: return a < b
            }
        }
        return l.pre.count < r.pre.count
    }

    public static func == (l: Self, r: Self) -> Bool {
        (l.major, l.minor, l.patch) == (r.major, r.minor, r.patch) && l.pre == r.pre
    }
}

/// What GitHub's `releases/latest` returns, the fields Flick reads.
public struct GitHubRelease: Decodable, Sendable {
    public struct Asset: Decodable, Equatable, Sendable {
        public let name: String
        public let url: URL
        public let size: Int

        enum CodingKeys: String, CodingKey { case name, size, url = "browser_download_url" }

        public init(name: String, url: URL, size: Int) {
            (self.name, self.url, self.size) = (name, url, size)
        }
    }

    public let tag: String
    public let draft: Bool
    public let prerelease: Bool
    public let assets: [Asset]
    public let body: String?

    /// Show only plain text from the first release highlight. Never render links or HTML.
    public var highlight: String {
        for line in (body ?? "").prefix(4096).split(whereSeparator: \.isNewline) {
            var text = line.trimmingCharacters(in: .whitespaces)
            if text.hasPrefix("#") || text.hasPrefix("<") || text.hasPrefix("!") { continue }
            if text.hasPrefix("- ") || text.hasPrefix("* ") { text.removeFirst(2) }
            text = text.replacingOccurrences(of: #"\[([^\]]+)\]\([^)]+\)"#, with: "$1", options: .regularExpression)
                .replacingOccurrences(of: "**", with: "").replacingOccurrences(of: "`", with: "")
                .split(whereSeparator: \.isWhitespace).joined(separator: " ")
            if text.isEmpty || text.hasPrefix("http") || text == "---" { continue }
            return String(text.prefix(160))
        }
        return "See what’s new in this version of Flick."
    }

    enum CodingKeys: String, CodingKey { case tag = "tag_name", draft, prerelease, assets, body }

    public init(tag: String, draft: Bool = false, prerelease: Bool = false, assets: [Asset], body: String? = nil) {
        self.body = body
        (self.tag, self.draft, self.prerelease, self.assets) = (tag, draft, prerelease, assets)
    }
}

/// Checking GitHub Releases for a newer Mac build: no network or files here,
/// so every rule can be tested.
public enum Updates {
    public static let repository = "itsramananshul/flick"
    public static let latestURL = URL(string: "https://api.github.com/repos/\(repository)/releases/latest")!
    public static let bundleID = "dev.flick.desktop"
    public static let sumsName = "SHA256SUMS.txt"
    /// Checked on launch and then this often, plus up to `spread` chosen at
    /// random each time, so that copies do not all ask in the same second.
    /// Each check is a conditional request (If-None-Match), so an unchanged
    /// answer is a short 304. Without a sign-in GitHub still counts a 304
    /// against its limit of 60 requests an hour for one address, so the
    /// number of checks is what keeps Flick under it: one an hour by the
    /// timer, and waking or opening Settings > Updates adds at most one
    /// every `freshFor`, 13 an hour at the very most (`mostChecksAnHour`).
    public static let interval: TimeInterval = 3600
    public static let spread: TimeInterval = 600
    /// A check asked for by waking up or opening Settings > Updates is
    /// skipped when the last one is newer than this.
    public static let freshFor: TimeInterval = 300
    /// The most checks one running copy can make in an hour: the timer's,
    /// and one every `freshFor` for waking and opening the Updates page.
    public static var mostChecksAnHour: Int { Int((3600 / interval).rounded(.up) + (3600 / freshFor).rounded(.up)) }

    /// Seconds until the next check; `random` in 0..<1.
    public static func nextCheck(random: Double) -> TimeInterval { interval + spread * min(max(random, 0), 1) }
    /// The largest download accepted: the app with its brain is far smaller.
    public static let maxDownload = 1 << 30

    public static func macAssetName(_ v: ReleaseVersion) -> String { "Flick-mac-\(v).zip" }

    public enum Check: Equatable, Sendable {
        /// Nothing newer: the running version.
        case upToDate(String)
        /// A newer release with a Mac build and its checksum list.
        case available(version: String, app: GitHubRelease.Asset, sums: GitHubRelease.Asset)
        /// Newer, but without a Mac build (yet): not offered.
        case noMacBuild(String)
    }

    public enum Problem: Error, Equatable, CustomStringConvertible {
        case badVersion(String)
        case checksumMissing(String)
        case checksumMismatch(String)
        case tooLarge(Int)
        case wrongBundle(String)
        case wrongVersion(expected: String, found: String)
        case wrongSigner
        case unsigned
        case notFound(String)

        public var description: String {
            switch self {
            case let .badVersion(v): return "The release version \(v) isn't a version number."
            case let .checksumMissing(n): return "SHA256SUMS.txt has no line for \(n)."
            case let .checksumMismatch(n): return "\(n) doesn't match its SHA-256 in SHA256SUMS.txt."
            case let .tooLarge(n): return "The download is too large (\(n) bytes)."
            case let .wrongBundle(id): return "The download is not Flick (bundle \(id))."
            case let .wrongVersion(e, f): return "The download is version \(f), not \(e)."
            case .wrongSigner: return "The download isn't signed by the same certificate as this Flick."
            case .unsigned: return "This Flick has no signing certificate, so it can't check an update. Build it with FLICK_LOCAL_SIGN=1."
            case let .notFound(what): return "\(what) is missing from the download."
            }
        }
    }

    /// Compares the latest release with the running version. Drafts and
    /// pre-releases are never offered.
    public static func check(current: String, release: GitHubRelease) throws -> Check {
        guard let mine = ReleaseVersion(current) else { throw Problem.badVersion(current) }
        guard let theirs = ReleaseVersion(release.tag) else { throw Problem.badVersion(release.tag) }
        guard !release.draft, !release.prerelease, !theirs.isPrerelease, mine < theirs else {
            return .upToDate(mine.description)
        }
        guard let app = release.assets.first(where: { $0.name == macAssetName(theirs) }),
              let sums = release.assets.first(where: { $0.name == sumsName }) else {
            return .noMacBuild(theirs.description)
        }
        return .available(version: theirs.description, app: app, sums: sums)
    }

    public static func candidates(_ releases: [GitHubRelease], newerThan current: String) -> [GitHubRelease] {
        releases.compactMap { release -> (ReleaseVersion, GitHubRelease)? in
            guard let v = ReleaseVersion(release.tag),
                  case .available? = try? check(current: current, release: release) else { return nil }
            return (v, release)
        }.sorted { $0.0 > $1.0 }.map { $0.1 }
    }

    /// The SHA-256 for `name` in a `shasum -a 256` listing ("HEX  name" or
    /// "HEX *name"), lowercased.
    public static func checksum(for name: String, in sums: String) -> String? {
        for line in sums.split(whereSeparator: \.isNewline) {
            let parts = line.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: true)
            guard parts.count == 2 else { continue }
            var file = parts[1].trimmingCharacters(in: .whitespaces)
            if file.hasPrefix("*") { file.removeFirst() }
            let hex = parts[0].lowercased()
            if file == name, hex.count == 64, hex.allSatisfy(\.isHexDigit) { return hex }
        }
        return nil
    }

    /// The file's SHA-256, read in pieces.
    public static func sha256(of file: URL) throws -> String {
        let h = try FileHandle(forReadingFrom: file)
        defer { try? h.close() }
        var hasher = SHA256()
        while let chunk = try h.read(upToCount: 1 << 20), !chunk.isEmpty { hasher.update(data: chunk) }
        return hasher.finalize().map { String(format: "%02x", $0) }.joined()
    }

    /// Throws unless `file` has the SHA-256 that `sums` lists for `name`.
    public static func verify(_ file: URL, named name: String, sums: String) throws {
        guard let want = checksum(for: name, in: sums) else { throw Problem.checksumMissing(name) }
        guard try sha256(of: file) == want else { throw Problem.checksumMismatch(name) }
    }

    /// Checks an unpacked Flick.app's Info.plist: Flick's bundle id and the
    /// version the release promised.
    public static func checkBundle(_ app: URL, version: String) throws {
        let plist = app.appendingPathComponent("Contents/Info.plist")
        guard let data = try? Data(contentsOf: plist),
              let info = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any] else {
            throw Problem.notFound("Flick.app/Contents/Info.plist")
        }
        let id = info["CFBundleIdentifier"] as? String ?? "?"
        guard id == bundleID else { throw Problem.wrongBundle(id) }
        let found = info["CFBundleShortVersionString"] as? String ?? "?"
        guard found == version else { throw Problem.wrongVersion(expected: version, found: found) }
        guard FileManager.default.isExecutableFile(atPath: app.appendingPathComponent("Contents/MacOS/Flick").path) else {
            throw Problem.notFound("Flick.app/Contents/MacOS/Flick")
        }
    }

    /// The shell script the detached helper runs: wait for the old Flick to
    /// exit, move it aside, move the new one in (a rename on one volume), start
    /// it, and keep the old copy until the new one has stayed up; otherwise put
    /// the old one back and start it again. Paths are passed as arguments, not
    /// written into the script.
    ///
    /// A copy that moves itself into Applications (`Install`) uses the same
    /// helper: when nothing is installed yet there is nothing to keep aside,
    /// and ORIGIN, the copy it came from, is removed once the new one runs.
    ///
    ///   sh swap.sh PID CURRENT_APP NEW_APP BACKUP_APP LOG [SETTLE_S] [ORIGIN_APP]
    public static let swapScript = #"""
    #!/bin/sh
    # Flick's update helper. Arguments: pid current new backup log [settle seconds] [origin]
    pid="$1"; cur="$2"; new="$3"; bak="$4"; log="$5"; settle="${6:-8}"; origin="${7:-}"
    say() { printf '%s %s\n' "$(date '+%Y-%m-%d %H:%M:%S')" "$*" >> "$log"; }
    # What went wrong, for the old Flick to show when it is back.
    fail() { say "update: $*"; printf '%s' "$*" > "$0.failed"; }
    # Only the app goes to the background, with no tie to this script's output.
    start() { cd "$HOME" || return 1; nohup "$1/Contents/MacOS/Flick" >> "$log" 2>&1 < /dev/null & echo $!; }
    echo "$$" > "$0.started"
    i=0
    while kill -0 "$pid" 2>/dev/null; do
      i=$((i + 1)); [ "$i" -gt 600 ] && { say "update: Flick $pid did not quit; nothing changed"; exit 1; }
      sleep 0.1
    done
    rm -rf "$bak"
    had=0
    if [ -e "$cur" ]; then
      mv "$cur" "$bak" || { fail "could not move the old Flick aside; nothing changed"; start "$cur" >/dev/null; exit 1; }
      had=1
    fi
    if ! mv "$new" "$cur"; then
      if [ "$had" = 1 ]; then
        fail "could not move the new Flick in; the old one is back"
        mv "$bak" "$cur"; start "$cur" >/dev/null
      else
        say "update: could not move the new Flick in; nothing changed"
      fi
      exit 1
    fi
    npid="$(start "$cur")"
    sleep "$settle"
    if kill -0 "$npid" 2>/dev/null; then
      rm -rf "$bak"
      case "$origin" in
        *.app) if [ "$origin" != "$cur" ] && [ -d "$origin" ]; then rm -rf "$origin"; say "update: removed $origin"; fi ;;
      esac
      say "update: the new Flick is running ($npid); the old copy is removed"
    elif [ "$had" = 1 ]; then
      fail "the new Flick stopped at once; the old one is back"
      rm -rf "$cur"; mv "$bak" "$cur"; start "$cur" >/dev/null; exit 1
    else
      say "update: the new Flick stopped at once; it is removed again"
      rm -rf "$cur"; exit 1
    fi
    """#
}
