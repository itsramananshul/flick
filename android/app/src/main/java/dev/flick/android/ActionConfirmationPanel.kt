package dev.flick.android

import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

/**
 * The card Flick shows before an action the safety gate won't let through on
 * its own ("tap \"Send\""): Cancel or Do it. Nobody answering means Cancel.
 * It is the Strip grown in place at the top; the Strip hides meanwhile.
 */
class ActionConfirmationPanel(
    private val context: Context,
    private val windowManager: WindowManager,
    private val onShowingChanged: (isShowing: Boolean) -> Unit,
) {
    private var cardView: View? = null
    private var pendingAnswer: CompletableDeferred<Boolean>? = null

    val isShowing: Boolean
        get() = cardView != null

    /** Shows the card and waits for the user. True only for an explicit "do it". */
    suspend fun askToConfirm(actionDescription: String): Boolean {
        dismiss()
        val answer = CompletableDeferred<Boolean>()
        pendingAnswer = answer
        val countdownLabel = showCard(actionDescription, answer)
        return try {
            coroutineScope {
                val countdown = launch {
                    for (secondsLeft in CONFIRMATION_TIMEOUT_SECONDS downTo 1) {
                        countdownLabel.text = context.getString(R.string.confirm_cancel_countdown, secondsLeft)
                        delay(1_000)
                    }
                }
                (withTimeoutOrNull(CONFIRMATION_TIMEOUT_SECONDS * 1_000L) { answer.await() } ?: false)
                    .also { countdown.cancel() }
            }
        } finally {
            dismiss()
        }
    }

    /** Closes the card; a question still open is answered "no". */
    fun dismiss() {
        pendingAnswer?.complete(false)
        pendingAnswer = null
        val shownCard = cardView ?: return
        cardView = null
        windowManager.removeView(shownCard)
        onShowingChanged(false)
    }

    /**
     * The Strip, grown to ask: the mark and "Flick wants to tap "Send"" on top,
     * Cancel and Do it under it. Returns the cancel button, whose label counts down.
     */
    private fun showCard(actionDescription: String, answer: CompletableDeferred<Boolean>): TextView {
        val questionText = TextView(context).apply {
            text = context.getString(R.string.confirm_heading) + " " + actionDescription
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            typeface = Typeface.DEFAULT_BOLD
            setPadding(context.dp(10), 0, context.dp(4), 0)
        }
        val questionRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            addView(FlickMarkView(context, context.dp(15f)))
            addView(questionText, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        }
        val cancelButton = TextView(context).apply {
            setTextColor(Color.WHITE)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            gravity = Gravity.CENTER
            setPadding(context.dp(16), context.dp(8), context.dp(16), context.dp(8))
            background = FlickGlass.outlinePill(context)
            setOnClickListener { answer.complete(false) }
        }
        val doItButton = TextView(context).apply {
            setText(R.string.confirm_do_it)
            setTextColor(FlickColors.PRIMARY_TEXT)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
            typeface = Typeface.DEFAULT_BOLD
            gravity = Gravity.CENTER
            setPadding(context.dp(20), context.dp(8), context.dp(20), context.dp(8))
            background = FlickGlass.solidPill(context)
            setOnClickListener { answer.complete(true) }
        }
        val buttonRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END
            setPadding(0, context.dp(10), 0, 0)
            addView(cancelButton)
            addView(View(context), LinearLayout.LayoutParams(context.dp(8), 0))
            addView(doItButton)
        }
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(12), context.dp(12), context.dp(12), context.dp(12))
            background = FlickGlass.background(context, context.dp(22).toFloat())
            addView(questionRow)
            addView(buttonRow)
        }
        val cardRoot = LinearLayout(context).apply {
            setPadding(context.dp(12), context.dp(6), context.dp(12), context.dp(6))
            addView(card, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        }

        val cardLayoutParams = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.WRAP_CONTENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            // No keyboard focus: the app underneath keeps its field and keyboard.
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT,
        ).apply {
            // Where the Strip is: top centre, just under the status bar.
            gravity = Gravity.TOP
            fitInsetsTypes = WindowInsets.Type.statusBars()
            title = "Flick confirmation"
        }
        windowManager.addView(cardRoot, cardLayoutParams)
        cardView = cardRoot
        onShowingChanged(true)
        return cancelButton
    }

    private companion object {
        const val CONFIRMATION_TIMEOUT_SECONDS = 30
    }
}
