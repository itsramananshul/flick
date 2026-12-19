import Foundation
import FlickCore
import Testing
@testable import FlickApp

@MainActor
@Test func switchingBackRestoresTheModelChosenForThatProvider() {
    let state = onboardingState()
    state.applyBrainSettings = {}
    state.chooseModel("OpenCode")
    #expect(state.model == "default")
    state.model = "litellm/x/y"            // picked from the list
    state.chooseModel("Anthropic")
    #expect(state.model == BrainLaunch.provider(named: "Anthropic").defaultModel)
    state.model = "claude-custom"
    state.chooseModel("OpenCode")
    #expect(state.model == "litellm/x/y")
    state.chooseModel("Anthropic")
    #expect(state.model == "claude-custom")
}

@MainActor
@Test func theListLoadsOnceFailsVisiblyAndTriesAgain() async {
    let panel = ModelListPanel()
    var asked = 0
    var answers: [ModelPick.Answer] = [.failed("Pi is not installed on this computer"),
                                       .models([ModelOption(id: "a", name: "A")], source: "the CLI")]
    panel.fetch = { _, _, _ in asked += 1; return answers.removeFirst() }

    panel.ensure(provider: "Pi", keys: [:])
    #expect(panel.loads["Pi"] == .loading)
    panel.ensure(provider: "Pi", keys: [:])  // already asking: not asked twice
    try? await Task.sleep(nanoseconds: 50_000_000)
    #expect(panel.loads["Pi"] == .failed("Pi is not installed on this computer"))
    #expect(asked == 1)

    panel.ensure(provider: "Pi", keys: [:])  // a failed list is asked again
    try? await Task.sleep(nanoseconds: 50_000_000)
    #expect(panel.loads["Pi"] == .loaded([ModelOption(id: "a", name: "A")], source: "the CLI"))
    panel.ensure(provider: "Pi", keys: [:])  // a loaded one is kept for the session
    #expect(asked == 2)
}

@MainActor
@Test func theDemoModelAndACustomCommandAskForNoList() {
    let panel = ModelListPanel()
    panel.fetch = { _, _, _ in Issue.record("asked"); return .failed("") }
    panel.ensure(provider: "Demo", keys: [:])
    panel.ensure(provider: "Custom command", keys: [:])
    #expect(panel.loads.isEmpty)
}
