package dev.flick.android

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.AccessibilityServiceInfo
import android.accessibilityservice.GestureDescription
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.graphics.Path
import android.graphics.Rect
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.text.InputType
import android.util.Log
import android.view.KeyEvent
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import android.view.inputmethod.EditorInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.withContext
import kotlin.coroutines.resume

/**
 * Flick's hands. When the user switches on "tap for you", Android lets this
 * service read what is on screen, press buttons, tap, swipe and type in other
 * apps, which is how Flick does a task itself instead of only pointing at it.
 * Nothing happens here on its own: it only acts when [FlickOverlayService]
 * runs a command the AI wrote.
 *
 * Called from the main thread. Node reads and node actions are blocking round
 * trips into the other app, slow while it's busy, so they run on an IO thread.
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

    // Flick reads the screen when it looks, not from a stream of accessibility events.
    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    override fun onInterrupt() = Unit

    // region Reading the screen

    /** One turn's element table, plus the nodes it was read from so "#N" can be acted on. */
    class ElementSnapshot(val table: ElementTable, private val nodes: List<AccessibilityNodeInfo>) {
        fun nodeOf(element: ScreenElement): AccessibilityNodeInfo = nodes[element.sourceIndex]
    }

    /**
     * Walks every window on screen (dialogs and the notification shade
     * included, Flick's own windows left out) into a numbered table in
     * [geometry]'s screenshot space. Password fields and everything inside
     * them are skipped. Keyboard keys are only listed when
     * [includeKeyboardKeys]: normally typing goes through "type".
     */
    suspend fun readScreenElements(geometry: ScreenGeometry, includeKeyboardKeys: Boolean): ElementSnapshot =
        withContext(Dispatchers.IO) {
            val rootsTopFirst = windows
                .sortedByDescending { it.layer }
                .filter { it.type != AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY }
                .mapNotNull { window ->
                    window.root?.let { root -> WindowSummary(kindOf(window), boundsOf(window), root.packageName?.toString()) to root }
                }
                .ifEmpty {
                    // Some phones list no windows; the active app's tree is still there.
                    listOfNotNull(rootInActiveWindow?.let { root -> WindowSummary(WindowKind.Application, boundsOf(root), root.packageName?.toString()) to root })
                }
                .filter { (window, _) -> window.packageName != packageName }
            val windowAreas = WindowLayering.classify(rootsTopFirst.map { (window, _) -> window })

            val walk = ElementWalk()
            rootsTopFirst.forEachIndexed { zOrder, (_, root) ->
                val windowLayer = windowAreas[zOrder].layer
                if (windowLayer == ElementLayer.Keyboard && !includeKeyboardKeys) return@forEachIndexed
                walk.visit(root, zOrder, windowLayer, depth = 0, insideUnlabelledClickable = false)
            }
            ElementSnapshot(ElementTableBuilder.build(walk.candidates, windowAreas, geometry), walk.nodes)
        }

    /** Collects candidates depth-first, in reading order. */
    private inner class ElementWalk {
        val nodes = mutableListOf<AccessibilityNodeInfo>()
        val candidates = mutableListOf<ElementCandidate>()

        fun visit(node: AccessibilityNodeInfo, zOrder: Int, layer: ElementLayer, depth: Int, insideUnlabelledClickable: Boolean) {
            if (nodes.size >= MAXIMUM_WALKED_NODES || depth > MAXIMUM_WALK_DEPTH) return
            // Password fields and anything inside them never reach the model.
            if (!node.isVisibleToUser || node.isPassword) return

            val ownLabel = node.text?.toString()?.takeIf { it.isNotBlank() }
                ?: node.contentDescription?.toString()?.takeIf { it.isNotBlank() }
            val isUnlabelledClickable = node.isClickable && ownLabel == null && !node.isEditable
            // A clickable row is named by the text inside it; that text then isn't listed twice.
            val isAbsorbedText = insideUnlabelledClickable && !node.isClickable && !node.isEditable && !node.isCheckable
            if (!isAbsorbedText) {
                candidates += candidateFor(node, zOrder, layer, if (isUnlabelledClickable) textInside(node) else null)
                nodes += node
            }
            for (childIndex in 0 until node.childCount) {
                val child = node.getChild(childIndex) ?: continue
                visit(child, zOrder, layer, depth + 1, isUnlabelledClickable || (insideUnlabelledClickable && !node.isClickable))
            }
        }

        private fun candidateFor(node: AccessibilityNodeInfo, zOrder: Int, layer: ElementLayer, childText: String?) =
            ElementCandidate(
                sourceIndex = nodes.size,
                className = node.className?.toString().orEmpty(),
                text = node.text?.toString(),
                contentDescription = node.contentDescription?.toString(),
                hint = node.hintText?.toString(),
                resourceName = node.viewIdResourceName,
                childText = childText,
                isShowingHintText = node.isShowingHintText,
                isEnabled = node.isEnabled,
                isClickable = node.isClickable || node.isLongClickable,
                isEditable = node.isEditable,
                isCheckable = node.isCheckable,
                isChecked = node.isCheckedCompat(),
                isFocused = node.isFocused,
                screenBounds = boundsOf(node),
                windowZOrder = zOrder,
                layer = layer,
            )

        /** Up to three pieces of visible text inside an unlabelled clickable row. */
        private fun textInside(container: AccessibilityNodeInfo): String? {
            val pieces = mutableListOf<String>()
            fun collect(node: AccessibilityNodeInfo, depth: Int) {
                if (pieces.size >= 3 || depth > 4) return
                for (childIndex in 0 until node.childCount) {
                    val child = node.getChild(childIndex) ?: continue
                    if (!child.isVisibleToUser || child.isPassword || child.isClickable) continue
                    (child.text ?: child.contentDescription)?.toString()?.takeIf { it.isNotBlank() }?.let(pieces::add)
                    collect(child, depth + 1)
                }
            }
            collect(container, 0)
            return pieces.takeIf { it.isNotEmpty() }?.joinToString(", ")
        }
    }

    /** The node as it is now, for the stale-target check just before acting. Null when it is gone. */
    suspend fun liveStateOf(node: AccessibilityNodeInfo): LiveElementState? = withContext(Dispatchers.IO) {
        if (!node.refresh()) return@withContext null
        LiveElementState(
            role = ElementRoles.roleFor(
                node.className?.toString().orEmpty(),
                node.isEditable,
                node.isCheckable,
                node.isClickable || node.isLongClickable,
            ),
            screenBounds = boundsOf(node),
            isVisibleToUser = node.isVisibleToUser,
        )
    }

    /** The text field that has input focus, for the safety gate. */
    suspend fun focusedFieldFacts(): FocusedFieldFacts? {
        val keyboardSaysPassword = keyboardEditorInfo()?.isPasswordField() == true
        val keyboardSendsOnEnter = keyboardEditorInfo()
            ?.let { (it.imeOptions and EditorInfo.IME_MASK_ACTION) == EditorInfo.IME_ACTION_SEND } == true
        return withContext(Dispatchers.IO) {
            val field = focusedEditableField() ?: return@withContext null
            val names = listOfNotNull(
                field.hintText?.toString(),
                field.contentDescription?.toString(),
                field.viewIdResourceName?.substringAfterLast('/')?.replace('_', ' '),
            )
            FocusedFieldFacts(
                name = names.firstOrNull(),
                safetyText = names.joinToString(" | "),
                isPassword = field.isPassword || keyboardSaysPassword,
                enterSends = keyboardSendsOnEnter,
            )
        }
    }

    // endregion

    // region Acting

    /** Presses [node] the way a screen reader would. False when it isn't clickable or the app refused. */
    suspend fun click(node: AccessibilityNodeInfo): Boolean = withContext(Dispatchers.IO) {
        node.isClickable && node.isEnabled && node.performAction(AccessibilityNodeInfo.ACTION_CLICK)
    }

    /** Gives [node] input focus; a field that won't take focus directly is clicked instead. */
    suspend fun focus(node: AccessibilityNodeInfo): Boolean = withContext(Dispatchers.IO) {
        node.performAction(AccessibilityNodeInfo.ACTION_FOCUS) ||
            (node.isEditable && node.performAction(AccessibilityNodeInfo.ACTION_CLICK))
    }

    /** Taps [screenPoint]. Returns false if Android cancelled the gesture. */
    suspend fun tap(screenPoint: ScreenPoint): Boolean {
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
            ScrollDirection.Down -> ScreenPoint(centerX, centerY + verticalReach) to ScreenPoint(centerX, centerY - verticalReach)
            ScrollDirection.Up -> ScreenPoint(centerX, centerY - verticalReach) to ScreenPoint(centerX, centerY + verticalReach)
            ScrollDirection.Right -> ScreenPoint(centerX + horizontalReach, centerY) to ScreenPoint(centerX - horizontalReach, centerY)
            ScrollDirection.Left -> ScreenPoint(centerX - horizontalReach, centerY) to ScreenPoint(centerX + horizontalReach, centerY)
        }
        val swipePath = Path().apply {
            moveTo(startPoint.x, startPoint.y)
            lineTo(endPoint.x, endPoint.y)
        }
        return dispatchGestureAndWait(swipePath, SWIPE_DURATION_MILLIS)
    }

    fun goBack(): Boolean = performGlobalAction(GLOBAL_ACTION_BACK)

    fun goHome(): Boolean = performGlobalAction(GLOBAL_ACTION_HOME)

    // endregion

    // region Typing

    sealed interface TypingOutcome {
        data class Typed(val method: String) : TypingOutcome
        data object PasswordField : TypingOutcome
        data object NoTextField : TypingOutcome

        /** Every way was tried and the field still doesn't show the text. */
        data class NotTaken(val attempts: List<String>) : TypingOutcome
    }

    /**
     * Replaces the text of [fieldNode] (or of the focused field when null,
     * waiting up to [focusWaitMillis] for one, since a tap often opens a new
     * screen with the real field on it) with [text], then reads the field
     * back to be sure it took. Tried in order, because apps refuse different
     * ones: accessibility set-text on the node; the keyboard's own connection
     * (Android 13 and up); the clipboard and paste. Password fields are never
     * typed into.
     */
    suspend fun typeText(fieldNode: AccessibilityNodeInfo?, text: String, focusWaitMillis: Long): TypingOutcome {
        val field = if (fieldNode != null) {
            // Clicking the field focuses it and attaches the keyboard, which the second way needs.
            withContext(Dispatchers.IO) {
                fieldNode.refresh()
                if (!fieldNode.performAction(AccessibilityNodeInfo.ACTION_CLICK)) {
                    fieldNode.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
                }
            }
            fieldNode
        } else {
            waitForFocusedEditableField(focusWaitMillis)
        } ?: return TypingOutcome.NoTextField
        if (field.isPassword || keyboardEditorInfo()?.isPasswordField() == true) return TypingOutcome.PasswordField

        val attempts = mutableListOf<String>()

        val setTextWasAccepted = withContext(Dispatchers.IO) {
            field.performAction(
                AccessibilityNodeInfo.ACTION_SET_TEXT,
                Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text) },
            )
        }
        if (setTextWasAccepted && fieldShows(field, text)) return TypingOutcome.Typed("set text")
        attempts += if (setTextWasAccepted) "set-text said yes but the field doesn't show it" else "the field refused set-text"

        when (typeThroughKeyboardConnection(text)) {
            KeyboardTyping.Unavailable -> attempts += "the keyboard connection needs android 13"
            KeyboardTyping.NotAttached -> attempts += "the keyboard wasn't attached to the field"
            KeyboardTyping.PasswordField -> return TypingOutcome.PasswordField
            KeyboardTyping.Committed ->
                if (fieldShows(field, text)) return TypingOutcome.Typed("keyboard") else attempts += "the keyboard's text didn't show up"
        }

        if (pasteThroughClipboard(field, text)) return TypingOutcome.Typed("paste")
        attempts += "pasting didn't change the field"
        return TypingOutcome.NotTaken(attempts)
    }

    /** Presses the keyboard's enter (or search, go, send) key in the focused field. */
    suspend fun pressEnter(): Boolean {
        val pressedOnNode = withContext(Dispatchers.IO) {
            focusedEditableField()?.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id) == true
        }
        if (pressedOnNode) return true
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return false
        val keyboard = inputMethod?.takeIf { it.currentInputStarted } ?: return false
        val keyboardConnection = keyboard.currentInputConnection ?: return false
        val editorAction = (keyboard.currentInputEditorInfo?.imeOptions ?: 0) and EditorInfo.IME_MASK_ACTION
        if (editorAction > EditorInfo.IME_ACTION_NONE) {
            keyboardConnection.performEditorAction(editorAction)
        } else {
            keyboardConnection.sendKeyEvent(KeyEvent(KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_ENTER))
            keyboardConnection.sendKeyEvent(KeyEvent(KeyEvent.ACTION_UP, KeyEvent.KEYCODE_ENTER))
        }
        return true
    }

    private enum class KeyboardTyping { Unavailable, NotAttached, PasswordField, Committed }

    /**
     * Types the way a keyboard does, into whichever field the keyboard is
     * attached to (Android 13 and up). This works in apps whose fields
     * refuse set-text, like YouTube's search box.
     */
    private fun typeThroughKeyboardConnection(text: String): KeyboardTyping {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return KeyboardTyping.Unavailable
        val keyboard = inputMethod?.takeIf { it.currentInputStarted } ?: return KeyboardTyping.NotAttached
        val keyboardConnection = keyboard.currentInputConnection ?: return KeyboardTyping.NotAttached
        if (keyboard.currentInputEditorInfo?.isPasswordField() == true) return KeyboardTyping.PasswordField
        keyboardConnection.performContextMenuAction(android.R.id.selectAll)
        keyboardConnection.commitText(text, 1, null)
        return KeyboardTyping.Committed
    }

    /**
     * The last way in: put the text on the clipboard, select what the field
     * holds, and paste over it. The clipboard is cleared afterwards so the
     * text doesn't linger there.
     */
    private suspend fun pasteThroughClipboard(field: AccessibilityNodeInfo, text: String): Boolean {
        val clipboard = getSystemService(ClipboardManager::class.java) ?: return false
        clipboard.setPrimaryClip(ClipData.newPlainText("Flick", text))
        try {
            val pasteWasAccepted = withContext(Dispatchers.IO) {
                field.refresh()
                val currentLength = if (field.isShowingHintText) 0 else field.text?.length ?: 0
                if (currentLength > 0) {
                    field.performAction(
                        AccessibilityNodeInfo.ACTION_SET_SELECTION,
                        Bundle().apply {
                            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, 0)
                            putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, currentLength)
                        },
                    )
                }
                field.performAction(AccessibilityNodeInfo.ACTION_PASTE)
            }
            return pasteWasAccepted && fieldShows(field, text)
        } finally {
            clipboard.clearPrimaryClip()
        }
    }

    /** Reads the field back after the app had a moment to update it. */
    private suspend fun fieldShows(field: AccessibilityNodeInfo, expectedText: String): Boolean {
        delay(READ_BACK_DELAY_MILLIS)
        return withContext(Dispatchers.IO) {
            val currentField = field.takeIf { it.refresh() } ?: focusedEditableField() ?: return@withContext false
            !currentField.isShowingHintText &&
                TypedTextCheck.fieldShows(currentField.text?.toString(), expectedText)
        }
    }

    private suspend fun waitForFocusedEditableField(maximumWaitMillis: Long): AccessibilityNodeInfo? {
        val giveUpAtUptimeMillis = SystemClock.uptimeMillis() + maximumWaitMillis
        while (true) {
            withContext(Dispatchers.IO) { focusedEditableField() }?.let { return it }
            if (SystemClock.uptimeMillis() >= giveUpAtUptimeMillis) return null
            delay(FOCUS_POLL_MILLIS)
        }
    }

    private fun focusedEditableField(): AccessibilityNodeInfo? =
        windows.asSequence()
            .mapNotNull { window -> window.root?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT) }
            .firstOrNull { focusedNode -> focusedNode.isEditable }

    /** What the keyboard knows about its field (Android 13 and up). */
    private fun keyboardEditorInfo(): EditorInfo? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return null
        return inputMethod?.takeIf { it.currentInputStarted }?.currentInputEditorInfo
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

    // endregion

    private fun kindOf(window: AccessibilityWindowInfo): WindowKind = when (window.type) {
        AccessibilityWindowInfo.TYPE_APPLICATION -> WindowKind.Application
        AccessibilityWindowInfo.TYPE_INPUT_METHOD -> WindowKind.InputMethod
        AccessibilityWindowInfo.TYPE_SYSTEM -> WindowKind.System
        else -> WindowKind.Other
    }

    private fun boundsOf(window: AccessibilityWindowInfo): PixelBounds =
        Rect().also(window::getBoundsInScreen).let { PixelBounds(it.left, it.top, it.right, it.bottom) }

    private fun boundsOf(node: AccessibilityNodeInfo): PixelBounds =
        Rect().also(node::getBoundsInScreen).let { PixelBounds(it.left, it.top, it.right, it.bottom) }

    /** Android 16 replaced the yes/no checked state with a three-way one; older phones only have the old one. */
    private fun AccessibilityNodeInfo.isCheckedCompat(): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.BAKLAVA) {
            checked == AccessibilityNodeInfo.CHECKED_STATE_TRUE
        } else {
            @Suppress("DEPRECATION")
            isChecked
        }

    /**
     * Dispatches the gesture and waits for Android to say it finished. Android
     * can drop that callback (seen on a Samsung phone over Chrome), so a lost
     * answer counts as "didn't go through" instead of hanging the task forever.
     */
    private suspend fun dispatchGestureAndWait(gesturePath: Path, durationMillis: Long): Boolean =
        withTimeoutOrNull(durationMillis + GESTURE_CALLBACK_GRACE_MILLIS) {
            dispatchGestureAndAwaitCallback(gesturePath, durationMillis)
        } ?: run {
            Log.w("Flick", "No answer from Android for a gesture; treating it as not done")
            false
        }

    private suspend fun dispatchGestureAndAwaitCallback(gesturePath: Path, durationMillis: Long): Boolean =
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
        private const val GESTURE_CALLBACK_GRACE_MILLIS = 2_500L
        private const val FOCUS_POLL_MILLIS = 100L
        private const val READ_BACK_DELAY_MILLIS = 150L
        // Bounds the time a huge screen (a long web page) can take to read.
        private const val MAXIMUM_WALKED_NODES = 1_500
        private const val MAXIMUM_WALK_DEPTH = 60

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

/** Whether a field's text, read back, holds what was typed. */
object TypedTextCheck {
    /**
     * Fields reformat what they get (a phone number gains spaces, a search
     * box capitalises), so letters and digits are compared, ignoring case.
     */
    fun fieldShows(fieldText: String?, typedText: String): Boolean {
        if (fieldText == null) return false
        val comparableTyped = comparable(typedText)
        if (comparableTyped.isEmpty()) return fieldText.contains(typedText)
        return comparable(fieldText).contains(comparableTyped)
    }

    private fun comparable(text: String): String = text.lowercase().filter { it.isLetterOrDigit() }
}
