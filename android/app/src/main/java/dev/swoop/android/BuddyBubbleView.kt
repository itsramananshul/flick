package dev.swoop.android

import android.animation.TimeAnimator
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import androidx.core.graphics.withTranslation
import kotlin.math.abs
import kotlin.math.sin
import kotlin.math.sqrt

/** What Swoop is doing, shown inside the bubble. Mirrors Clicky's Mac app's voice states. */
enum class BuddyVoiceState { Idle, Listening, Thinking, Speaking }

/**
 * The floating bubble Swoop lives in: the phone's stand-in for "the buddy
 * next to your cursor". It shows the blue triangle when idle, a waveform while
 * listening and a spinner while thinking.
 *
 * Gestures:
 * - press and hold to talk, release to send (push-to-talk);
 * - drag to move it;
 * - quick tap to type a question, or to stop Swoop while it is talking.
 */
@SuppressLint("ViewConstructor")
class BuddyBubbleView(
    context: Context,
    private val onHoldToTalkStarted: () -> Unit,
    private val onHoldToTalkReleased: () -> Unit,
    private val onQuickTap: () -> Unit,
    private val onDragBy: (horizontalDeltaPixels: Float, verticalDeltaPixels: Float) -> Unit,
    private val onDragFinished: () -> Unit,
    private val onTouchOutsideBubble: () -> Unit,
) : View(context) {

    private val cursorBlue = SwoopColors.CURSOR_BLUE
    private val bubbleRadius = dp(26f)

    private val bubbleFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        setShadowLayer(dp(8f), 0f, dp(3f), Color.argb(70, 0, 0, 0))
    }
    private val bubbleBorderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(40, 0x1E, 0x3A, 0x8A)
        style = Paint.Style.STROKE
        strokeWidth = dp(1f)
    }
    private val blueFillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = cursorBlue
        setShadowLayer(dp(5f), 0f, 0f, Color.argb(140, 0x33, 0x80, 0xFF))
    }
    private val spinnerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = cursorBlue
        style = Paint.Style.STROKE
        strokeWidth = dp(3f)
        strokeCap = Paint.Cap.ROUND
    }
    private val homeRingPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(90, 0x33, 0x80, 0xFF)
        style = Paint.Style.STROKE
        strokeWidth = dp(2f)
    }

    private val triangleSideLength = dp(18f)
    private val triangleCenteredPath = Path().apply {
        // Same centered equilateral triangle as Clicky's Mac app's Triangle shape.
        val triangleHeight = triangleSideLength * sqrt(3f) / 2f
        moveTo(0f, -triangleHeight / 1.5f)
        lineTo(-triangleSideLength / 2f, triangleHeight / 3f)
        lineTo(triangleSideLength / 2f, triangleHeight / 3f)
        close()
    }

    var buddyVoiceState: BuddyVoiceState = BuddyVoiceState.Idle
        set(value) {
            field = value
            updateStateAnimator()
            invalidate()
        }

    /** True while the triangle is out pointing at something, so the bubble shows an empty home. */
    var isCursorAwayPointing: Boolean = false
        set(value) {
            field = value
            invalidate()
        }

    /** Smoothed 0..1 microphone loudness. */
    private var displayedMicrophoneLevel = 0f
    private var animationClockSeconds = 0f
    /** Drives the waveform, spinner and pulse. Runs only while one of them is on screen. */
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

    // region Gestures

    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop
    private var touchDownRawX = 0f
    private var touchDownRawY = 0f
    private var lastDragRawX = 0f
    private var lastDragRawY = 0f
    private var isDraggingBubble = false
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
                onTouchOutsideBubble()
                return false
            }

            MotionEvent.ACTION_DOWN -> {
                touchDownRawX = motionEvent.rawX
                touchDownRawY = motionEvent.rawY
                lastDragRawX = motionEvent.rawX
                lastDragRawY = motionEvent.rawY
                isDraggingBubble = false
                isHoldingToTalk = false
                postDelayed(holdToTalkRunnable, HOLD_TO_TALK_DELAY_MILLIS)
            }

            MotionEvent.ACTION_MOVE -> {
                if (isHoldingToTalk) return true
                val movedFarEnough = abs(motionEvent.rawX - touchDownRawX) > touchSlop ||
                    abs(motionEvent.rawY - touchDownRawY) > touchSlop
                if (!isDraggingBubble && movedFarEnough) {
                    isDraggingBubble = true
                    removeCallbacks(holdToTalkRunnable)
                }
                if (isDraggingBubble) {
                    onDragBy(motionEvent.rawX - lastDragRawX, motionEvent.rawY - lastDragRawY)
                    lastDragRawX = motionEvent.rawX
                    lastDragRawY = motionEvent.rawY
                }
            }

            MotionEvent.ACTION_UP -> {
                removeCallbacks(holdToTalkRunnable)
                when {
                    isHoldingToTalk -> onHoldToTalkReleased()
                    isDraggingBubble -> onDragFinished()
                    else -> onQuickTap()
                }
                isHoldingToTalk = false
                isDraggingBubble = false
            }

            MotionEvent.ACTION_CANCEL -> {
                removeCallbacks(holdToTalkRunnable)
                if (isHoldingToTalk) onHoldToTalkReleased()
                if (isDraggingBubble) onDragFinished()
                isHoldingToTalk = false
                isDraggingBubble = false
            }
        }
        return true
    }

    // endregion

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val centerX = width / 2f
        val centerY = height / 2f

        canvas.drawCircle(centerX, centerY, bubbleRadius, bubbleFillPaint)
        canvas.drawCircle(centerX, centerY, bubbleRadius, bubbleBorderPaint)

        when (buddyVoiceState) {
            BuddyVoiceState.Listening -> drawWaveform(canvas, centerX, centerY)
            BuddyVoiceState.Thinking -> drawSpinner(canvas, centerX, centerY)
            BuddyVoiceState.Idle, BuddyVoiceState.Speaking -> {
                if (isCursorAwayPointing) {
                    canvas.drawCircle(centerX, centerY, dp(7f), homeRingPaint)
                } else {
                    drawTriangle(canvas, centerX, centerY)
                }
                if (buddyVoiceState == BuddyVoiceState.Speaking) drawSpeakingPulse(canvas, centerX, centerY)
            }
        }
    }

    private fun drawTriangle(canvas: Canvas, centerX: Float, centerY: Float) {
        canvas.withTranslation(centerX, centerY) {
            rotate(-35f)
            drawPath(triangleCenteredPath, blueFillPaint)
        }
    }

    private fun drawWaveform(canvas: Canvas, centerX: Float, centerY: Float) {
        val barCount = 5
        val barWidth = dp(3.5f)
        val barGap = dp(3f)
        val totalWidth = barCount * barWidth + (barCount - 1) * barGap
        val minimumBarHeight = dp(4f)
        val maximumBarHeight = dp(24f)
        for (barIndex in 0 until barCount) {
            // Each bar wobbles on its own phase; loudness sets how tall they get.
            val wobble = 0.5f + 0.5f * sin(animationClockSeconds * 9f + barIndex * 1.3f)
            val centerWeight = 1f - abs(barIndex - (barCount - 1) / 2f) / barCount
            val barHeight = minimumBarHeight +
                (maximumBarHeight - minimumBarHeight) * (0.15f + displayedMicrophoneLevel * 0.85f) * wobble * centerWeight
            val barLeft = centerX - totalWidth / 2f + barIndex * (barWidth + barGap)
            canvas.drawRoundRect(
                RectF(barLeft, centerY - barHeight / 2f, barLeft + barWidth, centerY + barHeight / 2f),
                barWidth / 2f,
                barWidth / 2f,
                blueFillPaint,
            )
        }
    }

    private fun drawSpinner(canvas: Canvas, centerX: Float, centerY: Float) {
        val spinnerRadius = dp(11f)
        val sweepStartDegrees = (animationClockSeconds * 360f) % 360f
        canvas.drawArc(
            RectF(centerX - spinnerRadius, centerY - spinnerRadius, centerX + spinnerRadius, centerY + spinnerRadius),
            sweepStartDegrees,
            260f,
            false,
            spinnerPaint,
        )
    }

    private fun drawSpeakingPulse(canvas: Canvas, centerX: Float, centerY: Float) {
        val pulseProgress = (animationClockSeconds * 1.2f) % 1f
        homeRingPaint.alpha = ((1f - pulseProgress) * 120).toInt()
        canvas.drawCircle(centerX, centerY, bubbleRadius + dp(2f) + dp(6f) * pulseProgress, homeRingPaint)
        homeRingPaint.alpha = 90
    }

    private companion object {
        const val HOLD_TO_TALK_DELAY_MILLIS = 220L
    }
}
