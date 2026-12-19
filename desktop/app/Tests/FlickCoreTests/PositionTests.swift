import Testing
@testable import FlickCore

@Suite struct PositionTests {
    @Test func readsTimesPercentagesAndNumbers() {
        #expect(Position("0:12") == .seconds(12) && Position("1:02:03.5") == .seconds(3723.5) && Position("90:00") == .seconds(5400))
        #expect(Position("35%") == .percent(35) && Position("35 %") == .percent(35) && Position("0,5") == .number(0.5) && Position("-3") == .number(-3))
        for bad in ["", "loud", "1:2:3:4", "1:75", "140%", ":12", "1e5", "nan"] { #expect(Position(bad) == nil, "\(bad)") }
    }

    @Test func goesOnlyWhereTheControlReaches() {
        #expect(Position.percent(50).target(min: 10, max: 30) == 20)
        #expect(Position.seconds(12).target(min: 0, max: 63) == 12)
        #expect(Position.seconds(12).target(min: 0, max: 1) == nil && Position.number(5).target(min: 5, max: 5) == nil)
        #expect(Position.shown(12.004, min: 0, max: 63.4, says: "0:12") == "0:12: 12 (it runs from 0 to 63.4)")
        #expect(Position.shown(0.5, min: 0, max: 1, says: "0.5") == "0.5 (it runs from 0 to 1)")
    }

    @Test func parsesTheLine() {
        #expect(CommandParser.parse(#"set #3 "0:12""#, width: nil, height: nil)?.command == .setElement(n: 3, value: "0:12"))
        #expect(CommandParser.parse(#"set #3 "loud""#, width: nil, height: nil)?.command == nil)
        #expect(Command.setElement(n: 3, value: "5").element == 3 && Command.setElement(n: 3, value: "5").isMutating)
    }
}
