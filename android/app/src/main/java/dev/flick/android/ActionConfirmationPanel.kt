package dev.flick.android

import android.content.Context
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.WindowInsets
import android.view.WindowManager
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.graphics.toColorInt
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.delay
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch

/**
 * The card Flick shows before an action the safety gate won't let through on
 * its own ("tap \"Send\""): Cancel or Do it. Nobody answering means Cancel.
 * It sits at the top of the screen, away from the bubble and the caption.
 */
class ActionConfirmationPanel(
    private val context: Context,
    private val windowManager: WindowManager,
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
        cardView?.let(windowManager::removeView)
        cardView = null
    }

    /** Builds and adds the card; returns the cancel button, whose label counts down. */
    private fun showCard(actionDescription: String, answer: CompletableDeferred<Boolean>): TextView {
        val headingText = TextView(context).apply {
            setText(R.string.confirm_heading)
            setTextColor("#6B6B70".toColorInt())
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
        }
        val actionText = TextView(context).apply {
            text = actionDescription
            setTextColor(FlickColors.PRIMARY_TEXT)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 17f)
            typeface = Typeface.DEFAULT_BOLD
            setPadding(0, context.dp(4), 0, context.dp(12))
        }
        val cancelButton = TextView(context).apply {
            setTextColor(FlickColors.PRIMARY_TEXT)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            gravity = Gravity.CENTER
            setPadding(context.dp(18), context.dp(10), context.dp(18), context.dp(10))
            background = GradientDrawable().apply {
                cornerRadius = context.dp(24).toFloat()
                setStroke(context.dp(1), "#DADADF".toColorInt())
            }
            setOnClickListener { answer.complete(false) }
        }
        val doItButton = TextView(context).apply {
            setText(R.string.confirm_do_it)
            setTextColor(FlickColors.PILL_TEXT)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            gravity = Gravity.CENTER
            setPadding(context.dp(22), context.dp(10), context.dp(22), context.dp(10))
            background = GradientDrawable(
                GradientDrawable.Orientation.TOP_BOTTOM,
                intArrayOf(FlickColors.PILL_TOP, FlickColors.PILL_MIDDLE, FlickColors.PILL_BOTTOM),
            ).apply {
                cornerRadius = context.dp(24).toFloat()
                setStroke(context.dp(1), FlickColors.PILL_BORDER)
            }
            setOnClickListener { answer.complete(true) }
        }
        val buttonRow = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END
            addView(cancelButton)
            addView(View(context), LinearLayout.LayoutParams(context.dp(10), 0))
            addView(doItButton)
        }
        val card = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(context.dp(18), context.dp(16), context.dp(18), context.dp(16))
            background = GradientDrawable().apply {
                setColor(Color.WHITE)
                cornerRadius = context.dp(24).toFloat()
                setStroke(context.dp(1), "#DADADF".toColorInt())
            }
            elevation = context.dp(12).toFloat()
            addView(headingText)
            addView(actionText)
            addView(buttonRow)
        }
        val cardRoot = LinearLayout(context).apply {
            setPadding(context.dp(12), context.dp(12), context.dp(12), context.dp(12))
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
            gravity = Gravity.TOP
            fitInsetsTypes = WindowInsets.Type.systemBars()
            title = "Flick confirmation"
        }
        windowManager.addView(cardRoot, cardLayoutParams)
        cardView = cardRoot
        return cancelButton
    }

    private companion object {
        const val CONFIRMATION_TIMEOUT_SECONDS = 30
    }
}
