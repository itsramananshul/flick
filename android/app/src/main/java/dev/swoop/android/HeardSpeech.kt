package dev.swoop.android

/**
 * Small rules for what Swoop hears while it is always listening. The user
 * doesn't have to say "hey swoop", but may, so the name is dropped before
 * the request goes to the AI. "Stop" and friends are handled on the phone
 * at once instead of waiting for the AI.
 */
object HeardSpeech {

    // Recognizers often hear "swoop" as one of these. The ones that are also
    // ordinary words ("soup", "scoop") only count after a greeting.
    private val leadingWakeWordPattern = Regex(
        """^\s*(?:(?:hey|hi|hello|ok|okay)[\s,]+(?:swoop|swoops|swope|swoup|soup|scoop)|(?:swoop|swoops|swope|swoup))\b[\s,.!?]*""",
        RegexOption.IGNORE_CASE,
    )

    private val stopPhrases = setOf(
        "stop", "stop it", "stop that", "stop stop", "cancel", "cancel that", "never mind", "nevermind",
        "wait", "hold on", "be quiet", "quiet", "shut up", "that's enough", "enough",
    )

    /** True when [transcript] starts with Swoop's name, e.g. "hey swoop, ..." */
    fun startsWithWakeWord(transcript: String): Boolean = leadingWakeWordPattern.containsMatchIn(transcript)

    /** [transcript] without a leading "hey swoop". */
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
}
