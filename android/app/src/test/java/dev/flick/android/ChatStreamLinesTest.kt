package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The JSON inside data lines goes through org.json, which plain JVM tests only have as a stub; framing is tested here. */
class ChatStreamLinesTest {

    @Test
    fun tellsAnEventStreamFromAPlainJsonBody() {
        assertTrue(ChatStreamLines.isEventStreamLine("data: {\"choices\":[]}"))
        assertTrue(ChatStreamLines.isEventStreamLine(": keep-alive"))
        assertTrue(ChatStreamLines.isEventStreamLine("event: message"))
        assertFalse(ChatStreamLines.isEventStreamLine("{\"choices\":[{\"message\":{\"content\":\"hi\"}}]}"))
    }

    @Test
    fun recognisesTheEndAndLinesWithoutText() {
        assertEquals(ChatStreamLines.Event.Finished, ChatStreamLines.parse("data: [DONE]"))
        assertEquals(ChatStreamLines.Event.Finished, ChatStreamLines.parse("data:[DONE]"))
        assertEquals(ChatStreamLines.Event.NoText, ChatStreamLines.parse(": keep-alive"))
        assertEquals(ChatStreamLines.Event.NoText, ChatStreamLines.parse("event: message"))
        assertEquals(ChatStreamLines.Event.NoText, ChatStreamLines.parse("data:"))
    }
}
