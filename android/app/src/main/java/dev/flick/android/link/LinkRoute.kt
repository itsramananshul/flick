package dev.flick.android.link

/**
 * Which node runs a request (docs/link.md, Routing), the phone's side of
 * desktop/src/flick/link/route.py: "on my Mac, open Chrome", "open Maps on the
 * iPhone", a node's own name, else the default target, else this phone.
 */
object LinkRoute {
    data class Node(val id: String, val name: String, val kind: String, val via: String?)

    sealed class Decision {
        /** Run on this phone, with [text] (the device phrase removed, if there was one). */
        data class Here(val text: String) : Decision()
        data class Remote(val text: String, val target: Node) : Decision()
        data class Refused(val text: String, val reason: String) : Decision()
    }

    private val kindWords = mapOf(
        "mac" to listOf("mac", "macbook", "macbook pro", "macbook air", "imac", "mac mini", "mac studio", "mac pro"),
        "windows" to listOf("windows", "windows pc", "windows laptop", "windows computer", "pc"),
        "linux" to listOf("linux", "linux pc", "linux computer"),
        "iphone" to listOf("iphone"),
        "android" to listOf("android", "android phone", "pixel", "galaxy"),
    )
    private val phoneWords = listOf("phone", "mobile", "cell phone", "cellphone")
    private val phoneKinds = setOf("android", "iphone")
    private val particleVerbs = setOf("turn", "switch", "log", "logged", "sign", "signed", "click", "tap", "press", "focus", "hold")

    private fun normalized(text: String): String =
        text.lowercase().replace(Regex("[^\\p{L}\\p{N}\\s]"), " ").split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" ")

    /**
     * [me]: this phone. [desktops]: paired desktops (via = their own id).
     * [phones]: phones reachable through a desktop's inbox (via = that desktop).
     * [seen]: node id -> when last heard from. [defaultTarget]: a node id or null.
     */
    fun route(
        text: String,
        me: Node,
        desktops: List<Node>,
        phones: List<Node>,
        defaultTarget: String?,
        seen: Map<String, Long> = emptyMap(),
    ): Decision {
        val candidates = (desktops + phones.filter { p -> desktops.none { it.id == p.id } && p.id != me.id })
        val phrases = buildList {
            (listOf(me) + candidates).forEach { node ->
                val name = normalized(node.name)
                if (name.length >= 2) add(name to "id:${node.id}")
            }
            kindWords.forEach { (kind, words) -> words.forEach { add(it to "kind:$kind") } }
            phoneWords.forEach { add(it to "phone") }
        }.sortedByDescending { it.first.length }

        val found = split(text, phrases)
        if (found == null) {
            val target = candidates.firstOrNull { it.id == defaultTarget }
            return when {
                defaultTarget == null -> Decision.Here(text)
                target == null -> Decision.Refused(text, "The default device is no longer paired. Choose another in Settings.")
                else -> Decision.Remote(text, target)
            }
        }
        val (key, rest) = found
        fun latest(nodes: List<Node>) = nodes.maxByOrNull { seen[it.id] ?: 0L }
        return when {
            key.startsWith("id:") -> {
                val id = key.removePrefix("id:")
                if (id == me.id) Decision.Here(rest) else Decision.Remote(rest, candidates.first { it.id == id })
            }
            key.startsWith("kind:") -> {
                val kind = key.removePrefix("kind:")
                if (kind == me.kind) return Decision.Here(rest)
                val node = latest(candidates.filter { it.kind == kind })
                    ?: return Decision.Refused(rest, "No ${kindName(kind)} is paired with this device.")
                Decision.Remote(rest, node)
            }
            // "my phone" on a phone is this phone.
            me.kind in phoneKinds -> Decision.Here(rest)
            else -> latest(candidates.filter { it.kind in phoneKinds })?.let { Decision.Remote(rest, it) }
                ?: Decision.Refused(rest, "No phone is paired with this device.")
        }
    }

    /** (key, rest) when [text] names a device at its start or end. */
    fun split(text: String, phrases: List<Pair<String, String>>): Pair<String, String>? {
        for ((phrase, key) in phrases) {
            val words = phrase.split(" ").joinToString("\\s+") { Regex.escape(it) }
            val lead = Regex("^\\s*(?:please\\s+)?on\\s+(?:my\\s+|the\\s+)?$words\\b[\\s,:;.!\\-–—]*(\\S.*)$", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
                .find(text)
            if (lead != null) return key to lead.groupValues[1].trim()
            val tail = Regex("^(.*\\S)\\s+on\\s+(?:my\\s+|the\\s+)?$words\\s*[.!?]*\\s*$", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
                .find(text)
            if (tail != null) {
                val rest = tail.groupValues[1]
                if (rest.trim().split(Regex("\\s+")).last().lowercase() !in particleVerbs) return key to rest.trim(' ', ',')
            }
        }
        return null
    }

    fun kindName(kind: String): String = when (kind) {
        "mac" -> "Mac"
        "windows" -> "Windows PC"
        "linux" -> "Linux computer"
        "iphone" -> "iPhone"
        "android" -> "Android phone"
        else -> kind
    }

    /** An IP literal or a DNS name: nothing else is dialled. */
    fun validHost(host: String): Boolean {
        if (host.isEmpty() || host.length > 253) return false
        if (host.contains(':')) return host.all { it.isLetterOrDigit() || it == ':' || it == '.' || it == '%' }
        return host.trimEnd('.').split('.').all { label ->
            label.isNotEmpty() && label.length <= 63 && label.all { it.isLetterOrDigit() && it.code < 128 || it == '-' }
        }
    }

    /** Loopback, private, Tailscale (100.64/10), link-local and unique-local addresses only. */
    fun privateAddress(ip: String): Boolean {
        val v4 = ip.removePrefix("::ffff:").split('.').mapNotNull { it.toIntOrNull() }
        if (v4.size == 4 && ip.removePrefix("::ffff:").count { it == '.' } == 3) {
            val (a, b) = v4
            return a == 10 || a == 127 || (a == 192 && b == 168) || (a == 172 && b in 16..31) ||
                (a == 100 && b in 64..127) || (a == 169 && b == 254)
        }
        val lower = ip.lowercase().substringBefore('%')
        return lower == "::1" || lower.startsWith("fc") || lower.startsWith("fd") || lower.startsWith("fe8") ||
            lower.startsWith("fe9") || lower.startsWith("fea") || lower.startsWith("feb")
    }
}
