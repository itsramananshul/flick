package dev.swoop.android

import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.util.Log
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Swoop's ears, on top of Android's built-in speech recognizer. It listens
 * in one of two ways:
 *
 * - Always listening: while Swoop is on, every sentence the user finishes is
 *   handed to [onUtteranceHeard], so they can talk to Swoop without touching it.
 * - Hold to talk: while the bubble is held, everything said is collected and
 *   returned when the bubble is let go.
 *
 * Holding the bubble takes over from always-listening, which picks up again
 * afterwards. Android's recognizer stops by itself after each pause, so
 * listening is restarted segment after segment. Main thread only.
 */
class VoiceInput(
    private val context: Context,
    /** 0..1 microphone loudness for the bubble's waveform. */
    private val onMicrophoneLevelChanged: (Float) -> Unit,
    /** While always listening: the words heard so far in the current sentence. */
    private val onPartialTranscript: (String) -> Unit,
    /** While always listening: one finished sentence. */
    private val onUtteranceHeard: (String) -> Unit,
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
    /** Swoop is talking: listening pauses so it doesn't hear itself. */
    private var isPausedWhileSwoopSpeaks = false

    private val finishedHoldToTalkSegments = mutableListOf<String>()
    private var newestPartialTranscript = ""
    private var waitingForHoldToTalkResult: CompletableDeferred<Unit>? = null

    val isSpeechRecognitionAvailable: Boolean
        get() = SpeechRecognizer.isRecognitionAvailable(context)

    fun setAlwaysListening(enabled: Boolean) {
        isAlwaysListeningEnabled = enabled
        if (listeningMode != ListeningMode.HoldToTalk) startOrStopAlwaysListening()
    }

    fun pauseWhileSwoopSpeaks() {
        isPausedWhileSwoopSpeaks = true
        if (listeningMode == ListeningMode.AlwaysListening) startOrStopAlwaysListening()
    }

    fun resumeAfterSwoopSpoke() {
        isPausedWhileSwoopSpeaks = false
        if (listeningMode != ListeningMode.HoldToTalk) startOrStopAlwaysListening()
    }

    fun startHoldToTalk() {
        stopRecognizer()
        finishedHoldToTalkSegments.clear()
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
            onMicrophoneLevelChanged(0f)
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
        speechRecognizer?.destroy()
        speechRecognizer = null
    }

    private fun startOrStopAlwaysListening() {
        val shouldListen = isAlwaysListeningEnabled && !isPausedWhileSwoopSpeaks
        when {
            shouldListen && listeningMode == ListeningMode.Off -> {
                listeningMode = ListeningMode.AlwaysListening
                startRecognizerSegment()
            }

            !shouldListen && listeningMode == ListeningMode.AlwaysListening -> stopRecognizer()
        }
    }

    private fun stopRecognizer() {
        restartHandler.removeCallbacksAndMessages(null)
        listeningMode = ListeningMode.Off
        speechRecognizer?.cancel()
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
        createdRecognizer.setRecognitionListener(recognitionListener)
        speechRecognizer = createdRecognizer
        createdRecognizer
    }

    private fun switchToDefaultRecognizer() {
        speechRecognizer?.destroy()
        speechRecognizer = SpeechRecognizer.createSpeechRecognizer(context).apply {
            setRecognitionListener(recognitionListener)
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
                if (bestSegmentTranscript.isNotBlank()) onUtteranceHeard(bestSegmentTranscript)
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

    private val recognitionListener = object : RecognitionListener {
        override fun onResults(results: Bundle?) {
            consecutiveRecognizerFailures = 0
            handleSegmentFinished(results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull())
        }

        override fun onPartialResults(partialResults: Bundle?) {
            val partialTranscript = partialResults
                ?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)
                ?.firstOrNull()
                ?.takeIf { it.isNotBlank() }
                ?: return
            newestPartialTranscript = partialTranscript
            if (listeningMode == ListeningMode.AlwaysListening) onPartialTranscript(partialTranscript)
        }

        override fun onError(errorCode: Int) = handleRecognizerError(errorCode)

        override fun onRmsChanged(rmsDecibels: Float) {
            // Recognizers report roughly -2..10 dB; map that onto 0..1.
            onMicrophoneLevelChanged(((rmsDecibels + 2f) / 12f).coerceIn(0f, 1f))
        }

        override fun onReadyForSpeech(params: Bundle?) = Unit
        override fun onBeginningOfSpeech() = Unit
        override fun onBufferReceived(buffer: ByteArray?) = Unit
        override fun onEndOfSpeech() = Unit
        override fun onEvent(eventType: Int, params: Bundle?) = Unit
    }

    private companion object {
        const val LOG_TAG = "SwoopVoiceInput"
    }
}
