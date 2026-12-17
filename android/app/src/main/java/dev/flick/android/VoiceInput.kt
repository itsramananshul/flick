package dev.flick.android

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.util.Log
import java.util.Locale
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Flick's ears. It listens
 * in one of two ways:
 *
 * - Always listening: while Flick is on, every sentence the user finishes is
 *   handed to [onUtteranceHeard], so they can talk to Flick without touching it.
 *   A sentence said with pauses is one sentence ([SpokenSentence]).
 * - Hold to talk: while the bubble is held, everything said is collected and
 *   returned when the bubble is let go.
 *
 * Holding the bubble takes over from always-listening, which picks up again
 * afterwards. English hands-free speech uses one local capture session.
 * Android's recognizer (other locales, fallback and holds) restarts after
 * each pause. Public methods and callbacks run on the main thread.
 */
class VoiceInput(
    private val context: Context,
    private val scope: CoroutineScope,
    private val onSpeechStarted: (echoCancelled: Boolean) -> Unit,
    private val onUnavailable: () -> Unit,
    /** 0..1 microphone loudness for the bubble's waveform. */
    private val onMicrophoneLevelChanged: (Float) -> Unit,
    /** While always listening: the words heard so far in the current sentence. */
    private val onPartialTranscript: (String) -> Unit,
    /** While always listening: one finished sentence. */
    private val onUtteranceHeard: (String) -> Unit,
    /** A finished piece that is a stop: acted on at once, never held for the rest of a sentence. */
    stopsNow: (String) -> Boolean = HeardSpeech::isStopRequest,
    /** A finished piece that is Flick's own voice: not joined to what the user says. */
    isEcho: (String) -> Boolean = { false },
) {
    private enum class ListeningMode { Off, AlwaysListening, HoldToTalk }

    private var speechRecognizer: SpeechRecognizer? = null
    private var usesOnDeviceRecognizer = false
    /** Ask for on-phone recognition while the phone has the language for it. */
    private var prefersOfflineRecognition = true
    private var listeningMode = ListeningMode.Off
    private val restartHandler = Handler(Looper.getMainLooper())
    private var consecutiveRecognizerFailures = 0

    private var isAlwaysListeningEnabled = false
    private var localCapture: Job? = null
    private var localUnavailable = false
    private val useLocalCapture: Boolean
        get() = !localUnavailable && Locale.getDefault().language == Locale.ENGLISH.language

    val canAlwaysListen: Boolean
        get() = useLocalCapture || isSpeechRecognitionAvailable

    /** Always listening: the pieces of a sentence said with pauses, until the user is done. */
    private val sentence = SpokenSentence(isStop = stopsNow, isEcho = isEcho)
    private val sentenceTimer = Handler(Looper.getMainLooper())
    private val releaseSentence = Runnable {
        sentence.due(SystemClock.uptimeMillis())?.let(onUtteranceHeard)
        checkSentenceLater()
    }

    private val finishedHoldToTalkSegments = mutableListOf<String>()
    private var newestPartialTranscript = ""
    private var waitingForHoldToTalkResult: CompletableDeferred<Unit>? = null

    val isSpeechRecognitionAvailable: Boolean
        get() = SpeechRecognizer.isRecognitionAvailable(context)

    fun setAlwaysListening(enabled: Boolean) {
        isAlwaysListeningEnabled = enabled
        if (waitingForHoldToTalkResult == null) startOrStopAlwaysListening()
    }

    fun startHoldToTalk() {
        // Words said just before the hold begin the same request.
        val held = sentence.take()
        stopRecognizer()
        finishedHoldToTalkSegments.clear()
        if (held.isNotBlank()) finishedHoldToTalkSegments += held
        newestPartialTranscript = ""
        listeningMode = ListeningMode.HoldToTalk
        startRecognizerSegment()
    }

    /** Call when the user lets go of the bubble. Returns everything they said (may be empty). */
    suspend fun finishHoldToTalk(): String {
        if (listeningMode != ListeningMode.HoldToTalk) return ""
        val holdToTalkResult = CompletableDeferred<Unit>()
        waitingForHoldToTalkResult = holdToTalkResult
        // Ends the current segment; the recognizer then delivers its final result.
        listeningMode = ListeningMode.Off
        restartHandler.removeCallbacksAndMessages(null)
        speechRecognizer?.stopListening()
        try {
            // Recognizers normally answer within a second of stopListening; don't hang forever if one doesn't.
            withTimeoutOrNull(4_000) { holdToTalkResult.await() }
            return (finishedHoldToTalkSegments + newestPartialTranscript)
                .filter { it.isNotBlank() }
                .joinToString(" ")
                .trim()
        } finally {
            // Also runs when the wait is cancelled (the user tapped stop), so listening always comes back.
            waitingForHoldToTalkResult = null
            newestPartialTranscript = ""
            stopRecognizer()
            startOrStopAlwaysListening()
        }
    }

    fun cancelHoldToTalk() {
        if (listeningMode != ListeningMode.HoldToTalk) return
        stopRecognizer()
        waitingForHoldToTalkResult?.complete(Unit)
        startOrStopAlwaysListening()
    }

    fun destroy() {
        isAlwaysListeningEnabled = false
        stopRecognizer()
        waitingForHoldToTalkResult?.complete(Unit)
    }

    private fun startOrStopAlwaysListening() {
        when {
            isAlwaysListeningEnabled && listeningMode == ListeningMode.Off -> {
                listeningMode = ListeningMode.AlwaysListening
                if (useLocalCapture) startLocalCapture() else startRecognizerSegment()
            }

            !isAlwaysListeningEnabled && listeningMode == ListeningMode.AlwaysListening -> stopRecognizer()
        }
    }

    private fun startLocalCapture() {
        localCapture = scope.launch {
            // Child callbacks are cancelled with the recording when switching
            // modes or stopping the service, even if already queued on main.
            val capture = ContinuousSpeech(
                context,
                onOnset = { hasAec -> launch { onSpeechStarted(hasAec) } },
                onPartial = { words -> launch { heardPartial(words) } },
                onFinal = { words -> launch { heardFinal(words) } },
            )
            try {
                withContext(Dispatchers.IO) { capture.run() }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (failure: LinkageError) {
                if (isActive) fallBackToPlatform()
            } catch (failure: Exception) {
                if (isActive) fallBackToPlatform()
            }
        }
    }

    private fun fallBackToPlatform() {
        Log.w(LOG_TAG, "Local recognition unavailable")
        localUnavailable = true
        if (isSpeechRecognitionAvailable) {
            startRecognizerSegment()
        } else {
            listeningMode = ListeningMode.Off
            onUnavailable()
        }
    }

    private fun heardPartial(words: String) {
        onPartialTranscript(sentence.partial(words, SystemClock.uptimeMillis()))
        checkSentenceLater()
    }

    private fun heardFinal(words: String) {
        // A stop (or nothing to hold) comes back at once; a piece of a sentence waits.
        val actOnNow = sentence.final(words, SystemClock.uptimeMillis())
        checkSentenceLater()
        if (actOnNow != null) onUtteranceHeard(actOnNow)
    }

    private fun checkSentenceLater() {
        sentenceTimer.removeCallbacks(releaseSentence)
        sentence.nextCheckAt()?.let { sentenceTimer.postAtTime(releaseSentence, it) }
    }

    private fun stopRecognizer() {
        sentence.clear()
        sentenceTimer.removeCallbacks(releaseSentence)
        restartHandler.removeCallbacksAndMessages(null)
        listeningMode = ListeningMode.Off
        localCapture?.cancel()
        localCapture = null
        speechRecognizer?.cancel()
        speechRecognizer?.destroy()
        speechRecognizer = null
        onMicrophoneLevelChanged(0f)
    }

    private fun startRecognizerSegment() {
        newestPartialTranscript = ""
        val recognizerIntent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            .putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, prefersOfflineRecognition)
            .putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, context.packageName)
        recognizer().startListening(recognizerIntent)
    }

    /**
     * Prefers the phone's on-device recognizer: nothing leaves the phone and it
     * doesn't chime every time listening restarts. Falls back to the default
     * recognizer when there is none, or when its language pack is missing.
     */
    private fun recognizer(): SpeechRecognizer = speechRecognizer ?: run {
        val onDeviceRecognizer = if (
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && SpeechRecognizer.isOnDeviceRecognitionAvailable(context)
        ) {
            SpeechRecognizer.createOnDeviceSpeechRecognizer(context)
        } else {
            null
        }
        usesOnDeviceRecognizer = onDeviceRecognizer != null
        val createdRecognizer = onDeviceRecognizer ?: SpeechRecognizer.createSpeechRecognizer(context)
        createdRecognizer.setRecognitionListener(listenerFor(createdRecognizer))
        speechRecognizer = createdRecognizer
        createdRecognizer
    }

    private fun switchToDefaultRecognizer() {
        speechRecognizer?.destroy()
        speechRecognizer = SpeechRecognizer.createSpeechRecognizer(context).apply {
            setRecognitionListener(listenerFor(this))
        }
        usesOnDeviceRecognizer = false
    }

    private fun handleSegmentFinished(segmentTranscript: String?) {
        val bestSegmentTranscript = segmentTranscript?.takeIf { it.isNotBlank() } ?: newestPartialTranscript
        newestPartialTranscript = ""
        when (listeningMode) {
            ListeningMode.HoldToTalk -> {
                if (bestSegmentTranscript.isNotBlank()) finishedHoldToTalkSegments += bestSegmentTranscript
                // The recognizer stopped after a pause, but the user is still holding the bubble.
                startRecognizerSegment()
            }

            ListeningMode.AlwaysListening -> {
                startRecognizerSegment()
                heardFinal(bestSegmentTranscript)
            }

            ListeningMode.Off -> {
                // The bubble was let go: this is the last bit of hold-to-talk speech.
                if (bestSegmentTranscript.isNotBlank()) finishedHoldToTalkSegments += bestSegmentTranscript
                waitingForHoldToTalkResult?.complete(Unit)
            }
        }
    }

    private fun handleRecognizerError(errorCode: Int) {
        when (errorCode) {
            // Silence: not a failure, listen again straight away.
            SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> {
                consecutiveRecognizerFailures = 0
                handleSegmentFinished(null)
            }

            SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> {
                Log.w(LOG_TAG, "Microphone permission is missing; listening stops")
                isAlwaysListeningEnabled = false
                stopRecognizer()
                waitingForHoldToTalkResult?.complete(Unit)
            }

            // The phone has no offline language pack: fall back step by step instead of failing forever.
            SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED, SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE -> when {
                usesOnDeviceRecognizer -> {
                    Log.i(LOG_TAG, "On-device recognizer has no language pack; using the default recognizer")
                    switchToDefaultRecognizer()
                    restartAfter(0)
                }

                prefersOfflineRecognition -> {
                    Log.i(LOG_TAG, "No offline speech model for this language; allowing online recognition")
                    prefersOfflineRecognition = false
                    restartAfter(0)
                }

                else -> retryAfterFailure(errorCode)
            }

            else -> retryAfterFailure(errorCode)
        }
    }

    /** Busy, network and audio errors: try again, waiting longer each time so a broken recognizer isn't hammered. */
    private fun retryAfterFailure(errorCode: Int) {
        Log.d(LOG_TAG, "Recognizer error $errorCode")
        if (listeningMode == ListeningMode.Off) {
            waitingForHoldToTalkResult?.complete(Unit)
            return
        }
        consecutiveRecognizerFailures += 1
        val backoffMillis = (250L shl consecutiveRecognizerFailures.coerceAtMost(5)).coerceAtMost(8_000L)
        restartAfter(backoffMillis)
    }

    private fun restartAfter(delayMillis: Long) {
        restartHandler.removeCallbacksAndMessages(null)
        restartHandler.postDelayed({
            if (listeningMode != ListeningMode.Off) startRecognizerSegment()
        }, delayMillis)
    }

    private fun listenerFor(owner: SpeechRecognizer) = object : RecognitionListener {
        override fun onResults(results: Bundle?) {
            if (speechRecognizer !== owner) return
            consecutiveRecognizerFailures = 0
            handleSegmentFinished(results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull())
        }

        override fun onPartialResults(partialResults: Bundle?) {
            if (speechRecognizer !== owner) return
            val partialTranscript = partialResults
                ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                ?.firstOrNull()
                ?.takeIf { it.isNotBlank() }
                ?: return
            newestPartialTranscript = partialTranscript
            if (listeningMode == ListeningMode.AlwaysListening) heardPartial(partialTranscript)
        }

        override fun onError(errorCode: Int) {
            if (speechRecognizer === owner) handleRecognizerError(errorCode)
        }

        override fun onRmsChanged(rmsDecibels: Float) {
            if (speechRecognizer !== owner) return
            // Recognizers report roughly -2..10 dB; map that onto 0..1.
            onMicrophoneLevelChanged(((rmsDecibels + 2f) / 12f).coerceIn(0f, 1f))
        }

        override fun onReadyForSpeech(params: Bundle?) = Unit
        override fun onBeginningOfSpeech() {
            if (speechRecognizer === owner && listeningMode == ListeningMode.AlwaysListening) onSpeechStarted(false)
        }
        override fun onBufferReceived(buffer: ByteArray?) = Unit
        override fun onEndOfSpeech() = Unit
        override fun onEvent(eventType: Int, params: Bundle?) = Unit
    }

    private companion object {
        const val LOG_TAG = "FlickVoiceInput"
    }
}
