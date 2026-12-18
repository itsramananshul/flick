import FlickCore
import Foundation
import Testing
@testable import FlickClient

/// Live: a new browser window listed its toolbar and nothing of its page,
/// because the app had never been asked for its own role.
struct AXPresenceTests {
    @Test func theFirstAnswerOfEachProcessInstanceIsKept() {
        var l = AXPresence.Ledger()
        let a = ProcessIdentity(pid: 7, startSec: 1, startUsec: 0), b = ProcessIdentity(pid: 7, startSec: 9, startUsec: 0)
        l.record(a, now: 10)
        l.record(a, now: 20)
        l.record(b, now: 30)  // the pid was used again
        #expect(l.first[a] == 10 && l.first[b] == 30)
    }

    @Test func aReadIsFollowedOnlyWhileTheTreeMayStillCome() {
        #expect(AXPresence.treeMayFollow(firstAsked: 5.01, readAt: 5))  // asked by this read
        #expect(AXPresence.treeMayFollow(firstAsked: 4.8, readAt: 5))  // by the password search just before
        #expect(!AXPresence.treeMayFollow(firstAsked: 3, readAt: 5))
        #expect(!AXPresence.treeMayFollow(firstAsked: nil, readAt: 5))  // it never answered: nothing to wait for
        #expect(AXPresence.followUps == AXPresence.followUps.sorted() && AXPresence.followUps.first! > 0)
    }
}
