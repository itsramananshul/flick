package dev.flick.android.link

import java.net.URI
import java.net.URLDecoder
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * Pairing codes and proofs for Flick Link (docs/link.md, Pairing). Same
 * derivations as desktop/src/flick/link/codes.py; tests pin them to the same values.
 */
object LinkCodes {
    private const val ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
    private const val CODE_CHARACTERS = 16
    private val random = SecureRandom()

    /** The code as typed (any case, dashes, spaces, O for 0) in canonical form, or null. */
    fun normalize(code: String): String? {
        if (code.length > 64) return null
        val plain = code.filterNot { it.isWhitespace() || it == '-' || it == '_' || it == '.' }
            .uppercase()
            .map { when (it) { 'O' -> '0'; 'I', 'L' -> '1'; else -> it } }
            .joinToString("")
        return plain.takeIf { it.length == CODE_CHARACTERS && it.all { c -> c in ALPHABET } }
    }

    fun key(code: String): ByteArray {
        val plain = requireNotNull(normalize(code)) { "invalid pairing code" }
        return MessageDigest.getInstance("SHA-256").digest("flick-link v1 code\n$plain".toByteArray())
    }

    private fun mac(key: ByteArray, vararg parts: String): String {
        val hmac = Mac.getInstance("HmacSHA256")
        hmac.init(SecretKeySpec(key, "HmacSHA256"))
        return hex(hmac.doFinal(parts.joinToString("\n").toByteArray()))
    }

    fun joinerProof(key: ByteArray, pin: String, nonce: String): String = mac(key, "joiner", pin, nonce)

    fun inviterConfirm(key: ByteArray, pin: String, nonce: String, token: String): String =
        mac(key, "inviter", pin, nonce, token)

    /** Constant-time comparison of two hex strings. */
    fun same(a: String?, b: String?): Boolean =
        a != null && b != null && MessageDigest.isEqual(a.toByteArray(), b.toByteArray())

    fun newNonce(): String = randomHex(16)
    fun newNodeId(): String = randomHex(16)

    fun isHex(value: String?, length: Int): Boolean =
        value != null && value.length == length && value.all { it in '0'..'9' || it in 'a'..'f' }

    fun sha256Hex(bytes: ByteArray): String = hex(MessageDigest.getInstance("SHA-256").digest(bytes))

    private fun randomHex(bytes: Int): String = ByteArray(bytes).also(random::nextBytes).let(::hex)

    private fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }

    /** What a flick://link/pair?h=&p=&c=&f=&n= link (a desktop's QR code) holds. */
    data class PairLink(val host: String, val port: Int, val code: String, val pin: String, val name: String)

    fun parsePairLink(link: String): PairLink? = runCatching {
        val uri = URI(link.trim())
        if (uri.scheme != "flick" || uri.host != "link" || uri.path != "/pair") return null
        val query = uri.rawQuery.orEmpty().split('&').mapNotNull { item ->
            val parts = item.split('=', limit = 2)
            if (parts.size == 2) URLDecoder.decode(parts[0], "UTF-8") to URLDecoder.decode(parts[1], "UTF-8") else null
        }.toMap()
        val port = query["p"]?.toIntOrNull() ?: return null
        val pin = query["f"] ?: return null
        val code = normalize(query["c"].orEmpty()) ?: return null
        val host = query["h"].orEmpty()
        if (port !in 1..65535 || !isHex(pin, 64) || !LinkRoute.validHost(host)) return null
        PairLink(host, port, code, pin, query["n"].orEmpty().take(64))
    }.getOrNull()
}
