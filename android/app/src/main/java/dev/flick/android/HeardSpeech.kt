package dev.flick.android

/**
 * Small rules for what Flick hears while it is always listening. The user
 * doesn't have to say "hey flick", but may, so the name is dropped before
 * the request goes to the AI. "Stop" and friends are handled on the phone
 * at once instead of waiting for the AI.
 */
object HeardSpeech {

    // Recognizers often hear "flick" as one of these. The ones that are also
    // ordinary words ("click", "slick") only count after a greeting.
    private val leadingWakeWordPattern = Regex(
        """^\s*(?:(?:hey|hi|hello|ok|okay)[\s,]+(?:flick|flicks|flic|flik|click|slick|flake)|(?:flick|flicks|flic|flik))\b[\s,.!?]*""",
        RegexOption.IGNORE_CASE,
    )

    private val stopPhrases = setOf(
        "stop", "stop it", "stop that", "stop stop", "cancel", "cancel that", "never mind", "nevermind",
        "wait", "hold on", "be quiet", "quiet", "shut up", "that's enough", "enough",
    )

    /** True when [transcript] starts with Flick's name, e.g. "hey flick, ..." */
    fun startsWithWakeWord(transcript: String): Boolean = leadingWakeWordPattern.containsMatchIn(transcript)

    /** [transcript] without a leading "hey flick". */
    fun withoutWakeWord(transcript: String): String = transcript.replace(leadingWakeWordPattern, "").trim()

    /** True when everything the user said means "stop what you're doing". */
    fun isStopRequest(transcript: String): Boolean {
        val normalizedTranscript = withoutWakeWord(transcript)
            .lowercase()
            .replace(Regex("""[^a-z' ]"""), " ")
            .replace(Regex("""\s+"""), " ")
            .trim()
        return normalizedTranscript in stopPhrases
    }

    /**
     * True when [heardTranscript] is most likely Flick's own voice coming back
     * through the microphone while it speaks [textBeingSpoken]: nearly every
     * word heard is one Flick is saying. Lets Flick keep listening while it
     * talks, so the user can interrupt it.
     */
    fun isLikelyEchoOf(heardTranscript: String, textBeingSpoken: String?): Boolean {
        if (textBeingSpoken.isNullOrBlank()) return false
        val heardWords = words(heardTranscript)
        if (heardWords.isEmpty()) return true
        val spokenWords = words(textBeingSpoken).toSet()
        // A correction may share most of its words with the spoken reply.
        if (heardWords.any { it in correctionWords && it !in spokenWords }) return false
        val wordsFlickIsSaying = heardWords.count { it in spokenWords }
        return wordsFlickIsSaying.toFloat() / heardWords.size >= ECHO_WORD_SHARE
    }

    /** A recognizer may put residual playback and a short interruption in one segment. */
    fun endsWithStopAfterEcho(text: String, reply: String?): Boolean {
        if (reply.isNullOrBlank()) return false
        val heard = words(text)
        if (heard.size < 3 || heard.last() !in shortStops) return false
        val spoken = words(reply)
        if (heard.last() in spoken) return false
        val prefix = heard.dropLast(1)
        return spoken.asSequence().windowed(prefix.size).any { it == prefix }
    }

    private val shortStops = setOf("stop", "cancel", "wait")
    private val correctionWords = setOf("no", "instead", "actually", "rather", "different") + shortStops

    private fun words(text: String): List<String> =
        text.lowercase().replace(Regex("""[^\p{L}\p{N}' ]"""), " ").split(Regex("""\s+""")).filter { it.isNotBlank() }

    private const val ECHO_WORD_SHARE = 0.6f
}
