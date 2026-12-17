package dev.flick.android

/** Main-thread turn decisions. Time is supplied by the caller so echo tails are deterministic. */
internal class VoiceTurns {
    sealed interface Action {
        data object Ignore : Action
        data object CutSpeech : Action
        data class Listening(val words: String, val interruptStep: Boolean) : Action
        data object Stop : Action
        data object Acknowledge : Action
        data class Start(val request: String) : Action
        data class Steer(val request: String) : Action
    }

    private var reply: String? = null
    private var speaking = false
    private var echoUntil = 0L
    private var interruptedStep = false
    private var waitUntil = 0L

    fun speaking(text: String) {
        reply = text
        speaking = true
    }

    fun finishedSpeaking(now: Long) {
        speaking = false
        echoUntil = now + 1_500
    }

    /** Only trust acoustic onset with echo cancellation. Otherwise wait for distinct words. */
    fun onset(echoCancelled: Boolean, now: Long): Action {
        // Give recognition a chance to catch up before the next action. A
        // bump or cough alone must never abandon a task or dismiss a prompt.
        waitUntil = now + 1_000
        return if (speaking && echoCancelled) Action.CutSpeech else Action.Ignore
    }

    fun actionDelay(now: Long): Long = (waitUntil - now).coerceAtLeast(0)

    /** What Flick is saying, or just said: its echo can still arrive. */
    private fun replyAt(now: Long): String? = if (!speaking && now >= echoUntil) null else reply

    /** A finished piece that must not wait for the rest of a sentence: a stop, also one said over Flick. */
    fun stopsNow(text: String, now: Long): Boolean =
        HeardSpeech.isStopRequest(text) || HeardSpeech.endsWithStopAfterEcho(text, replyAt(now))

    /** A finished piece that is most likely Flick's own voice: never joined to the user's sentence. */
    fun isEcho(text: String, now: Long): Boolean =
        !HeardSpeech.isStopRequest(text) && HeardSpeech.isLikelyEchoOf(text, replyAt(now))

    fun resetInput() {
        waitUntil = 0
        interruptedStep = false
    }

    fun heard(
        text: String,
        final: Boolean,
        taskActive: Boolean,
        now: Long,
        pushToTalk: Boolean = false,
    ): Action {
        val first = !interruptedStep
        if (final) resetInput()
        if (text.isBlank()) return Action.Ignore
        // Local controls take precedence even if the reply mentioned the word "stop".
        if (!speaking && now >= echoUntil) reply = null
        val stop = HeardSpeech.isStopRequest(text)
        if (final && (stop || !pushToTalk && HeardSpeech.endsWithStopAfterEcho(text, reply))) return Action.Stop
        if (!pushToTalk && !stop && HeardSpeech.isLikelyEchoOf(text, reply)) return Action.Ignore

        val request = HeardSpeech.withoutWakeWord(text)
        if (!final) {
            // A partial "stop" can still become "stop the timer". Halt the
            // in-flight step once, but retain the goal until the final words.
            val interrupt = first && taskActive && request.isNotBlank()
            if (interrupt) interruptedStep = true
            return Action.Listening(request, interrupt)
        }
        return when {
            request.isBlank() -> Action.Acknowledge
            taskActive -> Action.Steer(request)
            else -> Action.Start(request)
        }
    }
}

/** Sustained onset on 20 ms echo-cancelled PCM frames. Reject clicks and adapt to room noise. */
internal class SpeechOnset {
    private var noise = 80.0
    private var loud = 0
    private var quiet = 0
    private var armed = true

    fun feed(rms: Double): Boolean {
        if (rms < maxOf(300.0, noise * 3)) {
            noise += (rms - noise) * 0.05
            loud = 0
            if (++quiet >= 8) armed = true
        } else {
            quiet = 0
            if (++loud >= 3 && armed) {
                armed = false
                return true
            }
        }
        return false
    }
}
