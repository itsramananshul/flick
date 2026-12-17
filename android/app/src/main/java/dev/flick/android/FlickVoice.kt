package dev.flick.android

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.util.Log
import java.util.Locale

/**
 * Speaks Flick's replies with the phone's built-in text-to-speech engine.
 * Every reply's finish callback runs exactly once, on the main thread, even
 * when the engine fails or the reply is cut off.
 */
class FlickVoice(context: Context) {

    private enum class EngineState { Starting, Ready, Failed }

    private val mainThreadHandler = Handler(Looper.getMainLooper())
    private var engineState = EngineState.Starting
    private var replyWaitingForEngine: Pair<String, () -> Unit>? = null
    private var onCurrentReplyFinished: (() -> Unit)? = null
    private var currentReplyUtteranceId: String? = null
    private var utteranceCounter = 0

    private val textToSpeech: TextToSpeech = TextToSpeech(context.applicationContext) { initializationStatus ->
        if (initializationStatus == TextToSpeech.SUCCESS) {
            engineState = EngineState.Ready
            textToSpeech.language = Locale.getDefault()
        } else {
            engineState = EngineState.Failed
            Log.w(LOG_TAG, "Text-to-speech engine failed to start ($initializationStatus)")
        }
        replyWaitingForEngine?.let { (waitingReplyText, waitingOnFinished) ->
            replyWaitingForEngine = null
            speak(waitingReplyText, waitingOnFinished)
        }
    }

    init {
        textToSpeech.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
            override fun onStart(utteranceId: String?) = Unit
            override fun onDone(utteranceId: String?) = finishReplyOnMainThread(utteranceId)
            @Deprecated("Abstract in UtteranceProgressListener; the two-argument onError is the one Android calls now.")
            override fun onError(utteranceId: String?) = finishReplyOnMainThread(utteranceId)
            override fun onError(utteranceId: String?, errorCode: Int) = finishReplyOnMainThread(utteranceId)
            override fun onStop(utteranceId: String?, interrupted: Boolean) = finishReplyOnMainThread(utteranceId)
        })
    }

    /**
     * Speaks [replyText], replacing anything already being said. Without a
     * working engine the reply is skipped (it is still shown as a caption).
     */
    fun speak(replyText: String, onFinished: () -> Unit) {
        when (engineState) {
            EngineState.Starting -> {
                replyWaitingForEngine?.second?.invoke()
                replyWaitingForEngine = replyText to onFinished
            }
            EngineState.Failed -> mainThreadHandler.post(onFinished)
            EngineState.Ready -> {
                utteranceCounter += 1
                val replyUtteranceId = "flick-reply-$utteranceCounter"
                onCurrentReplyFinished = onFinished
                currentReplyUtteranceId = replyUtteranceId
                val speakResult = textToSpeech.speak(replyText, TextToSpeech.QUEUE_FLUSH, null, replyUtteranceId)
                if (speakResult != TextToSpeech.SUCCESS) finishReplyOnMainThread(replyUtteranceId)
            }
        }
    }

    fun stopSpeaking() {
        val waitingReplyCallback = replyWaitingForEngine?.second
        replyWaitingForEngine = null
        // Clear first so the engine's own onStop event for this reply is ignored.
        val stoppedReplyCallback = onCurrentReplyFinished
        onCurrentReplyFinished = null
        currentReplyUtteranceId = null
        textToSpeech.stop()
        waitingReplyCallback?.invoke()
        stoppedReplyCallback?.invoke()
    }

    fun shutdown() {
        replyWaitingForEngine = null
        onCurrentReplyFinished = null
        textToSpeech.stop()
        textToSpeech.shutdown()
    }

    /**
     * Ignores events for older replies: QUEUE_FLUSH fires onStop for the reply
     * being cut off, and that must not end the reply that replaced it.
     */
    private fun finishReplyOnMainThread(finishedUtteranceId: String?) {
        mainThreadHandler.post {
            if (finishedUtteranceId == null || finishedUtteranceId != currentReplyUtteranceId) return@post
            val finishedCallback = onCurrentReplyFinished ?: return@post
            onCurrentReplyFinished = null
            currentReplyUtteranceId = null
            finishedCallback()
        }
    }

    private companion object {
        const val LOG_TAG = "FlickVoice"
    }
}
