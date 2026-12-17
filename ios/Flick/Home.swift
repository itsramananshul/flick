import SwiftUI

extension Color {
    static let ink = Color(red: 11/255, green: 11/255, blue: 12/255)
    static let smoke = Color(red: 42/255, green: 42/255, blue: 45/255)
    static let muted = Color(red: 161/255, green: 161/255, blue: 166/255)
}

struct Glass<S: InsettableShape>: View {
    let shape: S
    @Environment(\.accessibilityReduceTransparency) private var solid
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        ZStack {
            if !solid { shape.fill(.ultraThinMaterial) }
            shape.fill(.linearGradient(colors: [.smoke, .ink], startPoint: .top, endPoint: .bottom))
                .opacity(solid ? 1 : 0.68)
            shape.strokeBorder(.white.opacity(contrast == .increased ? 0.5 : 0.08))
            shape.strokeBorder(.linearGradient(colors: [.white.opacity(0.14), .clear],
                                              startPoint: .top, endPoint: UnitPoint(x: 0.5, y: 0.22)))
        }
        .shadow(color: .black.opacity(0.24), radius: 10, y: 4)
    }
}

struct Home: View {
    @ObservedObject var assistant: Assistant
    @Environment(\.accessibilityReduceMotion) private var still

    private var title: String {
        if !assistant.running { return "Off" }
        if !assistant.ready { return "Starting" }
        return assistant.working ? "Working" : "Listening"
    }

    private var hint: String {
        if !assistant.caption.isEmpty { return assistant.caption }
        if !assistant.setupNote.isEmpty { return assistant.setupNote }
        if !assistant.running { return "Tap to turn on" }
        if !assistant.ready { return "Getting the microphone ready" }
        return assistant.targetMac ? "Say what you need" : "Try “Open Calculator”"
    }

    var body: some View {
        GeometryReader { proxy in
            let side = min(260, proxy.size.width * 0.7, proxy.size.height * 0.42)
            ZStack {
                RadialGradient(colors: [Color(white: 0.125), .ink], center: UnitPoint(x: 0.5, y: 0.42),
                               startRadius: 0, endRadius: 380).ignoresSafeArea()
                if assistant.ready {
                    DotWaves()
                        .mask(RadialGradient(colors: [.clear, .white, .clear], center: .center,
                                             startRadius: side * 0.43, endRadius: side * 1.08))
                        .ignoresSafeArea()
                }
                VStack(spacing: 0) {
                    HStack(spacing: 5) {
                        Sail().frame(width: 17, height: 18)
                        Text("Flick").font(.title3.weight(.semibold))
                        Spacer()
                        Button { assistant.end(); assistant.settings = true } label: {
                            Image(systemName: "slider.horizontal.3").font(.system(size: 18, weight: .medium))
                                .frame(width: 44, height: 44)
                                .background(Glass(shape: Circle()))
                        }.accessibilityLabel("Settings")
                    }
                    Spacer()
                    Button {
                        if assistant.running { assistant.end() } else { assistant.start() }
                    } label: {
                        ZStack {
                            Circle().stroke(.white.opacity(0.1), lineWidth: 1.5)
                            Circle().trim(from: 0, to: assistant.ready ? 1 : assistant.running ? 0.18 : 0)
                                .stroke(.white, style: StrokeStyle(lineWidth: 1.5, lineCap: .round))
                                .rotationEffect(.degrees(-90))
                                .animation(.easeInOut(duration: still ? 0.18 : 0.55), value: assistant.ready)
                            Glass(shape: Circle()).frame(width: side * 0.785, height: side * 0.785)
                                .shadow(color: .black.opacity(0.32), radius: 28, y: 16)
                            Sail().frame(width: side * 0.26, height: side * 0.26)
                                .opacity(assistant.ready ? 1 : assistant.running ? 0.75 : 0.38)
                        }
                        .frame(width: side, height: side)
                        .contentShape(Circle())
                    }
                    .accessibilityLabel(assistant.running ? "Stop Flick" : "Start Flick")
                    .accessibilityValue(title)
                    VStack(spacing: 8) {
                        Text(title).font(.system(.largeTitle, weight: .semibold)).tracking(-0.8)
                        Text(hint).foregroundStyle(Color.muted).multilineTextAlignment(.center)
                            .lineLimit(4).minimumScaleFactor(0.8).truncationMode(.tail)
                    }
                    .padding(.top, 36)
                    if let seconds = assistant.seconds {
                        Button("Cancel · \(seconds)s") { Task { await assistant.cancelAction() } }
                            .font(.headline).foregroundStyle(.black)
                            .padding(.horizontal, 24).frame(minHeight: 46)
                            .background(.white, in: Capsule()).padding(.top, 16)
                    }
                    Spacer()
                    Button { assistant.end(); assistant.settings = true } label: {
                        HStack(spacing: 9) {
                            Circle().fill(assistant.ready ? Color(red: 0.2, green: 0.77, blue: 0.42) : .muted)
                                .frame(width: 6, height: 6)
                            Text(assistant.targetMac ? "Mac" : "iPhone").fontWeight(.medium)
                            Text("·").foregroundStyle(Color.muted)
                            Text(assistant.targetMac ? "Paired" : assistant.access.rawValue).foregroundStyle(Color.muted)
                            if let target = assistant.linkTarget {
                                Text("→ " + target).foregroundStyle(Color.muted).lineLimit(1)
                                    .accessibilityLabel("Default device: " + target)
                            }
                            Image(systemName: "chevron.right").font(.caption.weight(.semibold))
                                .foregroundStyle(Color.muted)
                        }
                        .font(.subheadline).padding(.horizontal, 16).frame(minHeight: 44)
                        .background(Glass(shape: Capsule()))
                    }
                }
                .padding(.horizontal, 22).padding(.vertical, 14)
            }
        }
        .buttonStyle(.plain)
        .onAppear { assistant.refreshSetup() }
        .sheet(isPresented: $assistant.settings, onDismiss: { assistant.refreshSetup() }) { Preferences(assistant: assistant) }
    }
}
