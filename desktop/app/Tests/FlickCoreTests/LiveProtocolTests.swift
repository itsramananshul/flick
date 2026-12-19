import Foundation
import Testing
@testable import FlickCore

@Suite struct LiveProtocolTests {
    func envelope(_ json: String) throws -> Envelope { try Envelope.decode(json) }

    @Test func liveEventsDecodeFromTheBrain() throws {
        let s = try envelope(#"{"type":"live.state","id":"e1","ts":1,"data":{"on":true,"provider":"gemini-live:gemini-4-live","fps":1.0,"audio_rate":24000}}"#)
        let state = try s.payload(LiveState.self)
        #expect(state.on && state.provider == "gemini-live:gemini-4-live" && state.fps == 1.0 && state.error == nil)

        let t = try envelope(#"{"type":"live.transcript","id":"e2","ts":1,"data":{"role":"user","text":"search for Jev","final":false}}"#)
        #expect(try t.payload(LiveTranscript.self) == LiveTranscript(role: "user", text: "search for Jev", final: false))

        // One microphone mode: what the brain did with a finished utterance.
        func said(_ decision: String?, final: Bool = true) throws -> LiveTranscript {
            let d = decision.map { #","decision":"\#($0)""# } ?? ""
            return try envelope(#"{"type":"live.transcript","id":"e4","ts":1,"data":{"role":"user","text":"so I told him","final":\#(final)\#(d)}}"#)
                .payload(LiveTranscript.self)
        }
        #expect(try said("ignore").ignored)
        #expect(try said("some-later-word").ignored, "a value this app does not know counts as ignore")
        for kept in ["start", "add", "change", "later", "replace", "answer", "stop", "wait"] { #expect(try !said(kept).ignored) }
        #expect(try !said(nil).ignored && !said("ignore", final: false).ignored, "an older brain, and partial words")

        // A request left alone because the computer plays sound: the strip
        // says that "Flick" first does it. Only with words that were ignored.
        func hinted(_ decision: String, _ hint: String) throws -> LiveTranscript {
            try envelope(#"{"type":"live.transcript","id":"e5","ts":1,"data":{"role":"user","text":"open Chess","final":true,"decision":"\#(decision)","hint":"\#(hint)"}}"#)
                .payload(LiveTranscript.self)
        }
        #expect(try hinted("ignore", "name").needsName)
        #expect(try !hinted("start", "name").needsName && !hinted("ignore", "some-later-hint").needsName)
        #expect(try !said("ignore").needsName, "ordinary talk")

        let a = try envelope(#"{"type":"live.activity","id":"e3","ts":1,"data":{"who":"agent","active":false,"interrupted":true}}"#)
        #expect(try a.payload(LiveActivity.self).interrupted == true)

        let q = try envelope(#"{"type":"ax.query","id":"e4","ts":1,"data":{"query_id":"ax_1"}}"#)
        #expect(try q.payload(AXQuery.self).query_id == "ax_1")
    }

    @Test func axResultEncodesElementsInFramePixels() throws {
        let r = AXResult(queryID: "ax_1", app: "FixtureApp", elements: [
            AXElementInfo(role: "AXTextField", placeholder: "Search", id: "search-field", x: 907, y: 558, w: 259, h: 20),
        ], windows: [[900, 500, 420, 340]], frame: [1280, 831])
        let v = try JSONValue.from(r)
        let env = Envelope(type: EventType.axResult, ts: 2, data: v)
        let back = try Envelope.decode(try env.encoded()).payload(AXResult.self)
        #expect(back == r)
        #expect(try env.encoded().contains("\"placeholder\":\"Search\""))
        #expect(back.windows == [[900, 500, 420, 340]])
        #expect(try !env.encoded().contains("\"title\""))  // nil fields are omitted
    }

    @Test func appNeverStartsTheQwenStubOrTheFake() {
        #expect(LiveProviders.forApp("qwen:qwen3.8-omni-flash-realtime") == LiveProviders.appDefault)
        #expect(LiveProviders.forApp("dashscope:x") == LiveProviders.appDefault)
        #expect(LiveProviders.forApp("fake:fixture") == LiveProviders.appDefault)
        #expect(LiveProviders.forApp(nil) == LiveProviders.appDefault)
        #expect(LiveProviders.forApp("openai-realtime:gpt-realtime-2.1") == "openai-realtime:gpt-realtime-2.1")
        #expect(LiveProviders.forApp("gemini-live:gemini-4-live") == "gemini-live:gemini-4-live")
    }

    @Test func readsTheSpeechModelTool() {
        let s = LocalSpeechModel.status(line: "whisper:turbo missing")
        #expect(s?.id == "whisper:turbo" && s?.state == .missing)
        #expect(LocalSpeechModel.status(line: "other:model ready") == nil && LocalSpeechModel.status(line: "unavailable") == nil)
        #expect(LocalSpeechModel.named("") == nil && LocalSpeechModel.named("canary:180m-flash") != nil)
        #expect(SpeechModelState(line: "runtime") == nil && LocalSpeechModel.status(line: "needs-runtime") == nil)
        #expect(SpeechModelState(line: "progress 0.42") == .downloading(0.42))
        #expect(SpeechModelState(line: "ready") == .ready && SpeechModelState(line: "missing") == .missing)
        #expect(SpeechModelState(line: "error Download failed. Try again.") == .failed("Download failed. Try again."))
        #expect(SpeechModelState(line: "Traceback") == nil && SpeechModelState(line: "progress x") == nil)
    }

    @Test func aFailedSpeechModelRemovalShowsTheToolsReason() {
        #expect(SpeechModelState.removalError(succeeded: true, output: ["missing"]) == nil)
        let why = "Cannot remove the speech model: Permission denied"
        #expect(SpeechModelState.removalError(succeeded: false, output: ["error " + why]) == why)
        #expect(SpeechModelState.removalError(succeeded: false, output: ["Traceback", "error " + why, "noise"]) == why)
        // An older brain, or a crash, prints no reason: still say it failed.
        #expect(SpeechModelState.removalError(succeeded: false, output: []) == "The speech model could not be removed.")
        #expect(SpeechModelState.removalError(succeeded: false, output: ["error"]) == "The speech model could not be removed.")
    }

    @Test func sessionCreateAdvertisesLiveCapabilities() throws {
        let c = SessionCreate(displays: [], mode: .drive, inputBackend: "cgevent")
        #expect(c.capabilities == ["ax.query", "ax.elements", "ax.hit", "context", "menus", "set", "media", "video", "live", "voice.out", "talk.transcript", "talk.continuous", "talk.hint"])
    }

    @Test func voiceFramesRoundTrip() throws {
        let pcm = Data([1, 0, 255, 127])
        let m = MediaFrame(kind: .voice, ts: 3.5, seq: 7, payload: pcm)
        let back = try MediaFrame.decode(m.encoded())
        #expect(back.kind == .voice && back.payload == pcm && back.seq == 7)
        #expect(m.encoded().first == 0x03)
    }

    /// Spoken replies are opt-in: live.start asks for the model's voice only
    /// when the client says so; without it the brain sends no voice.
    @Test func liveStartAsksForVoiceOnlyWhenTold() throws {
        func wire(_ s: LiveStart) throws -> String {
            try Envelope(type: EventType.liveStart, ts: 1, data: try JSONValue.from(s)).encoded()
        }
        #expect(try !wire(LiveStart()).contains("speak"))
        #expect(try wire(LiveStart(provider: "gemini-live", speak: true)).contains(#""speak":true"#))
        #expect(try wire(LiveStart(speak: false)).contains(#""speak":false"#))
    }
}
