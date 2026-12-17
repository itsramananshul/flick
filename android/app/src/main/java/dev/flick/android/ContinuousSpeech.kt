package dev.flick.android

import android.annotation.SuppressLint
import android.content.Context
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import kotlin.math.sqrt
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject
import org.vosk.LibVosk
import org.vosk.LogLevel
import org.vosk.Model
import org.vosk.Recognizer
import org.vosk.android.StorageService

/**
 * One recording session across silence, utterances, playback and actions.
 * Decode locally so the echo-cancelled stream also works before Android 13,
 * when SpeechRecognizer could only open its own microphone.
 */
internal class ContinuousSpeech(
    private val context: Context,
    private val onOnset: (Boolean) -> Unit,
    private val onPartial: (String) -> Unit,
    private val onFinal: (String) -> Unit,
) {
    suspend fun run() = session.withLock {
        LibVosk.setLogLevel(LogLevel.WARNINGS)
        val path = StorageService.sync(context, "model-en-us", "flick-speech")
        currentCoroutineContext().ensureActive()
        Model(path).use { model ->
            Recognizer(model, SAMPLE_RATE.toFloat()).use { decoder ->
                currentCoroutineContext().ensureActive()
                record(decoder)
            }
        }
    }

    @SuppressLint("MissingPermission") // Foreground service checks RECORD_AUDIO before starting.
    private suspend fun record(decoder: Recognizer) {
        val minimum = AudioRecord.getMinBufferSize(
            SAMPLE_RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT,
        )
        check(minimum > 0)
        val recorder = AudioRecord(
            MediaRecorder.AudioSource.VOICE_COMMUNICATION, SAMPLE_RATE,
            AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT,
            maxOf(minimum, SAMPLE_RATE * 2),
        )
        var canceller: AcousticEchoCanceler? = null
        try {
            check(recorder.state == AudioRecord.STATE_INITIALIZED)
            // Some phones already enable AEC for VOICE_COMMUNICATION. If we
            // can't verify it, only interrupt on non-echo recognition results.
            val hasAec = runCatching {
                if (AcousticEchoCanceler.isAvailable()) {
                    canceller = AcousticEchoCanceler.create(recorder.audioSessionId)
                    canceller?.enabled = true
                }
                canceller?.enabled == true
            }.getOrDefault(false)
            recorder.startRecording()
            check(recorder.recordingState == AudioRecord.RECORDSTATE_RECORDING)
            val onset = SpeechOnset()
            val frame = ShortArray(SAMPLE_RATE / 50)
            var previous = ""
            var frames = 0
            while (true) {
                currentCoroutineContext().ensureActive()
                val count = recorder.read(frame, 0, frame.size)
                check(count > 0)
                var energy = 0.0
                for (i in 0 until count) energy += frame[i].toDouble() * frame[i]
                if (onset.feed(sqrt(energy / count))) onOnset(hasAec)
                if (decoder.acceptWaveForm(frame, count)) {
                    val words = JSONObject(decoder.result).optString("text")
                    if (words.isNotBlank() || previous.isNotBlank()) onFinal(words)
                    previous = ""
                } else if (++frames % 4 == 0) {
                    val words = JSONObject(decoder.partialResult).optString("partial")
                    if (words.isNotBlank() && words != previous) onPartial(words)
                    if (words.isNotBlank()) previous = words
                }
            }
        } finally {
            canceller?.release()
            recorder.release()
        }
    }

    companion object {
        private const val SAMPLE_RATE = 16_000
        // A quick restart must not unpack the model twice or open overlapping recorders.
        private val session = Mutex()
    }
}
