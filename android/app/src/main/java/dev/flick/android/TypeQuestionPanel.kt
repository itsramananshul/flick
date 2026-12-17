package dev.flick.android

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.text.InputType
import android.util.TypedValue
import android.view.Gravity
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowInsets
import android.view.WindowManager
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputMethodManager
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.graphics.toColorInt

/**
 * The Strip turned into a text field, for when talking out loud isn't an
 * option. It takes the Strip's place at the top (the Strip hides meanwhile),
 * so there is still only one Flick thing on screen. It is the only Flick
 * window that takes keyboard focus, and only while it is open.
 */
class TypeQuestionPanel(
    private val context: Context,
    private val windowManager: WindowManager,
    private val onShowingChanged: (isShowing: Boolean) -> Unit,
) {
    private var panelRootView: FrameLayout? = null

    val isShowing: Boolean
        get() = panelRootView != null

    @SuppressLint("ClickableViewAccessibility")
    fun show(onQuestionSubmitted: (String) -> Unit) {
        if (panelRootView != null) return

        val questionEditText = EditText(context).apply {
            setHint(R.string.type_panel_hint)
            setHintTextColor("#9A9AA0".toColorInt())
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            background = null
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            imeOptions = EditorInfo.IME_ACTION_SEND
            isSingleLine = true
            setPadding(context.dp(10), context.dp(10), context.dp(8), context.dp(10))
        }

        // Android fires the "send" action for both the key press and its release,
        // so a single Enter would otherwise ask the same question twice.
        var questionWasSubmitted = false

        fun submitTypedQuestion() {
            val typedQuestion = questionEditText.text.toString().trim()
            if (typedQuestion.isEmpty() || questionWasSubmitted) return
            questionWasSubmitted = true
            dismiss()
            onQuestionSubmitted(typedQuestion)
        }

        // Keyboards that don't turn Enter into the "send" action (Samsung's, or a
        // hardware one) deliver it as a plain Enter key event instead.
        questionEditText.setOnEditorActionListener { _, actionId, keyEvent ->
            val isEnterKey = actionId == EditorInfo.IME_NULL && keyEvent?.keyCode == KeyEvent.KEYCODE_ENTER
            if (actionId == EditorInfo.IME_ACTION_SEND || isEnterKey) {
                submitTypedQuestion()
                true
            } else {
                false
            }
        }

        val askPillButton = TextView(context).apply {
            setText(R.string.type_panel_ask)
            setTextColor(FlickColors.PRIMARY_TEXT)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            typeface = Typeface.DEFAULT_BOLD
            gravity = Gravity.CENTER
            setPadding(context.dp(16), context.dp(6), context.dp(16), context.dp(6))
            background = FlickGlass.solidPill(context)
            setOnClickListener { submitTypedQuestion() }
        }

        // The Strip, grown into a field: mark, text, Ask.
        val panelCard = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(context.dp(12), context.dp(4), context.dp(6), context.dp(4))
            background = FlickGlass.background(context, context.dp(24).toFloat())
            addView(FlickMarkView(context, context.dp(15f)))
            addView(questionEditText, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
            addView(askPillButton)
        }

        val newPanelRootView = object : FrameLayout(context) {
            override fun dispatchKeyEvent(keyEvent: KeyEvent): Boolean {
                if (keyEvent.keyCode == KeyEvent.KEYCODE_BACK && keyEvent.action == KeyEvent.ACTION_UP) {
                    dismiss()
                    return true
                }
                return super.dispatchKeyEvent(keyEvent)
            }
        }.apply {
            setPadding(context.dp(12), context.dp(6), context.dp(12), context.dp(6))
            addView(panelCard)
            // Tapping anywhere else on the phone closes the box.
            setOnTouchListener { _, motionEvent ->
                if (motionEvent.actionMasked == MotionEvent.ACTION_OUTSIDE) dismiss()
                false
            }
        }

        val panelLayoutParams = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH,
            PixelFormat.TRANSLUCENT,
        ).apply {
            // Where the Strip is: top centre, just under the status bar.
            gravity = Gravity.TOP
            softInputMode = WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE or
                WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING
            fitInsetsTypes = WindowInsets.Type.statusBars()
            title = "Flick question box"
        }

        windowManager.addView(newPanelRootView, panelLayoutParams)
        panelRootView = newPanelRootView
        onShowingChanged(true)
        questionEditText.requestFocus()
        questionEditText.post { questionEditText.windowInsetsController?.show(WindowInsets.Type.ime()) }
    }

    fun dismiss() {
        val currentPanelRootView = panelRootView ?: return
        panelRootView = null
        context.getSystemService(InputMethodManager::class.java)
            .hideSoftInputFromWindow(currentPanelRootView.windowToken, 0)
        windowManager.removeView(currentPanelRootView)
        onShowingChanged(false)
    }
}
