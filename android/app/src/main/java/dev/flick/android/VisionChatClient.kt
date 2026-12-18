package dev.flick.android

import android.util.Base64
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.channelFlow
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import java.net.ConnectException
import java.net.HttpURLConnection
import java.net.MalformedURLException
import java.net.SocketTimeoutException
import java.net.URL
import java.net.UnknownHostException
import javax.net.ssl.SSLException

/** One finished back-and-forth, kept as text only (like the Mac app, only the newest turn carries a screenshot). */
data class ConversationExchange(val userQuestion: String, val assistantReply: String)

/** Its message is already scrubbed of the API key, so it is safe to show and log. */
class VisionChatException(message: String, val httpStatusCode: Int? = null) : IOException(message)

/** What Flick says when a step fails. What the user can fix in Settings comes first, in their words. */
internal fun friendlyErrorCaption(stepException: Exception, apiKey: String): String = when {
    // No scheme, a scheme that isn't the web's, or plain http, which release builds don't allow.
    stepException is MalformedURLException || stepException is ClassCastException ||
        stepException.message.orEmpty().contains("cleartext", ignoreCase = true) ->
        "the model's address has to start with https. check the endpoint in flick's settings."
    stepException is VisionChatException && stepException.httpStatusCode in listOf(401, 403) ->
        "your ai didn't accept the key. check it in flick's settings."
    stepException is VisionChatException ->
        "that didn't work: " + SecretRedactor.redact(stepException.message.orEmpty(), listOf(apiKey)).take(160)
    stepException is SocketTimeoutException -> "your ai took too long to answer. try again, or pick a faster model."
    stepException is UnknownHostException || stepException is ConnectException || stepException is SSLException ->
        "i couldn't reach your ai. is the phone online, and is the endpoint address right?"
    else -> "something went wrong while i was thinking. try again?"
}

/** Everything one look at the screen sends. */
class ScreenTurnRequest(
    val systemPrompt: String,
    val conversationHistory: List<ConversationExchange>,
    val capturedScreenFrame: CapturedScreenFrame,
    /** The numbered element table with its heading, or a line saying there is none. */
    val elementTableText: String,
    val userMessage: String,
)

/**
 * Sends the system prompt, recent conversation, the current screenshot, the
 * element table and the user's words to an OpenAI-compatible
 * /chat/completions endpoint, and streams the reply back as it is written,
 * so Flick can run each command line the moment it's complete.
 *
 * Endpoints differ, so two request settings are dropped for good once an
 * endpoint rejects them: `stream` (an endpoint that ignores it and answers
 * with one JSON body works too), and `reasoning_effort: none`, which asks
 * the model to skip its long thinking because speed matters more than
 * depth for "what do i tap next".
 */
class VisionChatClient {

    private var endpointRejectsReasoningEffort = false
    private var endpointRejectsStreaming = false

    /** The reply in chunks as it arrives. Stop collecting to abort the request. */
    fun streamReply(aiEndpointSettings: AiEndpointSettings, turnRequest: ScreenTurnRequest): Flow<String> = channelFlow {
        val requestBody = withContext(Dispatchers.Default) { buildRequestBody(aiEndpointSettings.modelName, turnRequest) }
        while (true) {
            if (endpointRejectsReasoningEffort) requestBody.remove("reasoning_effort") else requestBody.put("reasoning_effort", "none")
            if (endpointRejectsStreaming) requestBody.remove("stream") else requestBody.put("stream", true)
            try {
                postChatCompletion(aiEndpointSettings, requestBody) { replyChunk -> send(replyChunk) }
                return@channelFlow
            } catch (rejectedRequest: VisionChatException) {
                // Rejections come with the HTTP status, before any reply text, so retrying repeats nothing.
                when {
                    !endpointRejectsReasoningEffort && rejectedRequest.rejectsSetting("reasoning") ->
                        endpointRejectsReasoningEffort = true

                    !endpointRejectsStreaming && rejectedRequest.rejectsSetting("stream") ->
                        endpointRejectsStreaming = true

                    else -> throw rejectedRequest
                }
            }
        }
    }

    private fun VisionChatException.rejectsSetting(settingName: String): Boolean =
        httpStatusCode == 400 && message.orEmpty().contains(settingName, ignoreCase = true)

    /**
     * Cancelling a coroutine doesn't interrupt a blocking HttpURLConnection, so a
     * stopped request is aborted by closing its connection; otherwise it would keep
     * uploading and waiting for an answer nobody needs.
     */
    private suspend fun postChatCompletion(
        aiEndpointSettings: AiEndpointSettings,
        requestBody: JSONObject,
        onReplyChunk: suspend (String) -> Unit,
    ) = coroutineScope {
        val chatCompletionsUrl = URL(aiEndpointSettings.chatCompletionsBaseUrl.trimEnd('/') + "/chat/completions")
        val connection = chatCompletionsUrl.openConnection() as HttpURLConnection
        val exchange = async(Dispatchers.IO) { exchange(connection, aiEndpointSettings.apiKey, requestBody, onReplyChunk) }
        try {
            exchange.await()
        } catch (cancellation: CancellationException) {
            connection.disconnect()
            throw cancellation
        }
    }

    private suspend fun exchange(
        connection: HttpURLConnection,
        apiKey: String,
        requestBody: JSONObject,
        onReplyChunk: suspend (String) -> Unit,
    ) {
        try {
            connection.requestMethod = "POST"
            connection.connectTimeout = 15_000
            // Vision models on shared proxies can take a while on a big screenshot.
            connection.readTimeout = 90_000
            connection.doOutput = true
            connection.setRequestProperty("Content-Type", "application/json")
            connection.setRequestProperty("Accept", "text/event-stream, application/json")
            if (apiKey.isNotBlank()) connection.setRequestProperty("Authorization", "Bearer $apiKey")
            connection.outputStream.use { outputStream ->
                outputStream.write(requestBody.toString().toByteArray(Charsets.UTF_8))
            }

            val httpStatusCode = connection.responseCode
            if (httpStatusCode !in 200..299) {
                val errorText = connection.errorStream?.bufferedReader()?.use { it.readText() }.orEmpty()
                // Keep the error short: proxies sometimes echo the request back.
                throw VisionChatException(
                    SecretRedactor.redact("AI endpoint returned HTTP $httpStatusCode: ${errorText.take(300)}", listOf(apiKey)),
                    httpStatusCode = httpStatusCode,
                )
            }
            readReply(connection, apiKey, onReplyChunk)
        } catch (droppedConnection: IOException) {
            // A dropped request (the turn closed mid-reply) surfaces as "Socket closed"
            // from the blocked read: report it as the cancellation it is, not a failure.
            currentCoroutineContext().ensureActive()
            throw droppedConnection
        } finally {
            connection.disconnect()
        }
    }

    /**
     * Reads server-sent events line by line, or, from an endpoint that
     * ignored `stream`, one JSON body. The first line tells which it is.
     */
    private suspend fun readReply(connection: HttpURLConnection, apiKey: String, onReplyChunk: suspend (String) -> Unit) {
        var isEventStream: Boolean? = null
        var receivedReplyText = false
        val wholeJsonBody = StringBuilder()
        connection.inputStream.bufferedReader(Charsets.UTF_8).use { replyReader ->
            while (true) {
                val line = replyReader.readLine() ?: break
                if (isEventStream == null) {
                    if (line.isBlank()) continue
                    isEventStream = ChatStreamLines.isEventStreamLine(line)
                }
                if (isEventStream == false) {
                    wholeJsonBody.append(line).append('\n')
                    continue
                }
                when (val event = ChatStreamLines.parse(line)) {
                    is ChatStreamLines.Event.Text -> {
                        receivedReplyText = true
                        onReplyChunk(event.text)
                    }
                    ChatStreamLines.Event.Finished -> break
                    is ChatStreamLines.Event.Failed ->
                        throw VisionChatException(SecretRedactor.redact("AI endpoint failed mid-reply: ${event.message.take(300)}", listOf(apiKey)))
                    ChatStreamLines.Event.NoText -> Unit
                }
            }
        }
        if (isEventStream == false) {
            val wholeReplyText = replyTextOfWholeBody(wholeJsonBody.toString(), apiKey)
            if (wholeReplyText.isNotBlank()) {
                receivedReplyText = true
                onReplyChunk(wholeReplyText)
            }
        }
        if (!receivedReplyText) throw VisionChatException("AI endpoint sent an empty reply. Does this model accept images?")
    }

    private fun buildRequestBody(modelName: String, turnRequest: ScreenTurnRequest): JSONObject {
        val messages = JSONArray()
        messages.put(JSONObject().put("role", "system").put("content", turnRequest.systemPrompt))

        for (conversationExchange in turnRequest.conversationHistory) {
            messages.put(JSONObject().put("role", "user").put("content", conversationExchange.userQuestion))
            messages.put(JSONObject().put("role", "assistant").put("content", conversationExchange.assistantReply))
        }

        val capturedScreenFrame = turnRequest.capturedScreenFrame
        val screenshotBase64 = Base64.encodeToString(capturedScreenFrame.jpegBytes, Base64.NO_WRAP)
        val currentUserContent = JSONArray()
            .put(
                textPart(
                    CompanionPrompt.screenshotLabel(
                        capturedScreenFrame.geometry.screenshotWidth,
                        capturedScreenFrame.geometry.screenshotHeight,
                    ),
                ),
            )
            .put(
                JSONObject()
                    .put("type", "image_url")
                    .put("image_url", JSONObject().put("url", "data:image/jpeg;base64,$screenshotBase64")),
            )
            .put(textPart(turnRequest.elementTableText))
            .put(textPart(turnRequest.userMessage))
        messages.put(JSONObject().put("role", "user").put("content", currentUserContent))

        return JSONObject()
            .put("model", modelName)
            .put("messages", messages)
            // Generous enough for reasoning models that think before they answer.
            .put("max_tokens", 1500)
    }

    private fun textPart(text: String): JSONObject = JSONObject().put("type", "text").put("text", text)

    private fun replyTextOfWholeBody(responseText: String, apiKey: String): String {
        val message = try {
            JSONObject(responseText).getJSONArray("choices").getJSONObject(0).getJSONObject("message")
        } catch (jsonException: Exception) {
            throw VisionChatException(
                SecretRedactor.redact("AI endpoint sent a reply Flick couldn't read: ${responseText.take(200)}", listOf(apiKey)),
            )
        }
        return ChatStreamLines.textOf(message.opt("content"))
    }
}

/**
 * The lines of an OpenAI-style server-sent event stream:
 * `data: {"choices":[{"delta":{"content":"tap #4"}}]}` and a final `data: [DONE]`.
 * Each data line is read on its own: OpenAI-compatible endpoints never split
 * one event's JSON over several lines.
 */
object ChatStreamLines {

    sealed interface Event {
        data class Text(val text: String) : Event
        data object Finished : Event
        data class Failed(val message: String) : Event

        /** Comments, keep-alives, role-only deltas and usage reports. */
        data object NoText : Event
    }

    private val eventStreamFieldPrefixes = listOf("data:", ":", "event:", "id:", "retry:")

    fun isEventStreamLine(line: String): Boolean = eventStreamFieldPrefixes.any { line.startsWith(it) }

    fun parse(line: String): Event {
        if (!line.startsWith("data:")) return Event.NoText
        val payload = line.removePrefix("data:").trim()
        return when {
            payload.isEmpty() -> Event.NoText
            payload == "[DONE]" -> Event.Finished
            else -> eventOfJson(payload)
        }
    }

    private fun eventOfJson(payload: String): Event {
        val chunk = try {
            JSONObject(payload)
        } catch (jsonException: Exception) {
            return Event.Failed("unreadable stream chunk: ${payload.take(120)}")
        }
        chunk.optJSONObject("error")?.let { error -> return Event.Failed(error.optString("message", error.toString())) }
        val delta = chunk.optJSONArray("choices")?.optJSONObject(0)?.optJSONObject("delta") ?: return Event.NoText
        // Reasoning arrives in its own field on some endpoints; only the content is the reply.
        val text = textOf(delta.opt("content"))
        return if (text.isEmpty()) Event.NoText else Event.Text(text)
    }

    /** Most endpoints send content as a string; some send a list of text parts. */
    fun textOf(content: Any?): String = when (content) {
        is String -> content
        is JSONArray -> buildString {
            for (partIndex in 0 until content.length()) {
                append(content.optJSONObject(partIndex)?.optString("text").orEmpty())
            }
        }
        else -> ""
    }
}
