import ActivityKit
import Foundation

@MainActor
final class Island {
    private var live: Activity<SessionActivity>?
    private var updates: AsyncStream<SessionActivity.ContentState>.Continuation?

    func start() {
        for old in Activity<SessionActivity>.activities {
            Task { await old.end(nil, dismissalPolicy: .immediate) }
        }
        guard ActivityAuthorizationInfo().areActivitiesEnabled,
              let activity = try? Activity.request(attributes: SessionActivity(),
                content: .init(state: .init(heard: "", doing: "Listening"), staleDate: nil)) else { return }
        live = activity
        let (stream, output) = AsyncStream<SessionActivity.ContentState>.makeStream(bufferingPolicy: .bufferingNewest(1))
        updates = output
        Task {
            var counting = false
            for await state in stream {
                guard activity.id == live?.id else { break }
                let alert = !counting && state.seconds != nil
                counting = state.seconds != nil
                await activity.update(.init(state: state, staleDate: nil),
                    alertConfiguration: alert ? .init(title: "Flick", body: "Cancel within three seconds", sound: .default) : nil)
                try? await Task.sleep(for: .milliseconds(150))
            }
        }
    }

    func show(_ heard: String, _ doing: String, seconds: Int?) {
        updates?.yield(.init(heard: String(heard.prefix(120)), doing: String(doing.prefix(100)), seconds: seconds))
    }

    func end() {
        updates?.finish()
        updates = nil
        if let live { Task { await live.end(nil, dismissalPolicy: .immediate) } }
        live = nil
    }
}
