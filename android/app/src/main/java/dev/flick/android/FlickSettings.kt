package dev.flick.android

import android.content.Context
import android.content.SharedPreferences
import androidx.core.content.edit

/**
 * Where Flick's AI lives. Any OpenAI-compatible chat endpoint that accepts
 * images works: a LiteLLM or OpenRouter proxy, OpenCode, Ollama, and so on.
 * Nothing has a default: until the user fills these in, Flick says so
 * instead of guessing an endpoint.
 */
data class AiEndpointSettings(
    /** For example https://proxy.example.com/v1 (the app appends /chat/completions). */
    val chatCompletionsBaseUrl: String,
    /** Sent as "Authorization: Bearer ..."; may be empty for keyless local proxies. */
    val apiKey: String,
    /** The model name the endpoint expects; it must accept images. */
    val modelName: String,
) {
    val isComplete: Boolean
        get() = chatCompletionsBaseUrl.isNotBlank() && modelName.isNotBlank()
}

/**
 * App-private SharedPreferences. They are excluded from backups in the
 * manifest's data extraction rules because they hold the API key.
 */
class FlickSettings(context: Context) {

    private val preferences = context.applicationContext
        .getSharedPreferences("flick_settings", Context.MODE_PRIVATE)

    fun loadAiEndpointSettings(): AiEndpointSettings = AiEndpointSettings(
        chatCompletionsBaseUrl = preferences.getString(KEY_BASE_URL, "").orEmpty(),
        apiKey = preferences.getString(KEY_API_KEY, "").orEmpty(),
        modelName = preferences.getString(KEY_MODEL_NAME, "").orEmpty(),
    )

    fun saveAiEndpointSettings(aiEndpointSettings: AiEndpointSettings) {
        preferences.edit {
            putString(KEY_BASE_URL, aiEndpointSettings.chatCompletionsBaseUrl.trim())
            putString(KEY_API_KEY, aiEndpointSettings.apiKey.trim())
            putString(KEY_MODEL_NAME, aiEndpointSettings.modelName.trim())
        }
    }

    /** Where the Strip sits along the top edge, 0 (left) to 1 (right); centred by default. */
    var savedStripHorizontalPositionFraction: Float
        get() = preferences.getFloat(KEY_STRIP_X_FRACTION, 0.5f)
        set(value) = preferences.edit { putFloat(KEY_STRIP_X_FRACTION, value.coerceIn(0f, 1f)) }

    /** Listen the whole time Flick is on, instead of only while the bubble is held. */
    var isAlwaysListening: Boolean
        get() = preferences.getBoolean(KEY_ALWAYS_LISTENING, true)
        set(value) = preferences.edit { putBoolean(KEY_ALWAYS_LISTENING, value) }

    /**
     * Full access: Flick never stops to ask before sending, paying, deleting
     * or signing out. Off (Auto, the default): it asks first.
     */
    var isFullAccess: Boolean
        get() = preferences.getBoolean(KEY_FULL_ACCESS, false)
        set(value) = preferences.edit { putBoolean(KEY_FULL_ACCESS, value) }

    /** Calls [onChanged] whenever [isAlwaysListening] changes. Returns a function that stops watching. */
    fun observeAlwaysListening(onChanged: (Boolean) -> Unit): () -> Unit {
        // SharedPreferences only holds a weak reference to the listener, so this closure keeps it alive.
        val preferenceListener = SharedPreferences.OnSharedPreferenceChangeListener { _, changedKey ->
            if (changedKey == KEY_ALWAYS_LISTENING) onChanged(isAlwaysListening)
        }
        preferences.registerOnSharedPreferenceChangeListener(preferenceListener)
        return { preferences.unregisterOnSharedPreferenceChangeListener(preferenceListener) }
    }

    private companion object {
        const val KEY_BASE_URL = "ai_base_url"
        const val KEY_API_KEY = "ai_api_key"
        const val KEY_MODEL_NAME = "ai_model_name"
        const val KEY_STRIP_X_FRACTION = "strip_x_fraction"
        const val KEY_ALWAYS_LISTENING = "always_listening"
        const val KEY_FULL_ACCESS = "full_access"
    }
}
