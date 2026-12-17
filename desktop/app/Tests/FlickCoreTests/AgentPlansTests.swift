import Foundation
import Testing
@testable import FlickCore

/// The two plan cards and the other agent CLIs (Settings > Agent, onboarding).
@Test func planCardsNameTheSubscriptions() {
    #expect(AgentCLI.codex.planTitle == "Use my ChatGPT plan")
    #expect(AgentCLI.claude.planTitle == "Use my Claude plan")
    #expect(AgentCLI.codex.providerName == ChatGPTPlan.providerName)
    #expect(AgentCLI.claude.providerName == "Claude Code")
}

@Test func everyOtherAgentCLIHasABrainProvider() {
    for cli in [AgentCLI.opencode, .pi, .gemini, .qwen, .cursor] {
        let name = try? #require(cli.providerName)
        #expect(BrainLaunch.providers.contains { $0.name == name }, "\(cli)")
        #expect(BrainLaunch.provider(named: name ?? "").keyAccount == nil, "\(cli) must not need an API key")
    }
}

@Test func geminiAndQwenAreNeverRunJustToCheck() {
    // No status command: installed means offered, nothing is run.
    #expect(AgentCLI.gemini.statusArguments.isEmpty)
    #expect(AgentCLI.qwen.statusArguments.isEmpty)
    #expect(AgentCLI.gemini.classify(exitCode: 0, output: "") == .installed)
}

@Test func statusOutputBecomesACategory() {
    #expect(AgentCLI.pi.classify(exitCode: 0, output: "ready\n") == .signedIn)
    #expect(AgentCLI.pi.classify(exitCode: 1, output: "not_ready") == .signedOut)
    #expect(AgentCLI.cursor.classify(exitCode: 0, output: "Logged in as someone") == .signedIn)
    #expect(AgentCLI.cursor.classify(exitCode: 0, output: "Not logged in") == .signedOut)
    #expect(AgentCLI.opencode.classify(exitCode: 0, output: "[]") == .signedOut)
    #expect(AgentCLI.opencode.classify(exitCode: 0, output: "[{\"id\":\"x\"}]") == .installed)
    #expect(AgentAccount.installed.usable && !AgentAccount.missing.usable)
}

@Test func customCommandNeedsAnAbsoluteProgramAndBothPlaceholders() {
    #expect(BrainLaunch.customCommandProblem("") != nil)
    #expect(BrainLaunch.customCommandProblem("mycli {prompt} {screenshot}") != nil)
    #expect(BrainLaunch.customCommandProblem("/usr/local/bin/mycli --p={prompt} {screenshot}") != nil)
    #expect(BrainLaunch.customCommandProblem("/usr/local/bin/mycli --prompt {prompt} --image {screenshot}") == nil)
}

@Test func theOpenShortcutIsOptionShiftSpace() {
    #expect(Shortcut.defaultOpen.display == "⌥⇧Space")
    #expect(Shortcut.defaultOpen != Shortcut.defaultTalk)
}
