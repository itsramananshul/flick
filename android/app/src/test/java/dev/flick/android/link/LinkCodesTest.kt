package dev.flick.android.link

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LinkCodesTest {
    private val nonce = "0123456789abcdef0123456789abcdef"

    @Test
    fun proofsMatchTheDesktop() {
        // The same values desktop/src/flick/link/codes.py gives (docs/link.md, Pairing).
        val key = LinkCodes.key("abcd-efgh-jkmn-pqrs")
        assertEquals("d6ded05928f5efa69f968d20a86b0b6af134ad62afba11650f6b602ef12a389d", key.joinToString("") { "%02x".format(it) })
        assertEquals(
            "19694bdb3da3cba2cb98389b89832ead50895d33639e02ba32d242ee2af5758a",
            LinkCodes.joinerProof(key, "a".repeat(64), nonce),
        )
        assertEquals(
            "e68c4158210915ef5895e254a40edf4b2d620c32be99993801c3b0f3d8033f4c",
            LinkCodes.inviterConfirm(key, "a".repeat(64), nonce, "b".repeat(64)),
        )
    }

    @Test
    fun codesForgiveTyping() {
        assertEquals("ABCDEFGHJKMNPQRS", LinkCodes.normalize("abcd efgh-jkmn-pqrs"))
        assertEquals("0011111111111111", LinkCodes.normalize("o0il-1111-1111-1111"))
        assertNull(LinkCodes.normalize("ABCD"))
        assertNull(LinkCodes.normalize("ABCD-EFGH-JKMN-PQRU"))
    }

    @Test
    fun pairLinksParseAndRefuseJunk() {
        val link = LinkCodes.parsePairLink(
            "flick://link/pair?h=192.168.1.20&p=8767&c=ABCDEFGHJKMNPQRS&f=${"f".repeat(64)}&n=Anshul%27s%20Mac",
        )
        assertEquals(LinkCodes.PairLink("192.168.1.20", 8767, "ABCDEFGHJKMNPQRS", "f".repeat(64), "Anshul's Mac"), link)
        assertNull(LinkCodes.parsePairLink("https://link/pair?h=x"))
        assertNull(LinkCodes.parsePairLink("flick://link/pair?h=x&p=0&c=ABCDEFGHJKMNPQRS&f=${"f".repeat(64)}"))
        assertNull(LinkCodes.parsePairLink("flick://link/pair?h=x&p=1&c=ABCDEFGHJKMNPQRS&f=zz"))
    }

    @Test
    fun onlyPrivateAddressesCount() {
        listOf("192.168.1.4", "10.0.0.2", "172.20.1.1", "100.101.1.2", "127.0.0.1", "fd7a:115c:a1e0::1", "fe80::1%wlan0")
            .forEach { assertTrue(it, LinkRoute.privateAddress(it)) }
        listOf("8.8.8.8", "100.128.0.1", "172.32.0.1", "2001:4860::1").forEach { assertFalse(it, LinkRoute.privateAddress(it)) }
    }

    @Test
    fun notesFollowASlidingWindow() {
        assertEquals(listOf("a"), LinkNode.newNotes(emptyList(), listOf("a")))
        assertEquals(listOf("b"), LinkNode.newNotes(listOf("a"), listOf("a", "b")))
        assertEquals(emptyList<String>(), LinkNode.newNotes(listOf("a", "b"), listOf("a", "b")))
        assertEquals(listOf("d"), LinkNode.newNotes(listOf("a", "b", "c"), listOf("b", "c", "d")))
    }
}
