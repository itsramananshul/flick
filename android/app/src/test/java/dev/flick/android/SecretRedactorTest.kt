package dev.flick.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SecretRedactorTest {

    @Test
    fun scrubsTheConfiguredKeyWhereverItIsEchoed() {
        val apiKey = "litellm-1a2b3c4d5e6f"
        val redacted = SecretRedactor.redact("HTTP 401: invalid key litellm-1a2b3c4d5e6f for model x", listOf(apiKey))
        assertEquals("HTTP 401: invalid key [redacted] for model x", redacted)
    }

    @Test
    fun scrubsCommonTokenShapes() {
        val redacted = SecretRedactor.redact(
            "Authorization: Bearer abcdef123456 url https://proxy.example.com/v1?key=AIzaSyA1234567890abcdefghijklmnopqrstu " +
                "sk-or-v1-0123456789abcdef \"api_key\": \"zzzzzzzzzz\" https://user:hunter22@proxy.example.com",
        )
        assertFalse(redacted, redacted.contains("abcdef123456"))
        assertFalse(redacted, redacted.contains("AIzaSy"))
        assertFalse(redacted, redacted.contains("sk-or-v1"))
        assertFalse(redacted, redacted.contains("zzzzzzzzzz"))
        assertFalse(redacted, redacted.contains("hunter22"))
        assertTrue(redacted, redacted.contains("Bearer [redacted]"))
        assertTrue(redacted, redacted.contains("proxy.example.com"))
    }

    @Test
    fun leavesOrdinaryErrorsAndShortValuesAlone() {
        val errorText = "HTTP 400: model gpt-vision does not support stream"
        assertEquals(errorText, SecretRedactor.redact(errorText, listOf("", "short")))
    }
}
