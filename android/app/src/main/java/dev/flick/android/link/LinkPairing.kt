package dev.flick.android.link

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject

/** Joining a desktop's invitation (docs/link.md, Pairing). A phone never serves. */
object LinkPairing {
    /**
     * Pairs with the desktop at [host]:[port] that shows [code]. [pin] comes
     * from a QR code and must match the certificate seen. Returns the desktop.
     */
    suspend fun join(store: LinkStore, host: String, port: Int, code: String, pin: String?): LinkStore.Desktop =
        withContext(Dispatchers.IO) {
            val trimmedHost = host.trim()
            if (!LinkRoute.validHost(trimmedHost)) throw LinkException(400, "Enter the computer's address.")
            val normalized = LinkCodes.normalize(code) ?: throw LinkException(400, "Check the pairing code.")
            val key = LinkCodes.key(normalized)
            val seen = LinkWire.probePin(trimmedHost, port)
            if (pin != null && !LinkCodes.same(seen, pin)) {
                throw LinkException(495, "That address shows a different computer than the QR code.")
            }
            val nonce = LinkCodes.newNonce()
            val me = JSONObject().put("id", store.nodeId).put("name", store.nodeName).put("kind", "android")
            val body = JSONObject().put("v", 1).put("nonce", nonce)
                .put("proof", LinkCodes.joinerProof(key, seen, nonce)).put("node", me)
            val answer = LinkWire.post(trimmedHost, port, "pair", body, seen)
            val node = answer.optJSONObject("node") ?: throw LinkException(502, "invalid answer")
            val token = answer.optString("token")
            val id = node.optString("id")
            if (!LinkCodes.isHex(token, 64) || !LinkCodes.isHex(id, 32) ||
                !LinkCodes.same(answer.optString("confirm"), LinkCodes.inviterConfirm(key, seen, nonce, token))
            ) {
                throw LinkException(401, "The computer did not prove it shows this code.")
            }
            val finish = JSONObject().put("endpoint", JSONObject.NULL).put("token", JSONObject.NULL)
            LinkWire.post(trimmedHost, port, "pair/finish", finish, seen, token = token, node = store.nodeId)
            val desktop = LinkStore.Desktop(
                id = id,
                name = node.optString("name").take(40).ifEmpty { "Computer" },
                kind = node.optString("kind").take(10),
                hosts = listOf(trimmedHost),
                port = port,
                pin = seen,
            )
            store.save(desktop, token)
            desktop
        }

    /** Tells the desktop to forget this phone (best effort), then forgets it here. */
    suspend fun remove(store: LinkStore, desktop: LinkStore.Desktop) = withContext(Dispatchers.IO) {
        val token = store.token(desktop.id)
        if (token != null) {
            for (host in desktop.hosts) {
                val told = runCatching {
                    LinkWire.post(host, desktop.port, "unpair", JSONObject(), desktop.pin, token, store.nodeId, 4_000)
                }.isSuccess
                if (told) break
            }
        }
        store.remove(desktop.id)
    }
}
