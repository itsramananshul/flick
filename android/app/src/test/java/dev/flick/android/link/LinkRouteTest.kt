package dev.flick.android.link

import dev.flick.android.link.LinkRoute.Decision
import org.junit.Assert.assertEquals
import org.junit.Test

class LinkRouteTest {
    private val me = LinkRoute.Node("0".repeat(32), "Pixel 9", "android", null)
    private val mac = LinkRoute.Node("1".repeat(32), "Sam's MacBook", "mac", "1".repeat(32))
    private val pc = LinkRoute.Node("2".repeat(32), "Studio PC", "windows", "2".repeat(32))
    private val iphone = LinkRoute.Node("3".repeat(32), "iPhone", "iphone", "1".repeat(32))

    private fun route(text: String, default: String? = null) =
        LinkRoute.route(text, me, listOf(mac, pc), listOf(iphone), default)

    @Test
    fun devicePhrasesPickTheNode() {
        assertEquals(Decision.Remote("open Chrome", mac), route("On my Mac, open Chrome"))
        assertEquals(Decision.Remote("open Notepad", pc), route("open Notepad on Windows."))
        assertEquals(Decision.Remote("open Notepad", pc), route("on Studio PC: open Notepad"))
        assertEquals(Decision.Remote("open Notes", iphone), route("on the iPhone, open Notes"))
        assertEquals(Decision.Here("open Maps"), route("on my phone, open Maps"))
        assertEquals(Decision.Here("open Maps"), route("On my Android open Maps"))
    }

    @Test
    fun plainRequestsUseTheDefault() {
        assertEquals(Decision.Here("open Chrome"), route("open Chrome"))
        assertEquals(Decision.Remote("open Chrome", mac), route("open Chrome", default = mac.id))
        assertEquals(Decision.Here("turn on the pc"), route("turn on the pc"))
        assertEquals(Decision.Here("search for iphone cases on amazon"), route("search for iphone cases on amazon"))
    }

    @Test
    fun unpairedKindsAreRefused() {
        val decision = LinkRoute.route("on linux, open a terminal", me, listOf(mac), emptyList(), null)
        assertEquals(Decision.Refused("open a terminal", "No Linux computer is paired with this device."), decision)
    }
}
