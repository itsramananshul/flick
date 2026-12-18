package dev.flick.android

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.net.ConnectException
import java.net.MalformedURLException
import java.net.URL
import java.net.UnknownHostException

/** What someone who has just installed Flick reads when the model's address or key is wrong. */
class FriendlyErrorCaptionTest {

    private fun caption(exception: Exception) = friendlyErrorCaption(exception, apiKey = "secret-key-123")

    @Test
    fun anAddressThatIsNotHttpsSaysSo() {
        val withoutScheme = runCatching { URL("proxy.example.com/v1/chat/completions") }.exceptionOrNull() as MalformedURLException
        // Android's own words for http:// in a release build.
        val plainHttp = IOException("Cleartext HTTP traffic to 192.0.2.1 not permitted")
        for (exception in listOf(withoutScheme, plainHttp)) assertTrue(caption(exception).contains("has to start with https"))
    }

    @Test
    fun aRefusedKeySaysSo() {
        assertTrue(caption(VisionChatException("AI endpoint returned HTTP 401: {}", 401)).contains("didn't accept the key"))
        assertTrue(caption(VisionChatException("AI endpoint returned HTTP 404: no such model", 404)).contains("no such model"))
    }

    @Test
    fun anUnreachableServerSaysSo() {
        for (exception in listOf(UnknownHostException("x"), ConnectException("refused"))) {
            assertTrue(caption(exception).contains("couldn't reach your ai"))
        }
    }

    @Test
    fun theKeyIsNeverShown() {
        assertFalse(caption(VisionChatException("HTTP 400: bad secret-key-123", 400)).contains("secret-key-123"))
    }
}
