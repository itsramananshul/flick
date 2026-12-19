import Foundation
import Testing
@testable import FlickCore

private func json(_ s: String) -> Data { Data(s.utf8) }

@Test func theBrainsListIsRead() {
    let a = ModelPick.parse(json("""
    {"vendor":"chatgpt","source":"the CLI","models":[
      {"id":"a","name":"A","default":true,"images":true},
      {"id":"b","name":"B","default":false,"images":false},
      {"id":"c","name":"","default":false,"images":null},{"name":"no id"}]}
    """))
    guard case .models(let list, let source) = a else { Issue.record("not a list"); return }
    #expect(source == "the CLI")
    #expect(list.map(\.id) == ["a", "b", "c"])
    #expect(list[0].isDefault && list[0].images == true)
    #expect(list[1].noImages && !list[0].noImages)
    #expect(list[2].name == "c" && list[2].images == nil && !list[2].noImages)  // unknown is not "no images"
}

@Test func anErrorOrAnEmptyAnswerIsNeverAnEmptyList() {
    #expect(ModelPick.parse(json(#"{"vendor":"pi","error":"Pi is not installed on this computer"}"#), exitCode: 1)
        == .failed("Pi is not installed on this computer"))
    #expect(ModelPick.parse(json(#"{"models":[]}"#)) == .failed("The list was empty."))
    #expect(ModelPick.parse(json("Traceback ...")) == .failed("The answer was not a list of models."))
    #expect(ModelPick.parse(json(#"{"models":[{"id":"x"}]}"#), exitCode: 2) == .failed("The answer was not a list of models."))
}

@Test func searchAppearsAboveAboutTwelveAndFiltersNameAndId() {
    #expect(!ModelPick.needsSearch(12) && ModelPick.needsSearch(13))
    let list = [ModelOption(id: "openai/gpt-x", name: "GPT X"), ModelOption(id: "anthropic/claude-y", name: "Claude Y")]
    #expect(ModelPick.filter(list, query: " CLAUDE ").map(\.id) == ["anthropic/claude-y"])
    #expect(ModelPick.filter(list, query: "openai").map(\.id) == ["openai/gpt-x"])
    #expect(ModelPick.filter(list, query: "").count == 2)
}

@Test func theBrainIsAskedForEveryProviderThatHasAList() {
    #expect(ModelPick.arguments(provider: ChatGPTPlan.providerName) == ["models", "--provider", "chatgpt", "--json"])
    #expect(ModelPick.arguments(provider: "OpenCode") == ["models", "--provider", "opencode", "--json"])
    #expect(ModelPick.arguments(provider: "Local", refresh: true) == ["models", "--provider", "ollama", "--json", "--refresh"])
    #expect(ModelPick.arguments(provider: "Demo") == nil)
    #expect(ModelPick.arguments(provider: "Custom command") == nil)
}

@Test func defaultAndOtherAreTold() {
    let list = [ModelOption(id: "m1", name: "M1")]
    #expect(ModelPick.isDefault(model: "default", provider: "OpenCode"))
    #expect(ModelPick.isDefault(model: "", provider: "OpenCode"))
    #expect(!ModelPick.isOther(model: "m1", provider: "OpenCode", options: list))
    #expect(ModelPick.isOther(model: "my/own-name", provider: "OpenCode", options: list))
    #expect(!ModelPick.isOther(model: "default", provider: "OpenCode", options: list))
}

@Test func theChoiceIsKeptPerProvider() {
    let d = UserDefaults(suiteName: "flick.modelpick.test")!
    d.removePersistentDomain(forName: "flick.modelpick.test")
    defer { d.removePersistentDomain(forName: "flick.modelpick.test") }
    #expect(ModelPick.recall(provider: "OpenCode", in: d) == "default")
    #expect(ModelPick.recall(provider: "OpenAI", in: d) == BrainLaunch.provider(named: "OpenAI").defaultModel)
    ModelPick.remember("litellm/x/y", provider: "OpenCode", in: d)
    ModelPick.remember("gpt-custom", provider: "OpenAI", in: d)
    #expect(ModelPick.recall(provider: "OpenCode", in: d) == "litellm/x/y")
    #expect(ModelPick.recall(provider: "OpenAI", in: d) == "gpt-custom")
    ModelPick.remember("  ", provider: "OpenAI", in: d)
    #expect(ModelPick.recall(provider: "OpenAI", in: d) == BrainLaunch.provider(named: "OpenAI").defaultModel)
}
