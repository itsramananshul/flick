import FlickClient
import FlickCore
import SwiftUI

/// The agent choice, shared by onboarding and Settings > Agent:
///
/// 1. two plan cards, side by side: "Use my ChatGPT plan" (Codex CLI) and
///    "Use my Claude plan" (Claude Code CLI);
/// 2. every other agent CLI found on this Mac (OpenCode, Pi, Gemini CLI,
///    Qwen Code, Cursor Agent), one row each;
/// 3. a custom command (Settings only).
///
/// Detection runs each CLI's own status command only (AgentAccounts);
/// no credential file is opened.
struct AgentPicker: View {
    @ObservedObject var state: AppState
    /// Onboarding draws without AppKit controls in its PNG renderer.
    var isStatic = false
    var showCustom = false
    var onPick: (String) -> Void
    /// A CLI that needs a key instead (Antigravity → Gemini key).
    var onManual: (String) -> Void = { _ in }

    static let plans: [AgentCLI] = [.codex, .claude]
    static let others: [AgentCLI] = [.opencode, .pi, .gemini, .qwen, .cursor]

    var checking: Bool { state.agentAccounts.isEmpty || state.agentAccounts.values.contains(.checking) }

    func account(_ cli: AgentCLI) -> AgentAccount { state.agentAccounts[cli] ?? .checking }

    func selected(_ cli: AgentCLI) -> Bool { cli.providerName.map { $0 == state.provider } ?? false }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 12) {
                ForEach(Self.plans, id: \.self) { cli in
                    PlanCard(cli: cli, account: account(cli), selected: selected(cli),
                             dataLine: dataLine(cli), pick: { use(cli) })
                }
            }
            othersSection
            if showCustom { CustomCommandRow(state: state, isStatic: isStatic, pick: onPick) }
        }
    }

    func use(_ cli: AgentCLI) {
        switch cli.route {
        case .provider(let name): onPick(name)
        case .manual(let name): onManual(name)
        }
    }

    /// Who receives data with this CLI, from the same rule as the disclosure.
    func dataLine(_ cli: AgentCLI) -> String {
        guard let provider = cli.providerName else { return "" }
        let r = Disclosure.recipients(provider: provider, model: BrainLaunch.provider(named: provider).defaultModel,
                                      liveProvider: nil, openAIKey: state.keyIsSaved("OPENAI_API_KEY"),
                                      localBaseURL: state.localBaseURL, voiceLocal: state.voiceStaysLocal)
        return r.isEmpty ? "Data stays on this Mac" : "Sends to \(Disclosure.list(r))"
    }

    var found: [AgentCLI] { Self.others.filter { account($0).usable } }
    var notFound: [AgentCLI] { Self.others.filter { !account($0).usable && account($0) != .checking } }

    @ViewBuilder var othersSection: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Other agents on this Mac").font(.system(size: 13, weight: .semibold)).foregroundStyle(OB.ink)
                    .obLabel("Other agents on this Mac").accessibilityAddTraits(.isHeader)
                Spacer()
                Button("Scan again") { state.checkAgentAccounts() }
                    .buttonStyle(OBTextButton(accent: true))
                    .disabled(checking && !state.agentAccounts.isEmpty)
                    .obControl("Scan again", hint: "Looks for agent command line tools again and asks each whether it is signed in")
            }
            if checking {
                HStack(spacing: 8) {
                    if isStatic { Image(systemName: "hourglass").foregroundStyle(OB.ink2) } else { ProgressView().controlSize(.small) }
                    Text("Looking for agents on this Mac").font(.callout).foregroundStyle(OB.ink2)
                }
                .obLabel("Looking for agents on this Mac")
            } else if !found.isEmpty {
                VStack(spacing: 0) {
                    ForEach(Array(found.enumerated()), id: \.element) { i, cli in
                        if i > 0 { Rectangle().fill(OB.line).frame(height: 1).padding(.leading, 52) }
                        AgentRow(cli: cli, account: account(cli), selected: selected(cli), pick: { use(cli) })
                    }
                }
                .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(OB.surface))
                .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(OB.line, lineWidth: 1))
            }
            if !checking && !notFound.isEmpty {
                let names = notFound.map(\.accountName).joined(separator: ", ")
                Text("Also works with \(names). Install one and it shows up here.")
                    .font(.callout).foregroundStyle(OB.ink2).fixedSize(horizontal: false, vertical: true)
                    .obLabel("Also works with \(names)")
            }
        }
    }
}

/// A monochrome glyph tile for an agent.
struct AgentGlyph: View {
    let cli: AgentCLI
    var inverted = false
    var size: CGFloat = 32

    var symbol: String {
        switch cli {
        case .codex: return "bubble.left.and.text.bubble.right.fill"
        case .claude: return "asterisk"
        case .antigravity: return "triangle.fill"
        case .opencode: return "chevron.left.forwardslash.chevron.right"
        case .pi: return "function"
        case .gemini: return "sparkle"
        case .qwen: return "q.circle.fill"
        case .cursor: return "cursorarrow"
        }
    }

    var body: some View {
        Image(systemName: symbol).font(.system(size: size * 0.44, weight: .semibold))
            .foregroundStyle(inverted ? OB.actionText : OB.ink)
            .frame(width: size, height: size)
            .background(RoundedRectangle(cornerRadius: size * 0.28, style: .continuous).fill(inverted ? OB.action : OB.card))
            .accessibilityHidden(true)
    }
}

/// What a CLI's status means, in words.
func agentStatusText(_ cli: AgentCLI, _ a: AgentAccount) -> String {
    switch a {
    case .checking: return "Checking"
    case .signedIn: return "Signed in on this Mac"
    case .installed: return "Installed"
    case .unknown: return "Installed, sign-in not checked"
    case .apiKeyOnly: return "Signed in with an API key, not a plan"
    case .signedOut: return "Not signed in. Run \(cli.binary) and sign in"
    case .timedOut: return "Did not answer. Check again"
    case .missing: return "Not installed"
    }
}

/// "Use my ChatGPT plan" / "Use my Claude plan".
struct PlanCard: View {
    let cli: AgentCLI
    let account: AgentAccount
    let selected: Bool
    let dataLine: String
    let pick: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                AgentGlyph(cli: cli, inverted: selected)
                Spacer()
                if selected {
                    Label("In use", systemImage: "checkmark")
                        .font(.system(size: 11.5, weight: .semibold)).labelStyle(.titleAndIcon)
                        .foregroundStyle(OB.ink)
                        .obLabel("\(cli.planTitle): in use")
                } else {
                    StatusDot(on: account.signedIn)
                }
            }
            Text(cli.planTitle).font(.system(size: 15, weight: .semibold)).foregroundStyle(OB.ink)
                .padding(.top, 14)
            Text(agentStatusText(cli, account)).font(.system(size: 12)).foregroundStyle(OB.ink2)
                .lineLimit(2).fixedSize(horizontal: false, vertical: true)
                .padding(.top, 3)
            Text(dataLine).font(.system(size: 12)).foregroundStyle(OB.ink2.opacity(0.8))
                .padding(.top, 1)
            Spacer(minLength: 12)
            if !selected && account.usable {
                Button(cli.buttonTitle, action: pick)
                    .buttonStyle(OBSecondaryButton())
                    .obControl(cli.buttonTitle, hint: cli.cardLine)
            }
        }
        .padding(16)
        .frame(maxWidth: .infinity, minHeight: 168, alignment: .topLeading)
        .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(OB.surface))
        .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous)
            .strokeBorder(selected ? OB.action : OB.line, lineWidth: selected ? 1.5 : 1))
        .shadow(color: .black.opacity(selected ? 0.08 : 0.04), radius: selected ? 10 : 4, y: selected ? 4 : 1)
        .accessibilityElement(children: .contain)
    }
}

struct StatusDot: View {
    let on: Bool
    var body: some View {
        Circle().fill(on ? Theme.Palette.go : OB.line).frame(width: 7, height: 7)
            .padding(.top, 4).accessibilityHidden(true)
    }
}

/// One installed CLI.
struct AgentRow: View {
    let cli: AgentCLI
    let account: AgentAccount
    let selected: Bool
    let pick: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            AgentGlyph(cli: cli, inverted: selected, size: 28)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(cli.accountName).font(.system(size: 13, weight: .semibold)).foregroundStyle(OB.ink)
                    Text(agentStatusText(cli, account)).font(.system(size: 12)).foregroundStyle(OB.ink2)
                }
                Text(cli.cardLine).font(.system(size: 12)).foregroundStyle(OB.ink2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 8)
            if selected {
                Label("In use", systemImage: "checkmark").font(.system(size: 11.5, weight: .semibold))
                    .foregroundStyle(OB.ink).obLabel("\(cli.accountName): in use")
            } else {
                Button("Use", action: pick).buttonStyle(OBSecondaryButton())
                    .obControl(cli.buttonTitle, hint: cli.cardLine)
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 10)
    }
}

/// Settings > Agent: a command line of your own, as the planner.
struct CustomCommandRow: View {
    @ObservedObject var state: AppState
    var isStatic = false
    let pick: (String) -> Void
    static let provider = "Custom command"

    var problem: String? {
        state.customCommand.isEmpty ? nil : BrainLaunch.customCommandProblem(state.customCommand)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Custom command").font(.system(size: 13, weight: .semibold)).foregroundStyle(OB.ink)
                Spacer()
                if state.provider == Self.provider {
                    Label("In use", systemImage: "checkmark").font(.system(size: 11.5, weight: .semibold)).foregroundStyle(OB.ink)
                } else {
                    Button("Use") { pick(Self.provider) }.buttonStyle(OBSecondaryButton())
                        .disabled(state.customCommand.isEmpty || problem != nil)
                        .obControl("Use custom command", hint: "Plans with your own command. It gets one request and must answer once.")
                }
            }
            Group {
                if isStatic {
                    OBFieldLook(text: state.customCommand.isEmpty ? "/usr/local/bin/my-agent --prompt {prompt} --image {screenshot}" : state.customCommand,
                                placeholder: state.customCommand.isEmpty, mono: true)
                } else {
                    TextField("/usr/local/bin/my-agent --prompt {prompt} --image {screenshot}", text: $state.customCommand)
                        .font(.system(size: 12, design: .monospaced)).textFieldStyle(.roundedBorder)
                }
            }
            .obControl("Custom command", hint: "An absolute path, then arguments. {prompt} and {screenshot} are filled in.")
            Text(problem ?? "Absolute path to a program you trust. {prompt} and {screenshot} must be arguments of their own. It runs with no keys in its environment, in an empty folder, and gets 90 seconds.")
                .font(.system(size: 12)).foregroundStyle(problem == nil ? OB.ink2 : Theme.Palette.stop)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(OB.surface))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(OB.line, lineWidth: 1))
    }
}
