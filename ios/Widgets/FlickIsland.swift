import ActivityKit
import SwiftUI
import WidgetKit

@main
struct FlickIsland: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: SessionActivity.self) { context in
            HStack(spacing: 16) {
                Sail().frame(width: 28, height: 28)
                Details(state: context.state)
                Controls(risky: context.state.seconds != nil)
            }
            .padding().foregroundStyle(.white)
            .activityBackgroundTint(.black)
            .activitySystemActionForegroundColor(.white)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    Sail().frame(width: 24, height: 24).padding(.leading, 8)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Controls(risky: context.state.seconds != nil)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    Details(state: context.state).padding(.horizontal, 8)
                }
            } compactLeading: {
                Sail().frame(width: 18, height: 18)
            } compactTrailing: {
                if let seconds = context.state.seconds {
                    Text("Cancel · \(seconds)").bold().monospacedDigit()
                } else {
                    Text(context.state.doing).lineLimit(1).font(.caption.bold())
                }
            } minimal: {
                if let seconds = context.state.seconds { Text("\(seconds)").bold() }
                else { Sail().frame(width: 16, height: 16) }
            }.keylineTint(.white)
        }
    }
}

private struct Details: View {
    let state: SessionActivity.ContentState
    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            if !state.heard.isEmpty {
                Text(state.heard).foregroundStyle(.secondary).font(.caption).lineLimit(1).privacySensitive()
            }
            Text(state.doing + (state.seconds.map { " · \($0)s" } ?? ""))
                .font(.headline).lineLimit(2).privacySensitive()
        }.frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct Controls: View {
    let risky: Bool
    var body: some View {
        HStack {
            if risky { Button("Cancel", intent: CancelAction()) }
            Button("Stop", intent: StopFlick())
        }.buttonStyle(.borderedProminent).tint(.white).foregroundStyle(.black).font(.subheadline.bold())
    }
}
