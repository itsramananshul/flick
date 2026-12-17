package dev.flick.android

/**
 * Scrubs credentials from text before Flick shows or logs it, like the desktop
 * redact.py. Proxies sometimes echo the request back in an error, key
 * included; the rest of the message (status, error type) stays readable.
 */
object SecretRedactor {

    const val MARK = "[redacted]"

    // Shorter values are not keys and would scrub ordinary words.
    private const val MINIMUM_SECRET_LENGTH = 8

    private val tokenShapes = listOf(
        // Authorization: Bearer <token>, Basic <token>
        Regex("""\b(Bearer|Basic)\s+[A-Za-z0-9._~+/=\-]{6,}""", RegexOption.IGNORE_CASE) to "$1 $MARK",
        // ?key=..., &api_key=..., &access_token=...
        Regex("""([?&;](?:key|api[_-]?key|apikey|access[_-]?token|token|secret|sig|signature)=)[^&\s"'<>]+""", RegexOption.IGNORE_CASE) to "$1$MARK",
        // "api_key": "...", x-api-key: ..., authorization: <raw token>
        Regex("""((?:x-api-key|api[_-]?key|access[_-]?token|authorization)"?\s*[:=]\s*"?)(?!Bearer\b|Basic\b)[^\s"',;&}]{6,}""", RegexOption.IGNORE_CASE) to "$1$MARK",
        // OpenAI, OpenRouter, Anthropic style: sk-..., sk-or-v1-..., sk-ant-...
        Regex("""\bsk-[A-Za-z0-9_\-]{8,}""") to MARK,
        // Google API keys
        Regex("""\bAIza[0-9A-Za-z_\-]{30,}""") to MARK,
        // JWTs
        Regex("""\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{4,}\.[A-Za-z0-9_-]{4,}""") to MARK,
        // user:password@ in a URL
        Regex("""(://)[^\s/@]+:[^\s/@]+@""") to "$1$MARK@",
    )

    /** [text] with every [knownSecrets] value and common token shapes replaced by [MARK]. */
    fun redact(text: String, knownSecrets: Collection<String> = emptyList()): String {
        var redactedText = text
        // Longest first: replacing a shorter value first could leave the tail of a longer one visible.
        knownSecrets
            .map { it.trim() }
            .filter { it.length >= MINIMUM_SECRET_LENGTH }
            .sortedByDescending { it.length }
            .forEach { secret -> redactedText = redactedText.replace(secret, MARK) }
        for ((pattern, replacement) in tokenShapes) redactedText = pattern.replace(redactedText, replacement)
        return redactedText
    }
}
