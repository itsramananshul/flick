package dev.flick.android

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.accessibilityservice.GestureDescription
import android.content.Context
import android.content.Intent
import android.graphics.Path
import android.graphics.PointF
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.text.InputType
import android.view.KeyEvent
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlin.coroutines.resume

/**
 * Flick's hands. When the user switches on "tap for you", Android lets this
 * service tap, swipe and type into other apps, which is how Flick does a task
 * itself instead of only pointing at it. Nothing happens here on its own: it
 * only acts when [FlickOverlayService] runs an action the AI asked for.
 *
 * Called from the main thread; node lookups that block move to an IO thread.
 */
class FlickAccessibilityService : AccessibilityService() {

    override fun onServiceConnected() {
        super.onServiceConnected()
        connectedService = this
    }

    override fun onUnbind(intent: Intent?): Boolean {
        connectedService = null
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        connectedService = null
        super.onDestroy()
    }

    // Flick looks at the screen through its screenshot, not through accessibility events.
    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() = Unit

    /** Taps [screenPoint]. Returns false if Android cancelled the gesture. */
    suspend fun tap(screenPoint: PointF): Boolean {
        val tapPath = Path().apply { moveTo(screenPoint.x, screenPoint.y) }
        return dispatchGestureAndWait(tapPath, TAP_DURATION_MILLIS)
    }

    /** Swipes so the page moves to show more in [direction]: "down" drags the finger up. */
    suspend fun scroll(direction: ScrollDirection): Boolean {
        val screenBounds = getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        val centerX = screenBounds.exactCenterX()
        val centerY = screenBounds.exactCenterY()
        val verticalReach = screenBounds.height() * 0.25f
        val horizontalReach = screenBounds.width() * 0.3f
        val (startPoint, endPoint) = when (direction) {
            ScrollDirection.Down -> PointF(centerX, centerY + verticalReach) to PointF(centerX, centerY - verticalReach)
            ScrollDirection.Up -> PointF(centerX, centerY - verticalReach) to PointF(centerX, centerY + verticalReach)
            ScrollDirection.Right -> PointF(centerX + horizontalReach, centerY) to PointF(centerX - horizontalReach, centerY)
            ScrollDirection.Left -> PointF(centerX - horizontalReach, centerY) to PointF(centerX + horizontalReach, centerY)
        }
        val swipePath = Path().apply {
            moveTo(startPoint.x, startPoint.y)
            lineTo(endPoint.x, endPoint.y)
        }
        return dispatchGestureAndWait(swipePath, SWIPE_DURATION_MILLIS)
    }

    enum class TypingResult { Typed, NoTextField, PasswordField }

    /**
     * Types [text] into the text field that has focus (the caller taps the
     * field first), replacing what was there, and optionally presses the
     * keyboard's enter/search key. Password fields are refused: those are
     * always the user's to type.
     *
     * Tapping a field often opens a new screen with the real field on it (a
     * search box does), so this keeps trying until a field takes the text.
     */
    suspend fun typeIntoFocusedField(text: String, pressEnter: Boolean): TypingResult {
        val giveUpAtUptimeMillis = SystemClock.uptimeMillis() + TYPING_WAIT_MILLIS
        while (SystemClock.uptimeMillis() < giveUpAtUptimeMillis) {
            val typingResult = typeThroughKeyboardConnection(text, pressEnter)
                // Node calls are blocking round trips into the other app, slow while it's busy.
                ?: withContext(Dispatchers.IO) { typeIntoFocusedNode(text, pressEnter) }
            if (typingResult != null) return typingResult
            delay(FOCUS_POLL_MILLIS)
        }
        return TypingResult.NoTextField
    }

    /**
     * Types the way a keyboard does, into whichever field the keyboard is
     * attached to (Android 13 and up). This works in apps whose fields
     * refuse [typeIntoFocusedNode], like YouTube's search box. Null when no
     * field is attached yet.
     */
    private fun typeThroughKeyboardConnection(text: String, pressEnter: Boolean): TypingResult? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return null
        val keyboard = inputMethod ?: return null
        if (!keyboard.currentInputStarted) return null
        val keyboardConnection = keyboard.currentInputConnection ?: return null
        val editorInfo = keyboard.currentInputEditorInfo
        if (editorInfo?.isPasswordField() == true) return TypingResult.PasswordField

        keyboardConnection.performContextMenuAction(android.R.id.selectAll)
        keyboardConnection.commitText(text, 1, null)
        if (pressEnter) {
            val editorAction = (editorInfo?.imeOptions ?: 0) and EditorInfo.IME_MASK_ACTION
            if (editorAction > EditorInfo.IME_ACTION_NONE) {
                keyboardConnection.performEditorAction(editorAction)
            } else {
                keyboardConnection.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER))
                keyboardConnection.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER))
            }
        }
        return TypingResult.Typed
    }

    /** Sets the focused field's text through accessibility. Blocking; call off the main thread. Null when it didn't take. */
    private fun typeIntoFocusedNode(text: String, pressEnter: Boolean): TypingResult? {
        val focusedTextField = findFocusedTextField() ?: return null
        if (focusedTextField.isPassword) return TypingResult.PasswordField
        val setTextArguments = Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
        }
        if (!focusedTextField.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, setTextArguments)) return null
        if (pressEnter) focusedTextField.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
        return TypingResult.Typed
    }

    private fun EditorInfo.isPasswordField(): Boolean {
        val variation = inputType and InputType.TYPE_MASK_VARIATION
        return when (inputType and InputType.TYPE_MASK_CLASS) {
            InputType.TYPE_CLASS_TEXT -> variation == InputType.TYPE_TEXT_VARIATION_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD ||
                variation == InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD
            InputType.TYPE_CLASS_NUMBER -> variation == InputType.TYPE_NUMBER_VARIATION_PASSWORD
            else -> false
        }
    }

    fun goBack(): Boolean = performGlobalAction(GLOBAL_ACTION_BACK)

    fun goHome(): Boolean = performGlobalAction(GLOBAL_ACTION_HOME)

    private fun findFocusedTextField(): AccessibilityNodeInfo? =
        windows.asSequence()
            .mapNotNull { window -> window.root?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) }
            .firstOrNull { focusedNode -> focusedNode.isEditable }

    private suspend fun dispatchGestureAndWait(gesturePath: Path, durationMillis: Long): Boolean =
        suspendCancellableCoroutine { continuation ->
            val gesture = GestureDescription.Builder()
                .addStroke(GestureDescription.StrokeDescription(gesturePath, 0, durationMillis))
                .build()
            val wasDispatched = dispatchGesture(
                gesture,
                object : GestureResultCallback() {
                    override fun onCompleted(gestureDescription: GestureDescription?) {
                        if (continuation.isActive) continuation.resume(true)
                    }

                    override fun onCancelled(gestureDescription: GestureDescription?) {
                        if (continuation.isActive) continuation.resume(false)
                    }
                },
                null,
            )
            if (!wasDispatched && continuation.isActive) continuation.resume(false)
        }

    companion object {
        private const val TAP_DURATION_MILLIS = 60L
        private const val SWIPE_DURATION_MILLIS = 320L
        private const val TYPING_WAIT_MILLIS = 3_000L
        private const val FOCUS_POLL_MILLIS = 100L

        /** The running service, or null while "tap for you" is off. Main thread only. */
        var connectedService: FlickAccessibilityService? = null
            private set

        /** Whether the user has switched the service on in Android's accessibility settings. */
        fun isEnabledInSettings(context: Context): Boolean =
            context.getSystemService(AccessibilityManager::class.java)
                .getEnabledAccessibilityServiceList(AccessibilityServiceInfo.FEEDBACK_ALL_MASK)
                .any { enabledService ->
                    val serviceInfo = enabledService.resolveInfo.serviceInfo
                    serviceInfo.packageName == context.packageName &&
                        serviceInfo.name == FlickAccessibilityService::class.java.name
                }
    }
}
