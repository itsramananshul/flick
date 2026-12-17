package dev.flick.android.link

import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.URL
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.HttpsURLConnection
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocket
import javax.net.ssl.X509TrustManager
import org.json.JSONObject

class LinkException(val status: Int, message: String) : Exception(message)

/**
 * HTTPS to a desktop's link server (docs/link.md, Transport). The server
 * certificate must have the pinned SHA-256: the check runs in the handshake,
 * before the request (and its token) is written. Blocking: call off the main thread.
 */
object LinkWire {
    private const val MAX_ANSWER = 256 * 1024

    private class PinCheck(val pin: String?) : X509TrustManager {
        @Volatile var seen: String? = null
        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) =
            throw CertificateException("no client certificates")
        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            val leaf = chain?.firstOrNull() ?: throw CertificateException("no certificate")
            val fingerprint = LinkCodes.sha256Hex(leaf.encoded)
            seen = fingerprint
            if (pin != null && !LinkCodes.same(fingerprint, pin)) throw CertificateException("pin mismatch")
        }
        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }

    private fun context(check: PinCheck): SSLContext =
        SSLContext.getInstance("TLS").apply { init(null, arrayOf(check), SecureRandom()) }

    private fun bracket(host: String) = if (host.contains(':')) "[$host]" else host

    /** The pin of whatever answers TLS at host:port. Sends no request. */
    fun probePin(host: String, port: Int, timeoutMillis: Int = 6_000): String {
        val check = PinCheck(null)
        val socket = context(check).socketFactory.createSocket() as SSLSocket
        socket.use {
            it.soTimeout = timeoutMillis
            it.connect(InetSocketAddress(host, port), timeoutMillis)
            it.startHandshake()
        }
        return check.seen ?: throw LinkException(502, "no certificate")
    }

    /** POST /v1/link/[op]. Throws [LinkException] for a refusal, IOException when unreachable. */
    fun post(
        host: String,
        port: Int,
        op: String,
        body: JSONObject,
        pin: String,
        token: String? = null,
        node: String? = null,
        timeoutMillis: Int = 8_000,
    ): JSONObject {
        val check = PinCheck(pin)
        val connection = URL("https://${bracket(host)}:$port/v1/link/$op").openConnection() as HttpsURLConnection
        try {
            connection.sslSocketFactory = context(check).socketFactory
            connection.hostnameVerifier = javax.net.ssl.HostnameVerifier { _, _ -> true } // the pin is the check
            connection.connectTimeout = minOf(timeoutMillis, 5_000)
            connection.readTimeout = timeoutMillis
            connection.requestMethod = "POST"
            connection.doOutput = true
            connection.useCaches = false
            connection.instanceFollowRedirects = false
            connection.setRequestProperty("Content-Type", "application/json")
            connection.setRequestProperty("Connection", "close")
            if (token != null) connection.setRequestProperty("Authorization", "Bearer $token")
            if (node != null) connection.setRequestProperty("X-Flick-Node", node)
            val payload = body.toString().toByteArray()
            connection.setFixedLengthStreamingMode(payload.size)
            connection.outputStream.use { it.write(payload) }
            val status = connection.responseCode
            val stream = if (status == HttpURLConnection.HTTP_OK) connection.inputStream else connection.errorStream
            val text = stream?.use { input ->
                val bytes = input.readNBytes(MAX_ANSWER + 1)
                if (bytes.size > MAX_ANSWER) throw LinkException(502, "answer too large")
                String(bytes)
            }.orEmpty()
            val answer = runCatching { JSONObject(text.ifEmpty { "{}" }) }.getOrElse { throw LinkException(502, "invalid answer") }
            if (status != HttpURLConnection.HTTP_OK) {
                throw LinkException(status, answer.optString("error").ifEmpty { "request refused" })
            }
            return answer
        } catch (sslProblem: javax.net.ssl.SSLException) {
            if (check.seen != null && !LinkCodes.same(check.seen, pin)) {
                throw LinkException(495, "certificate does not match the paired device")
            }
            throw sslProblem
        } finally {
            connection.disconnect()
        }
    }
}
