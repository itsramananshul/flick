package dev.flick.android

/**
 * Always listening: keeps a sentence said with natural pauses as one
 * instruction. Recognizers end a segment at the first short pause, so "open
 * calculator and type 8 + 7 +" … "6 + 4 + 3 +" … "2 + one" arrives in pieces.
 * Each finished piece is held until the user has been quiet for
 * [baseSilenceMs] after their last words, or [continuingSilenceMs] while the
 * words so far end on an operator, "and", "then", a comma or a number. Words
 * heard before then join the same sentence, so a later piece never replaces
 * an earlier one. Stop words are never held, and a stop drops the held words.
 *
 * Time is supplied by the caller (uptime milliseconds), so tests can drive
 * it with a fake recognizer. [isStop] and [isEcho] see one finished piece.
 */
internal class SpokenSentence(
    private val isStop: (String) -> Boolean = HeardSpeech::isStopRequest,
    private val isEcho: (String) -> Boolean = { false },
    private val baseSilenceMs: Long = 1_200,
    private val continuingSilenceMs: Long = 1_800,
    /** However the pieces keep coming, what is held is acted on after this. */
    private val maxSentenceMs: Long = 30_000,
    /** Words that stop changing mid-piece this long: the recognizer stalled. */
    private val stalledMs: Long = 5_000,
) {
    private val parts = mutableListOf<String>()
    private var startedAt = 0L
    private var lastWordsAt = 0L
    /** The newest partial of a piece still being heard ("" between pieces). */
    private var hearing = ""

    val isHolding: Boolean get() = parts.isNotEmpty()

    /** The words so far of the piece being heard. Returns the whole sentence so far, for the caption. */
    fun partial(words: String, now: Long): String {
        val heard = words.trim()
        if (heard.isEmpty()) return joined(parts)
        if (parts.isEmpty() && hearing.isEmpty()) startedAt = now
        if (heard != hearing) {
            hearing = heard
            lastWordsAt = now
        }
        return joined(parts + heard)
    }

    /** A piece is finished. Returns the text to act on now, or null while the sentence may go on. */
    fun final(words: String, now: Long): String? {
        val heard = words.trim()
        val hadPartial = hearing.isNotEmpty()
        hearing = ""
        if (heard.isNotEmpty() && isStop(heard)) {
            clear()
            return heard
        }
        // Nothing, or Flick's own voice: passed on alone (VoiceTurns ignores
        // it), never joined to what the user is saying.
        if (heard.isEmpty() || isEcho(heard)) return if (parts.isEmpty()) heard else null
        if (parts.isEmpty() && !hadPartial) startedAt = now
        if (!hadPartial) lastWordsAt = now
        parts += heard
        return null
    }

    /** When to call [due] next; null when nothing is held. */
    fun nextCheckAt(): Long? {
        if (parts.isEmpty()) return null
        val cap = startedAt + maxSentenceMs
        if (hearing.isNotEmpty()) return minOf(cap, lastWordsAt + stalledMs)
        val quiet = if (goesOn(joined(parts))) continuingSilenceMs else baseSilenceMs
        return minOf(cap, lastWordsAt + quiet)
    }

    /** The whole sentence once the user is done; null while it may go on. */
    fun due(now: Long): String? {
        val at = nextCheckAt() ?: return null
        return if (now >= at) take() else null
    }

    /** What is held, now (the user took over with hold to talk). */
    fun take(): String {
        val sentence = joined(parts)
        clear()
        return sentence
    }

    fun clear() {
        parts.clear()
        hearing = ""
    }

    companion object {
        private val numberWords = listOf(
            "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
            "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
            "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
            "hundred", "thousand", "million", "billion", "point",
        )
        private val goesOnPattern = Regex(
            """(?:[+\-−–×*/÷,]|\d|\b(?:plus|minus|times|multiplied by|divided by|and|then|""" +
                numberWords.joinToString("|") + """))$""",
            RegexOption.IGNORE_CASE,
        )

        /** True when [words] end on an operator, "and", "then", a comma or a number: the user is mid-sentence. */
        fun goesOn(words: String): Boolean {
            val trimmed = words.trim().trimEnd('.', '!', '?', '…', ' ')
            return trimmed.isNotEmpty() && goesOnPattern.containsMatchIn(trimmed)
        }

        private fun joined(pieces: List<String>) = pieces.filter { it.isNotBlank() }.joinToString(" ")
    }
}
