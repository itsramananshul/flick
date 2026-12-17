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
}
