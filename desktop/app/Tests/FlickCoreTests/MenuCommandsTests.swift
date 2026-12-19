import Testing
@testable import FlickCore

struct MenuCommandsTests {
    /// What separates the user's own things from commands is how they are built.
    @Test func listsTheAppFilledInAreMarkedAsTheUsersOwn() {
        let entries = [
            MenuEntry(path: ["File", "New"], key: "cmd+n", action: "dispatch:"),
            MenuEntry(path: ["File", "Export…"], action: "dispatch:"),
            MenuEntry(path: ["Edit", "Find"], action: "dispatch:"),
            MenuEntry(path: ["Places", "Show All"], action: "showAll:"),
            MenuEntry(path: ["Places", "A page I read"], key: "cmd+1", action: "openEntry:"),
            MenuEntry(path: ["Places", "Another page"], action: "openEntry:"),
            MenuEntry(path: ["Windows", "My letter"]),
        ]
        let own = MenuCommands.infos(entries).filter { $0.data == true }.map { $0.path.last! }
        #expect(own == ["A page I read", "Another page", "My letter"])
    }

    /// An app that says nothing about how its entries are built: files and open windows still show by their form.
    @Test func withoutActionsFilesAndWindowsAreStillMarked() {
        let names = ["Export…", "Budget.xlsx", "~/notes", "https://example.com", "Letter", "Version 2.0", "Print."]
        let found = MenuCommands.infos(names.map { MenuEntry(path: ["File", $0]) }, windows: ["Letter", ""])
        #expect(found.filter { $0.data == true }.map { $0.path.last! } == ["Budget.xlsx", "~/notes", "https://example.com", "Letter"])
    }

    @Test func keysReadLikeTheOnesWeWrite() {
        #expect(MenuCommands.key("N", modifiers: 0) == "cmd+n")
        #expect(MenuCommands.key("N", modifiers: 3) == "cmd+option+shift+n")
        #expect(MenuCommands.key("B", modifiers: 12) == "ctrl+b")
        #expect(MenuCommands.key("B", modifiers: 8) == "b")
        #expect(MenuCommands.key("", modifiers: 0) == nil)
        #expect(MenuCommands.key("\u{1B}", modifiers: 0) == nil)
    }

    @Test func aPathIsReadAndMatchedLeniently() {
        #expect(MenuCommands.path("Insert > Picture > From File…") == ["Insert", "Picture", "From File…"])
        #expect(MenuCommands.same("From File…", "from file..."))
        #expect(!MenuCommands.same("Save", "Save As…"))
        #expect(CommandParser.parse("menu \"File > Export…\"")?.command == .menu(path: ["File", "Export…"]))
        #expect(CommandParser.parse("menu \"File\"")?.command == nil)
        #expect(!Command.menu(path: ["A", "B"]).isGuideSafe)
    }
}
