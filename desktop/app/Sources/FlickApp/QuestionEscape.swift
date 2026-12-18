import Combine
import FlickClient
import Foundation

/// While a question is open, Esc belongs to it: the question is answered no,
/// and the key does not reach the app in front, where it could close a dialog.
///
/// Esc is a global hotkey only for that time. The session's input tap still
/// sees the key, so Esc twice stops everything as ever. The second Esc comes
/// after the question is gone and reaches the app in front, as it always did.
final class QuestionEscape {
    typealias Register = (_ down: @escaping () -> Void, _ up: @escaping () -> Void) -> AnyObject

    /// The registered hotkey; letting go of it gives Esc back.
    private var key: AnyObject?
    private var asking = false
    private var held = false
    private var watch: AnyCancellable?
    /// Esc is given back this long after the question even if its release was never heard.
    private let longestHold: Double

    init(model: FlickModel, longestHold: Double = 1, register: @escaping Register = {
        Hotkey(id: 4, keyCode: 53, modifiers: 0, down: $0, up: $1)
    }) {
        self.longestHold = longestHold
        watch = model.$confirm.map { $0 != nil }.removeDuplicates().sink { [weak self, weak model] open in
            guard let self else { return }
            asking = open
            guard open else { return closed() }
            guard key == nil else { return }
            key = register({ [weak self, weak model] in
                self?.held = true
                model?.answerConfirm(false, source: .key)
            }, { [weak self] in
                // Not inside the hotkey's own handler, which this removes.
                DispatchQueue.main.async { self?.letGo() }
            })
        }
    }

    /// A key still held down would repeat into the app in front: wait for its release.
    private func closed() {
        guard held else { return key = nil }
        DispatchQueue.main.asyncAfter(deadline: .now() + longestHold) { [weak self] in self?.letGo() }
    }

    private func letGo() {
        held = false
        if !asking { key = nil }
    }
}
