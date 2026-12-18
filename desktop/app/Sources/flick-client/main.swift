import AppKit
import FlickClient
import FlickCore

// flick-client: headless Flick client. Same stack as the app, no menu-bar UI.
//
//   flick-client connect [--brain URL] [--mode drive|dry-run|guide] [--target-app NAME] [--capture screen|app]
//               [--confirmations on|off] [--fps 4] [--text "task [|| next task ...]"] [--overlay] [--once SECONDS]
//               [--screen-elements on|off]
//               [--tts system|openai|off]
//               [--live [--live-provider gemini-live:gemini-4-live] [--speak]]
//   flick-client act [--mode ...] [--target-app NAME] LINE...      run lines locally (no brain)
//   flick-client ax --app NAME [--depth N]                         print the AX tree
//   flick-client locate --app NAME --id IDENT [--in-app-frame] [--rect]   element center (or x y w h) in frame pixels
//   flick-client read --app NAME --id IDENT                        element value or title
//   flick-client elements --app NAME [--mode ...] [LINE...]        the element table; run `press #N` lines on it
//   flick-client elements --screen [--rows]                       the whole-screen table (app in front, menu bar, Dock) and its read time
//   flick-client menus --app NAME [--rows]                         the app's menu commands, as the brain gets them
//   flick-client overlay-demo [--seconds N] [--state all|...]      show the overlay states
//   flick-client draw-shots --fixture PNG [--fixture-dark PNG] --out DIR   render every drawing offscreen
//   flick-client doctor                                            permissions and displays

struct Args {
    var positional: [String] = []
    var options: [String: String] = [:]
    var flags: Set<String> = []

    init(_ argv: [String]) {
        var i = 0
        let flagNames: Set<String> = ["overlay", "drive-consent", "json", "no-capture", "help", "sheet", "in-app-frame", "full-display", "live", "speak", "rect", "screen", "rows", "memory"]
        while i < argv.count {
            let a = argv[i]
            if a.hasPrefix("--") {
                let key = String(a.dropFirst(2))
                if let eq = key.firstIndex(of: "=") {
                    options[String(key[..<eq])] = String(key[key.index(after: eq)...])
                } else if flagNames.contains(key) {
                    flags.insert(key)
                } else if i + 1 < argv.count {
                    options[key] = argv[i + 1]
                    i += 1
                } else {
                    flags.insert(key)
                }
            } else {
                positional.append(a)
            }
            i += 1
        }
    }

    func mode(default d: InputMode = .dryRun) -> InputMode {
        guard let m = options["mode"] else { return d }
        guard let mode = InputMode(rawValue: m) else { fail("unknown mode '\(m)' (drive|dry-run|guide)") }
        return mode
    }

    var app: String? { options["app"] ?? options["target-app"] }
}

let usage = """
usage: flick-client <command> [options]
  connect       stream to a brain and execute its commands
  act           run command lines locally, no brain
  ax            print an app's accessibility tree
  locate        print an element's center in frame pixels
  read          print an element's value
  elements      print the element table the client sends; act on it by id
  video         pictures or sound out of a video file, as the brain gets them (JSON in, JSON out)
  menus         count an app's menu commands; --rows lists them (never the user's own entries)
  overlay-demo  show the overlay states (companion, bubble, pill, ink)
  draw-shots    render every drawing over FixtureApp offscreen (PNG files)
  doctor       check permissions and displays
"""

var argv = Array(CommandLine.arguments.dropFirst())
guard let sub = argv.first else {
    print(usage)
    exit(2)
}
argv.removeFirst()
let args = Args(argv)

switch sub {
case "ax":
    guard let app = args.app else { fail("ax needs --app") }
    Probe.dump(app: app, depth: Int(args.options["depth"] ?? "12") ?? 12)
case "locate":
    guard let app = args.app, let id = args.options["id"] else { fail("locate needs --app and --id") }
    let appFrame = args.flags.contains("in-app-frame")
    if args.flags.contains("rect") {
        let r = Probe.locateRect(app: app, id: id, appFrame: appFrame)
        print("\(r.x) \(r.y) \(r.w) \(r.h)")
    } else {
        let r = Probe.locate(app: app, id: id, appFrame: appFrame)
        print("\(r.x) \(r.y)")
    }
case "read":
    guard let app = args.app, let id = args.options["id"] else { fail("read needs --app and --id") }
    print(Probe.read(app: app, id: id))
case "act":
    if args.positional.isEmpty { fail("act needs at least one command line") }
    let mode = args.mode()
    if mode == .drive { fail("act refuses drive mode; use the app with explicit consent") }
    Probe.act(lines: args.positional, mode: mode, app: args.app)
case "hit":
    // flick-client hit --app NAME X Y (frame pixels): what AX sees at a point.
    guard let app = args.app, args.positional.count == 2, let x = Double(args.positional[0]), let y = Double(args.positional[1]) else {
        fail("hit needs --app NAME X Y")
    }
    let root = AXNode.application(pid: Probe.app(app).processIdentifier)
    let g = Displays.mapping(for: Displays.main).toGlobal(x, y)
    let p = CGPoint(x: g.x, y: g.y)
    print("global \(Probe.fmt(p))")
    print("hit test: \(root.element(at: p)?.description ?? "nil")")
    // What a whole-screen `press #N` checks before it clicks there.
    let pid = Probe.app(app).processIdentifier
    let under = Executor.pidUnder(p)
    print("under the point: pid \(under.map(String.init) ?? "nil") (\(under.flatMap { NSRunningApplication(processIdentifier: $0)?.localizedName } ?? "?")); "
        + "a click there is \(app)'s: \(Executor.pointBelongs(to: pid, at: p, own: getpid()))")
    if let n = root.elementOrDeepest(at: p) {
        print("refined:  \(n.description) actions=\(n.actions) focusSettable=\(n.isSettable(kAXFocusedAttribute))")
    }
case "elements":
    // flick-client elements --app NAME [--mode dry-run] ['press #2' ...]
    if args.flags.contains("screen") {
        Probe.screenElements(rows: args.flags.contains("rows"))
        break
    }
    guard let app = args.app else { fail("elements needs --app") }
    let mode = args.mode()
    if mode == .drive { fail("elements refuses drive mode") }
    Probe.elements(app: app, lines: args.positional, mode: mode)
case "menus":
    // flick-client menus --app NAME [--rows]: what `menus.query` answers, and how long reading took.
    guard let app = args.app else { fail("menus needs --app") }
    Probe.menus(app: app, rows: args.flags.contains("rows"))
case "video":
    // flick-client video '{"path": "~/a.mov", "count": 48, "distinct": true}': what `video.query` answers, as JSON.
    Probe.video(args.positional.first ?? "")
case "doctor":
    Doctor.run()
case "connect":
    Connect.run(args)
case "overlay-demo":
    OverlayDemo.run(args)
case "draw-shots":
    DrawShotsCommand.run(args)
case "-h", "--help", "help":
    print(usage)
default:
    print(usage)
    exit(2)
}
