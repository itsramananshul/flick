package dev.flick.android

import android.animation.TimeAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Shader
import android.graphics.RectF
import android.graphics.Typeface
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import androidx.core.graphics.withTranslation
import kotlin.math.abs
import kotlin.math.sin

/** What Flick is doing, shown on the Strip. */
enum class BuddyVoiceState { Idle, Listening, Thinking, Speaking }

/**
 * The Strip: Flick's home, a slim black pill at the top centre, just under
 * the status bar. The mark sits on the left, a state word on the right
 * ("Ready", "Listening", "Working", "Talking", "Look").
 * The action cursor leaves from here and comes back here.
 *
 * Gestures: tap to type, press and hold to talk, slide sideways to move it
 * along the top edge.
 */
@SuppressLint("ViewConstructor")
class FlickStripView(
    context: Context,
    private val onHoldToTalkStarted: () -> Unit,
    private val onHoldToTalkReleased: () -> Unit,
    private val onQuickTap: () -> Unit,
    private val onSlideBy: (horizontalDeltaPixels: Float) -> Unit,
    private val onSlideFinished: () -> Unit,
    private val onTouchOutsideStrip: () -> Unit,
) : View(context) {

    private val ink = Color.rgb(0x0B, 0x0B, 0x0C)
    private val activeBlue = FlickColors.CURSOR_BLUE

    // Smoked glass in black and white: a translucent grey-to-ink gradient,
    // a brighter hairline along the top edge fading to a faint one below.
    private val pillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = ink }
    private val pillEdgePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = dp(1f)
    }
    private val markHeight = dp(15f)
    private val markPath = FlickMark.centeredPath(markHeight)
    private val markPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        style = Paint.Style.FILL_AND_STROKE
        strokeJoin = Paint.Join.ROUND
        strokeWidth = FlickMark.STROKE_UNITS * FlickMark.scaleForHeight(markHeight)
    }
    private val wordPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = sp(11.5f)
        typeface = Typeface.create(Typeface.DEFAULT, Typeface.BOLD)
        letterSpacing = 0.02f
    }
    private val activeDotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = activeBlue }
    private val waveformPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.WHITE }

    private val statusLinePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        textSize = sp(13.5f)
        typeface = Typeface.create(Typeface.DEFAULT, Typeface.NORMAL)
    }
    private var statusLineLayout: StaticLayout? = null

    /**
     * What Flick is doing or saying right now ("tapping 7", the answer),
     * shown inside the Strip, which grows to fit it. Null: just the state word.
     */
    var statusLine: String? = null
        private set

    fun setStatusLine(text: String?, availableTextWidth: Int) {
        statusLine = text?.trim()?.takeIf { it.isNotEmpty() }
        statusLineLayout = statusLine?.let { line ->
            StaticLayout.Builder.obtain(line, 0, line.length, statusLinePaint, availableTextWidth.coerceAtLeast(1))
                .setAlignment(Layout.Alignment.ALIGN_NORMAL)
                .setMaxLines(MAXIMUM_STATUS_LINES)
                .setEllipsize(TextUtils.TruncateAt.END)
                .setIncludePad(false)
                .build()
        }
        invalidate()
    }

    /** Room the Strip takes left and right of the status text. */
    val statusChromeWidth: Float
        get() = idleHeight / 2f + dp(4f) + markHeight + dp(12f) + dp(18f)

    private val idleHeight: Float get() = dp(34f)

    /** How wide the text of [text] is on one line, to size the Strip. */
    fun singleLineTextWidth(text: String): Float = statusLinePaint.measureText(text.trim())

    /** The Strip's height for the current status text (it stays one line tall without). */
    fun preferredHeight(): Int {
        val textHeight = statusLineLayout?.height ?: 0
        return maxOf(idleHeight, textHeight + dp(18f)).toInt() + dp(4f).toInt()
    }

    var buddyVoiceState: BuddyVoiceState = BuddyVoiceState.Idle
        set(value) {
            field = value
            updateStateAnimator()
            invalidate()
        }

    /** True while the cursor is out pointing at something; the Strip then says "Look". */
    var isCursorAwayPointing: Boolean = false
        set(value) {
            field = value
            invalidate()
        }

    private var displayedMicrophoneLevel = 0f
    private var animationClockSeconds = 0f
    private val stateAnimator = TimeAnimator().apply {
        setTimeListener { _, totalTimeMillis, _ ->
            animationClockSeconds = totalTimeMillis / 1000f
            invalidate()
        }
    }

    private fun updateStateAnimator() {
        val shouldAnimate = isAttachedToWindow && buddyVoiceState != BuddyVoiceState.Idle
        if (shouldAnimate && !stateAnimator.isStarted) stateAnimator.start()
        if (!shouldAnimate && stateAnimator.isStarted) stateAnimator.end()
    }

    fun updateMicrophoneLevel(microphoneLevel: Float) {
        displayedMicrophoneLevel = displayedMicrophoneLevel * 0.6f + microphoneLevel * 0.4f
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        updateStateAnimator()
    }

    override fun onDetachedFromWindow() {
        stateAnimator.end()
        removeCallbacks(holdToTalkRunnable)
        super.onDetachedFromWindow()
    }

    private fun stateWord(): String = when {
        buddyVoiceState == BuddyVoiceState.Listening -> "Listening"
        buddyVoiceState == BuddyVoiceState.Thinking -> "Working"
        isCursorAwayPointing -> "Look"
        buddyVoiceState == BuddyVoiceState.Speaking -> "Talking"
        else -> "Ready"
    }

    private var glassShaderHeight = -1f

    private fun applyGlassShaders(pillRect: RectF) {
        glassShaderHeight = pillRect.height()
        pillPaint.shader = LinearGradient(
            0f, pillRect.top, 0f, pillRect.bottom,
            Color.argb(GLASS_ALPHA, 0x2A, 0x2A, 0x2D),
            Color.argb(GLASS_ALPHA, 0x0B, 0x0B, 0x0C),
            Shader.TileMode.CLAMP,
        )
        pillEdgePaint.shader = LinearGradient(
            0f, pillRect.top, 0f, pillRect.centerY(),
            Color.argb(TOP_HIGHLIGHT_ALPHA, 255, 255, 255),
            Color.argb(HAIRLINE_ALPHA, 255, 255, 255),
            Shader.TileMode.CLAMP,
        )
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val pillHeight = height - dp(4f)
        val pillRect = RectF(0f, dp(2f), width.toFloat(), dp(2f) + pillHeight)
        // A pill when one line tall; a rounded island when it grows.
        val cornerRadius = minOf(pillHeight, idleHeight) / 2f
        if (glassShaderHeight != pillHeight) applyGlassShaders(pillRect)
        canvas.drawRoundRect(pillRect, cornerRadius, cornerRadius, pillPaint)
        canvas.drawRoundRect(pillRect, cornerRadius, cornerRadius, pillEdgePaint)

        // Left: the mark, level with the first line.
        val markCenterY = pillRect.top + idleHeight / 2f
        val markCenterX = pillRect.left + cornerRadius + dp(4f)
        canvas.withTranslation(markCenterX, markCenterY) {
            drawPath(markPath, markPaint)
        }

        statusLineLayout?.let { layout ->
            // What Flick is doing, in words, right of the mark; a blue pulse while it works.
            val textLeft = markCenterX + markHeight / 2f + dp(12f)
            val textTop = pillRect.centerY() - layout.height / 2f
            canvas.withTranslation(textLeft, textTop) { layout.draw(this) }
            if (buddyVoiceState == BuddyVoiceState.Thinking || isCursorAwayPointing) {
                val pulse = 0.55f + 0.45f * sin(animationClockSeconds * 5f)
                activeDotPaint.alpha = (255 * pulse).toInt()
                canvas.drawCircle(pillRect.right - dp(12f), markCenterY, dp(3f), activeDotPaint)
            }
            return
        }

        val centerY = pillRect.centerY()

        // Right: what Flick is doing.
        val rightEdge = pillRect.right - cornerRadius + dp(2f)
        when (buddyVoiceState) {
            BuddyVoiceState.Listening -> drawWaveform(canvas, rightEdge, centerY)
            else -> {
                val word = stateWord()
                val wordWidth = wordPaint.measureText(word)
                val baseline = centerY - (wordPaint.descent() + wordPaint.ascent()) / 2f
                canvas.drawText(word, rightEdge - wordWidth, baseline, wordPaint)
                if (buddyVoiceState == BuddyVoiceState.Thinking || isCursorAwayPointing) {
                    // The one blue thing on the Strip: a soft pulse while Flick works.
                    val pulse = 0.55f + 0.45f * sin(animationClockSeconds * 5f)
                    activeDotPaint.alpha = (255 * pulse).toInt()
                    canvas.drawCircle(rightEdge - wordWidth - dp(8f), centerY, dp(3f), activeDotPaint)
                }
            }
        }
    }

    private fun drawWaveform(canvas: Canvas, rightEdge: Float, centerY: Float) {
        val barCount = 5
        val barWidth = dp(2.5f)
        val barGap = dp(2.5f)
        val totalWidth = barCount * barWidth + (barCount - 1) * barGap
        val minimumBarHeight = dp(3f)
        val maximumBarHeight = height * 0.5f
        for (barIndex in 0 until barCount) {
            val wobble = 0.5f + 0.5f * sin(animationClockSeconds * 9f + barIndex * 1.3f)
            val centerWeight = 1f - abs(barIndex - (barCount - 1) / 2f) / barCount
            val barHeight = minimumBarHeight +
                (maximumBarHeight - minimumBarHeight) * (0.15f + displayedMicrophoneLevel * 0.85f) * wobble * centerWeight
            val barLeft = rightEdge - totalWidth + barIndex * (barWidth + barGap)
            canvas.drawRoundRect(
                RectF(barLeft, centerY - barHeight / 2f, barLeft + barWidth, centerY + barHeight / 2f),
                barWidth / 2f,
                barWidth / 2f,
                waveformPaint,
            )
        }
    }

    // region Gestures

    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
    private var touchDownRawX = 0f
    private var touchDownRawY = 0f
    private var lastSlideRawX = 0f
    private var isSliding = false
    private var isHoldingToTalk = false

    private val holdToTalkRunnable = Runnable {
        isHoldingToTalk = true
        performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
        onHoldToTalkStarted()
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(motionEvent: MotionEvent): Boolean {
        when (motionEvent.actionMasked) {
            MotionEvent.ACTION_OUTSIDE -> {
                onTouchOutsideStrip()
                return false
            }

            MotionEvent.ACTION_DOWN -> {
                touchDownRawX = motionEvent.rawX
                touchDownRawY = motionEvent.rawY
                lastSlideRawX = motionEvent.rawX
                isSliding = false
                isHoldingToTalk = false
                postDelayed(holdToTalkRunnable, HOLD_TO_TALK_DELAY_MILLIS)
            }

            MotionEvent.ACTION_MOVE -> {
                if (isHoldingToTalk) return true
                val movedFarEnough = abs(motionEvent.rawX - touchDownRawX) > touchSlop ||
                    abs(motionEvent.rawY - touchDownRawY) > touchSlop
                if (!isSliding && movedFarEnough) {
                    isSliding = true
                    removeCallbacks(holdToTalkRunnable)
                }
                if (isSliding) {
                    onSlideBy(motionEvent.rawX - lastSlideRawX)
                    lastSlideRawX = motionEvent.rawX
                }
            }

            MotionEvent.ACTION_UP -> {
                removeCallbacks(holdToTalkRunnable)
                when {
                    isHoldingToTalk -> onHoldToTalkReleased()
                    isSliding -> onSlideFinished()
                    else -> onQuickTap()
                }
                isHoldingToTalk = false
                isSliding = false
            }

            MotionEvent.ACTION_CANCEL -> {
                removeCallbacks(holdToTalkRunnable)
                if (isHoldingToTalk) onHoldToTalkReleased()
                if (isSliding) onSlideFinished()
                isHoldingToTalk = false
                isSliding = false
            }
        }
        return true
    }

    // endregion

    private fun sp(value: Float): Float =
        android.util.TypedValue.applyDimension(android.util.TypedValue.COMPLEX_UNIT_SP, value, resources.displayMetrics)

    private companion object {
        const val HOLD_TO_TALK_DELAY_MILLIS = 220L
        const val MAXIMUM_STATUS_LINES = 3
        const val GLASS_ALPHA = 214 // about 84%: smoked glass that still reads over bright apps
        const val TOP_HIGHLIGHT_ALPHA = 46 // white at 18% along the top edge
        const val HAIRLINE_ALPHA = 20 // white at 8% for the rest of the rim
    }
}
