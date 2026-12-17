package dev.flick.android

/**
 * A deterministic check in front of every tap and Enter, outside the prompt,
 * like Freefall's safety gate (src/freefall/safety/gate.py): a model mistake or
 * a prompt injection on screen can't send, pay or delete without the user
 * saying so. It reads the element the action would hit from the element
 * table, so an icon button whose only name is "send_button" still counts.
 */
sealed interface SafetyVerdict {
    data object Allow : SafetyVerdict

    /** Ask the user first; [actionDescription] is shown on the confirmation card. */
    data class Confirm(val actionDescription: String) : SafetyVerdict

    /** Never do it; [reason] goes back to the model. */
    data class Refuse(val reason: String) : SafetyVerdict
}

/** What Flick knows about the text field that has focus. */
data class FocusedFieldFacts(
    val name: String?,
    val safetyText: String,
    val isPassword: Boolean,
    /** The keyboard's action key is "send" (only known on Android 13 and up). */
    val enterSends: Boolean,
)

object ActionSafetyGate {

    // Irreversible or outward-facing actions, with the forms a button or an
    // instruction uses spelled out, so a longer word that merely starts the
    // same way ("postcard", "payload", "sending" aside) never matches. Past
    // participles stay out: they name folders and states ("Sent", "Deleted").
    private val riskyWords = Regex(
        """\b(send(?:s|ing)?|resend|submit(?:s|ting)?|post(?:s|ing)?|publish(?:es|ing)?|tweet(?:s|ing)?|""" +
            """repl(?:y|ies)\s+all|forward(?:s|ing)?|delet(?:e|es|ing)|remov(?:e|es|ing)|eras(?:e|es|ing)|""" +
            """trash|discard(?:s|ing)?|wipe|factory\s+reset|uninstall(?:s|ing)?|""" +
            """pay(?:s|ing)?|payments?|buy(?:s|ing)?|purchas(?:e|es|ing)|checkout|check\s+out|""" +
            """place\s+(?:an?\s+|the\s+|your\s+)?orders?|order\s+now|donat(?:e|es|ing)|""" +
            """subscrib(?:e|es|ing)|unsubscrib(?:e|es|ing)|transfer(?:s|ring)?|""" +
            """sign(?:s|ing)?[\s-]*out|signout|log(?:s|ging)?[\s-]*out|logout)\b""",
        RegexOption.IGNORE_CASE,
    )

    // Buttons that call someone are outward-facing too, but "call" alone appears in tabs
    // and logs ("Calls", "Call history"), so only these whole names count.
    private val callButtonNames = setOf("call", "dial", "voice call", "video call", "start call", "call back")

    // Enter in one of these fields usually sends what's in it.
    private val messageFieldWords = Regex(
        """\b(messages?|repl(?:y|ies)|comments?|chat|tweet|post|e-?mail|mail|compose|caption)\b""",
        RegexOption.IGNORE_CASE,
    )

    fun isRisky(safetyText: String): Boolean {
        val normalizedText = ElementTableBuilder.cleanText(safetyText) ?: return false
        if (riskyWords.containsMatchIn(normalizedText)) return true
        return normalizedText.split(" | ").any { name -> name.lowercase() in callButtonNames }
    }

    /**
     * A tap on [target] (the element under the tap, when the table has one)
     * in a window of [layerAtPoint].
     */
    fun checkTap(
        target: ScreenElement?,
        layerAtPoint: ElementLayer?,
        passwordFieldHasFocus: Boolean,
        actionDescription: String,
    ): SafetyVerdict = when {
        layerAtPoint == ElementLayer.PermissionPrompt || target?.layer == ElementLayer.PermissionPrompt ->
            SafetyVerdict.Refuse("that's a permission prompt, and the user answers those themselves")

        layerAtPoint == ElementLayer.Keyboard && passwordFieldHasFocus ->
            SafetyVerdict.Refuse("a password field has focus, and the user types passwords themselves")

        target != null && isRisky(target.safetyText) -> SafetyVerdict.Confirm(actionDescription)
        else -> SafetyVerdict.Allow
    }

    /** Enter in a password field signs in, and in a message box it sends. */
    fun checkEnter(focusedField: FocusedFieldFacts?, actionDescription: String): SafetyVerdict = when {
        focusedField == null -> SafetyVerdict.Allow
        focusedField.isPassword || focusedField.enterSends -> SafetyVerdict.Confirm(actionDescription)
        isRisky(focusedField.safetyText) || messageFieldWords.containsMatchIn(focusedField.safetyText) ->
            SafetyVerdict.Confirm(actionDescription)

        else -> SafetyVerdict.Allow
    }
}
