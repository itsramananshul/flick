package dev.swoop.android

import android.Manifest
import android.animation.ValueAnimator
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.graphics.PixelFormat
import android.graphics.PointF
import android.hardware.display.DisplayManager
import android.hardware.input.InputManager
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.IBinder
import android.os.SystemClock
import android.util.Log
import android.view.Display
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import kotlin.coroutines.resume
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Swoop's brain while it is switched on. It is the Android counterpart of
 * Clicky's Mac app's CompanionManager: it owns the bubble, the cursor overlay,
 * screen sharing, voice in and out, and the conversation, and runs the
 * listen -> screenshot -> AI -> point or act + speak loop.
 *
 * Everything the user asks starts a task, and a task doesn't stop after one
 * step. When the AI points, Swoop waits for the user to tap, then looks
 * again. When the AI asks for an action and "tap for you" is on, Swoop does
 * it and looks again straight away. The task ends when the AI says [DONE] or
 * has nothing more to show, when the user taps the bubble or says "stop",
 * when the user grabs the phone while Swoop is acting, or when a guided task
 * sits untouched for a while.
 *
 * It runs as a foreground service because Android only allows screen sharing
 * and background microphone use from one, with a visible notification.
 */
class SwoopOverlayService : Service() {

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    /** A display-bound context for the overlay windows: a Service's own context isn't a visual one. */
    private lateinit var overlayContext: Context
    private lateinit var windowManager: WindowManager
    private lateinit var swoopSettings: SwoopSettings
    private lateinit var swoopVoice: SwoopVoice
    private lateinit var voiceInput: VoiceInput
    private lateinit var typeQuestionPanel: TypeQuestionPanel
    private lateinit var appLauncher: AppLauncher
    private val visionChatClient = VisionChatClient()

    private var screenCaptureSession: ScreenCaptureSession? = null
    private var cursorOverlayView: CursorOverlayView? = null
    private var cursorOverlayLayoutParams: WindowManager.LayoutParams? = null
    private var buddyBubbleView: BuddyBubbleView? = null
    private var buddyBubbleLayoutParams: WindowManager.LayoutParams? = null
    private var bubbleSnapAnimator: ValueAnimator? = null
    private var stopObservingAlwaysListening: (() -> Unit)? = null

    private var currentStepsJob: Job? = null
    private var pendingCaptionHideJob: Job? = null
    private var taskIdleTimeoutJob: Job? = null
    private val conversationHistory = ArrayDeque<ConversationExchange>()
    private var activeTask: SwoopTask? = null
    /** Touches Swoop itself injects also reach the bubble as "outside" touches; this filters them out. */
    private var ignoreOutsideTouchesUntilUptimeMillis = 0L

    private var buddyVoiceState: BuddyVoiceState = BuddyVoiceState.Idle
        set(value) {
            field = value
            buddyBubbleView?.buddyVoiceState = value
        }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        val defaultDisplay = getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        overlayContext = createDisplayContext(defaultDisplay)
            .createWindowContext(WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY, null)
        windowManager = overlayContext.getSystemService(WindowManager::class.java)
        swoopSettings = SwoopSettings(this)
        swoopVoice = SwoopVoice(this)
        voiceInput = VoiceInput(
            context = this,
            onMicrophoneLevelChanged = { microphoneLevel -> buddyBubbleView?.updateMicrophoneLevel(microphoneLevel) },
            onPartialTranscript = ::handlePartialTranscript,
            onUtteranceHeard = ::handleUtteranceHeard,
        )
        typeQuestionPanel = TypeQuestionPanel(overlayContext, windowManager)
        appLauncher = AppLauncher(this)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_START) startSwoop(intent) else stopSelf()
        return START_NOT_STICKY
    }

    private fun startSwoop(startIntent: Intent) {
        val projectionResultCode = startIntent.getIntExtra(EXTRA_PROJECTION_RESULT_CODE, 0)
        // Android requires this first: before stopping again, and before using the screen-sharing token.
        startForegroundWithNotification()

        val projectionResultData = IntentCompat.getParcelableExtra(startIntent, EXTRA_PROJECTION_RESULT_DATA, Intent::class.java)
        if (projectionResultData == null) {
            stopSelf()
            return
        }

        // A second start (user tapped start again) replaces the previous screen-sharing session.
        screenCaptureSession?.stop()
        val mediaProjection = getSystemService(MediaProjectionManager::class.java)
            .getMediaProjection(projectionResultCode, projectionResultData)
        if (mediaProjection == null) {
            // The consent was already used or was refused: Swoop can't see, so don't pretend to be on.
            Log.w(LOG_TAG, "Screen-sharing consent was not usable")
            stopSelf()
            return
        }
        screenCaptureSession = ScreenCaptureSession(overlayContext, mediaProjection) {
            // The user stopped sharing from the status bar, or the system ended it: Swoop can't see, so turn off.
            serviceScope.launch { stopSelf() }
        }.also { it.start() }

        if (buddyBubbleView == null) addOverlayWindows()
        mutableIsRunning.value = true

        voiceInput.setAlwaysListening(shouldAlwaysListen())
        if (stopObservingAlwaysListening == null) {
            stopObservingAlwaysListening = swoopSettings.observeAlwaysListening {
                voiceInput.setAlwaysListening(shouldAlwaysListen())
            }
        }

        // Greets like Clicky's Mac buddy, and says how to talk to it.
        val greeting = if (shouldAlwaysListen()) {
            "hey! i'm swoop. just talk to me, or tap me to type."
        } else {
            "hey! i'm swoop. hold me to talk, or tap me to type."
        }
        showCaptionForAWhile(greeting, visibleMillis = 4_000)
    }

    private fun shouldAlwaysListen(): Boolean =
        swoopSettings.isAlwaysListening && microphoneIsGranted() && voiceInput.isSpeechRecognitionAvailable

    private fun microphoneIsGranted(): Boolean =
        ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    // region Overlay windows

    private fun addOverlayWindows() {
        val screenBounds = windowManager.maximumWindowMetrics.bounds

        val newCursorOverlayView = CursorOverlayView(overlayContext)
        val newCursorOverlayLayoutParams = WindowManager.LayoutParams(
            screenBounds.width(),
            screenBounds.height(),
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE or
                WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            fitInsetsTypes = 0
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            // Android 12+ blocks touches under a full-screen overlay from another app
            // unless it is at most this see-through. Staying at the limit keeps every
            // app underneath fully usable while Swoop draws on top.
            alpha = maximumOverlayOpacityThatStillPassesTouches()
            title = "Swoop cursor"
        }
        windowManager.addView(newCursorOverlayView, newCursorOverlayLayoutParams)
        cursorOverlayView = newCursorOverlayView
        cursorOverlayLayoutParams = newCursorOverlayLayoutParams

        val bubbleWindowSize = dp(76f).toInt()
        val newBuddyBubbleView = BuddyBubbleView(
            context = overlayContext,
            onHoldToTalkStarted = ::handleHoldToTalkStarted,
            onHoldToTalkReleased = ::handleHoldToTalkReleased,
            onQuickTap = ::handleBubbleQuickTap,
            onDragBy = ::moveBubbleBy,
            onDragFinished = ::snapBubbleToNearestEdge,
            onTouchOutsideBubble = ::handleTouchOutsideBubble,
        )
        val newBuddyBubbleLayoutParams = WindowManager.LayoutParams(
            bubbleWindowSize,
            bubbleWindowSize,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                // Lets Swoop notice the user touching the phone: the next guided step, or taking over.
                WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            fitInsetsTypes = 0
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            title = "Swoop bubble"
            moveToSavedBubblePosition(this)
        }
        windowManager.addView(newBuddyBubbleView, newBuddyBubbleLayoutParams)
        buddyBubbleView = newBuddyBubbleView
        buddyBubbleLayoutParams = newBuddyBubbleLayoutParams
    }

    private fun maximumOverlayOpacityThatStillPassesTouches(): Float =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            getSystemService(InputManager::class.java).maximumObscuringOpacityForTouch
        } else {
            1f
        }

    private fun removeOverlayWindows() {
        typeQuestionPanel.dismiss()
        bubbleSnapAnimator?.cancel()
        buddyBubbleView?.let { windowManager.removeView(it) }
        cursorOverlayView?.let { windowManager.removeView(it) }
        buddyBubbleView = null
        cursorOverlayView = null
    }

    /** While Swoop taps by itself, the bubble lets touches through so a tap can never land on it. */
    private fun setBubbleTouchable(isTouchable: Boolean) {
        val bubbleView = buddyBubbleView ?: return
        val bubbleLayoutParams = buddyBubbleLayoutParams ?: return
        val notTouchableFlag = WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE
        val updatedFlags = if (isTouchable) {
            bubbleLayoutParams.flags and notTouchableFlag.inv()
        } else {
            bubbleLayoutParams.flags or notTouchableFlag
        }
        if (updatedFlags == bubbleLayoutParams.flags) return
        bubbleLayoutParams.flags = updatedFlags
        windowManager.updateViewLayout(bubbleView, bubbleLayoutParams)
    }

    private fun bubbleCenterOnScreen(): PointF {
        val bubbleView = buddyBubbleView ?: return PointF(0f, 0f)
        val bubbleLocationOnScreen = IntArray(2)
        bubbleView.getLocationOnScreen(bubbleLocationOnScreen)
        return PointF(
            bubbleLocationOnScreen[0] + bubbleView.width / 2f,
            bubbleLocationOnScreen[1] + bubbleView.height / 2f,
        )
    }

    /** Puts the bubble on its saved edge, at its saved height on the current screen. */
    private fun moveToSavedBubblePosition(bubbleLayoutParams: WindowManager.LayoutParams) {
        val screenHeight = windowManager.maximumWindowMetrics.bounds.height()
        bubbleLayoutParams.x = bubbleXForEdge(swoopSettings.savedBubbleIsOnLeftEdge, bubbleLayoutParams.width)
        bubbleLayoutParams.y = (screenHeight * swoopSettings.savedBubbleVerticalPositionFraction).toInt()
            .coerceIn(0, screenHeight - bubbleLayoutParams.height)
    }

    /** The bubble hugs an edge, poking a little past it so it doesn't cover much of the app underneath. */
    private fun bubbleXForEdge(isOnLeftEdge: Boolean, bubbleWindowSize: Int): Int {
        val screenWidth = windowManager.maximumWindowMetrics.bounds.width()
        val edgeInset = dp(2f).toInt()
        return if (isOnLeftEdge) edgeInset else screenWidth - bubbleWindowSize - edgeInset
    }

    private fun moveBubbleBy(horizontalDeltaPixels: Float, verticalDeltaPixels: Float) {
        val bubbleView = buddyBubbleView ?: return
        val bubbleLayoutParams = buddyBubbleLayoutParams ?: return
        val screenBounds = windowManager.maximumWindowMetrics.bounds
        bubbleSnapAnimator?.cancel()
        bubbleLayoutParams.x = (bubbleLayoutParams.x + horizontalDeltaPixels.toInt())
            .coerceIn(0, screenBounds.width() - bubbleLayoutParams.width)
        bubbleLayoutParams.y = (bubbleLayoutParams.y + verticalDeltaPixels.toInt())
            .coerceIn(0, screenBounds.height() - bubbleLayoutParams.height)
        windowManager.updateViewLayout(bubbleView, bubbleLayoutParams)
    }

    private fun snapBubbleToNearestEdge() {
        val bubbleView = buddyBubbleView ?: return
        val bubbleLayoutParams = buddyBubbleLayoutParams ?: return
        val screenBounds = windowManager.maximumWindowMetrics.bounds
        val bubbleIsOnLeftHalf = bubbleLayoutParams.x + bubbleLayoutParams.width / 2 < screenBounds.width() / 2
        val snappedX = bubbleXForEdge(isOnLeftEdge = bubbleIsOnLeftHalf, bubbleWindowSize = bubbleLayoutParams.width)

        bubbleSnapAnimator?.cancel()
        bubbleSnapAnimator = ValueAnimator.ofInt(bubbleLayoutParams.x, snappedX).apply {
            duration = 220
            addUpdateListener { animator ->
                bubbleLayoutParams.x = animator.animatedValue as Int
                if (bubbleView.isAttachedToWindow) windowManager.updateViewLayout(bubbleView, bubbleLayoutParams)
            }
            start()
        }
        swoopSettings.savedBubbleIsOnLeftEdge = bubbleIsOnLeftHalf
        swoopSettings.savedBubbleVerticalPositionFraction = bubbleLayoutParams.y.toFloat() / screenBounds.height()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        // After a rotation, stretch the cursor layer to the new screen and put the bubble back on its edge.
        val screenBounds = windowManager.maximumWindowMetrics.bounds
        cursorOverlayView?.let { overlayView ->
            cursorOverlayLayoutParams?.let { overlayLayoutParams ->
                overlayLayoutParams.width = screenBounds.width()
                overlayLayoutParams.height = screenBounds.height()
                windowManager.updateViewLayout(overlayView, overlayLayoutParams)
            }
        }
        buddyBubbleView?.let { bubbleView ->
            buddyBubbleLayoutParams?.let { bubbleLayoutParams ->
                moveToSavedBubblePosition(bubbleLayoutParams)
                windowManager.updateViewLayout(bubbleView, bubbleLayoutParams)
            }
        }
    }

    // endregion

    // region What the user does

    private fun handleHoldToTalkStarted() {
        // Talking in the middle of a task is feedback on it, so the task stays.
        stopCurrentWork(endTask = false)
        typeQuestionPanel.dismiss()

        if (!microphoneIsGranted()) {
            endTask()
            showCaptionForAWhile("i need microphone access to hear you. open the swoop app to turn it on, or tap me to type.")
            return
        }
        if (!voiceInput.isSpeechRecognitionAvailable) {
            endTask()
            showCaptionForAWhile("this phone has no speech recognizer i can use. tap me to type instead.")
            return
        }
        buddyVoiceState = BuddyVoiceState.Listening
        voiceInput.startHoldToTalk()
    }

    private fun handleHoldToTalkReleased() {
        if (buddyVoiceState != BuddyVoiceState.Listening) return
        buddyVoiceState = BuddyVoiceState.Thinking
        launchSteps {
            val spokenRequest = voiceInput.finishHoldToTalk()
            if (spokenRequest.isBlank()) {
                // The cursor already left its step, so there is nothing to carry on from.
                endTask()
                buddyVoiceState = BuddyVoiceState.Idle
                showCaptionForAWhile("i didn't catch that. hold me while you talk, or tap me to type.")
                return@launchSteps
            }
            runSteps(firstStepFor(spokenRequest))
        }
    }

    private fun handleBubbleQuickTap() {
        val swoopIsBusy = buddyVoiceState != BuddyVoiceState.Idle
        val cursorIsOut = cursorOverlayView?.isPointing == true
        when {
            // Tapping a talking, thinking, guiding or working Swoop means "stop".
            swoopIsBusy || cursorIsOut || activeTask != null -> stopCurrentWork(endTask = true)
            typeQuestionPanel.isShowing -> typeQuestionPanel.dismiss()
            else -> {
                cursorOverlayView?.hideCaption()
                typeQuestionPanel.show(::askSwoop)
            }
        }
    }

    /**
     * The user touched somewhere else on the phone. In a guided task that
     * means they did the step; while Swoop is acting it means they're taking
     * over; otherwise a cursor that is still out flies home.
     */
    private fun handleTouchOutsideBubble() {
        if (SystemClock.uptimeMillis() < ignoreOutsideTouchesUntilUptimeMillis) return
        val task = activeTask
        when {
            task != null && task.isWaitingForUserTouch && buddyVoiceState != BuddyVoiceState.Thinking ->
                lookAgainAfterUserTouch(task)

            task != null && task.actionCount > 0 && !task.isWaitingForUserTouch -> {
                stopCurrentWork(endTask = true)
                showCaptionForAWhile("okay, it's all yours.", visibleMillis = 2_500)
            }

            cursorOverlayView?.isPointing == true && buddyVoiceState != BuddyVoiceState.Thinking -> {
                returnCursorToBubble()
                if (buddyVoiceState == BuddyVoiceState.Idle) cursorOverlayView?.hideCaption()
            }
        }
    }

    /**
     * Always listening: show what Swoop is hearing while it's idle. "Stop" waits for the
     * finished sentence, because a partial "stop" may still become "stop the timer".
     */
    private fun handlePartialTranscript(partialTranscript: String) {
        if (activeTask == null && buddyVoiceState == BuddyVoiceState.Idle && !typeQuestionPanel.isShowing) {
            showCaptionForAWhile(HeardSpeech.withoutWakeWord(partialTranscript), visibleMillis = 2_000)
        }
    }

    /** Always listening: the user finished a sentence. No "hey swoop" needed, but it's fine to say it. */
    private fun handleUtteranceHeard(heardSentence: String) {
        val request = HeardSpeech.withoutWakeWord(heardSentence)
        val task = activeTask
        when {
            HeardSpeech.isStopRequest(heardSentence) -> if (swoopHasSomethingToStop()) stopBecauseUserSaidSo()
            request.isBlank() -> if (HeardSpeech.startsWithWakeWord(heardSentence)) {
                showCaptionForAWhile("i'm listening.", visibleMillis = 2_500)
            }
            // They're typing a question; whatever was said nearby isn't it.
            typeQuestionPanel.isShowing -> Unit
            // Swoop is in the middle of a step: pass this along with the next one instead of dropping that step.
            task != null && buddyVoiceState == BuddyVoiceState.Thinking -> {
                task.feedbackDuringTask += request
                task.feedbackNotYetSent += request
            }

            else -> askSwoop(request)
        }
    }

    private fun swoopHasSomethingToStop(): Boolean =
        activeTask != null || buddyVoiceState != BuddyVoiceState.Idle || cursorOverlayView?.isPointing == true

    private fun stopBecauseUserSaidSo() {
        stopCurrentWork(endTask = true)
        showCaptionForAWhile("okay, stopped.", visibleMillis = 2_000)
    }

    // endregion

    // region Tasks

    /** A typed or spoken request: starts a task, or is feedback on the one in progress. */
    private fun askSwoop(userRequest: String) {
        launchSteps { runSteps(firstStepFor(userRequest)) }
    }

    private fun firstStepFor(userRequest: String): StepRequest {
        val ongoingTask = activeTask
        if (ongoingTask == null) {
            activeTask = SwoopTask(goal = userRequest)
            return StepRequest(messageForAi = userRequest, rememberedUserText = userRequest)
        }
        ongoingTask.feedbackDuringTask += userRequest
        return StepRequest(
            messageForAi = CompanionPrompt.feedbackDuringTaskMessage(
                goal = ongoingTask.goal,
                finishedStepCount = ongoingTask.finishedStepCount,
                userFeedback = userRequest,
            ),
            rememberedUserText = userRequest,
        )
    }

    private fun lookAgainAfterUserTouch(task: SwoopTask) {
        // Stop talking about the step they already did. stopSpeaking() runs its
        // finish callback right away, so the idle timeout it arms is cancelled after it.
        swoopVoice.stopSpeaking()
        taskIdleTimeoutJob?.cancel()
        pendingCaptionHideJob?.cancel()
        cursorOverlayView?.hideCaption()
        returnCursorToBubble()
        task.finishedStepCount += 1
        task.isWaitingForUserTouch = false
        buddyVoiceState = BuddyVoiceState.Thinking

        launchSteps {
            // The touch is reported as the finger goes down: give the app time to react to it.
            delay(USER_TOUCH_REACTION_MILLIS)
            // Built after the wait, so it includes anything the user said meanwhile.
            val nextStepMessage = CompanionPrompt.nextStepAfterUserTouchMessage(
                goal = task.goal,
                finishedStepCount = task.finishedStepCount,
                feedbackDuringTask = task.feedbackDuringTask,
            )
            runSteps(StepRequest(nextStepMessage, nextStepMessage, STEP_SCREEN_SETTLE_MAXIMUM_MILLIS))
        }
    }

    /** Only one line of work at a time: a newer request replaces an unfinished one. */
    private fun launchSteps(steps: suspend () -> Unit) {
        currentStepsJob?.cancel()
        currentStepsJob = serviceScope.launch { steps() }
    }

    /** Runs a step and every step that follows on its own, until Swoop waits for the user or the task ends. */
    private suspend fun runSteps(firstStep: StepRequest) {
        var nextStep: StepRequest? = firstStep
        while (nextStep != null) nextStep = runStep(nextStep)
    }

    /**
     * Hide Swoop -> grab one screen frame -> ask the AI -> point, act or
     * answer. Returns the next step when Swoop should keep going by itself.
     */
    private suspend fun runStep(step: StepRequest): StepRequest? {
        buddyVoiceState = BuddyVoiceState.Thinking
        pendingCaptionHideJob?.cancel()
        taskIdleTimeoutJob?.cancel()
        val task = activeTask
        val activeScreenCaptureSession = screenCaptureSession
        if (task == null || activeScreenCaptureSession == null) {
            buddyVoiceState = BuddyVoiceState.Idle
            return null
        }
        val wasWaitingForUserTouch = task.isWaitingForUserTouch
        task.isWaitingForUserTouch = false
        task.feedbackNotYetSent.clear()

        val aiEndpointSettings = swoopSettings.loadAiEndpointSettings()
        if (!aiEndpointSettings.isComplete) {
            endTask()
            buddyVoiceState = BuddyVoiceState.Idle
            showCaptionForAWhile("i don't have an ai to think with yet. open the swoop app and add one under \"your ai\".")
            return null
        }

        return try {
            val capturedScreenFrame = captureScreenWithoutSwoop(activeScreenCaptureSession, step.maximumScreenSettleWaitMillis)
            Log.i(
                LOG_TAG,
                "Asking ${aiEndpointSettings.modelName} with a " +
                    "${capturedScreenFrame.screenshotWidthInPixels}x${capturedScreenFrame.screenshotHeightInPixels} screenshot",
            )
            val fullModelReplyText = visionChatClient.askAboutScreenshot(
                aiEndpointSettings = aiEndpointSettings,
                systemPrompt = CompanionPrompt.systemPrompt(
                    canActOnScreen = SwoopAccessibilityService.connectedService != null,
                    isAlwaysListening = shouldAlwaysListen(),
                ),
                conversationHistory = conversationHistory.toList(),
                screenshotJpegBytes = capturedScreenFrame.jpegBytes,
                screenshotWidthInPixels = capturedScreenFrame.screenshotWidthInPixels,
                screenshotHeightInPixels = capturedScreenFrame.screenshotHeightInPixels,
                userQuestion = step.messageForAi,
            )
            val swoopReply = SwoopReplyParser.parse(fullModelReplyText)
            Log.i(LOG_TAG, "Reply: ${swoopReply.action}")
            respondTo(swoopReply, capturedScreenFrame, step, task, wasWaitingForUserTouch)
        } catch (cancellationException: CancellationException) {
            throw cancellationException
        } catch (stepException: Exception) {
            Log.w(LOG_TAG, "Step failed", stepException)
            endTask()
            buddyVoiceState = BuddyVoiceState.Idle
            returnCursorToBubble()
            showCaptionForAWhile(friendlyErrorCaption(stepException), visibleMillis = 6_000)
            null
        }
    }

    private suspend fun respondTo(
        swoopReply: SwoopReply,
        capturedScreenFrame: CapturedScreenFrame,
        step: StepRequest,
        task: SwoopTask,
        wasWaitingForUserTouch: Boolean,
    ): StepRequest? {
        val action = swoopReply.action
        if (action == SwoopAction.Ignore) {
            buddyVoiceState = BuddyVoiceState.Idle
            if (wasWaitingForUserTouch) {
                // Overheard chatter in the middle of a guided task: keep waiting for the user's tap.
                task.isWaitingForUserTouch = true
                armTaskIdleTimeout()
            } else {
                // The "request" that started this task was only chatter.
                endTask()
            }
            return null
        }

        // Mid-task, a reply that describes an action but forgot its tag gets one more chance.
        if (action == SwoopAction.Nothing && !swoopReply.endsWithTag && task.actionCount > 0 && !step.isMissingTagRetry) {
            Log.i(LOG_TAG, "Reply had no tag; asking again")
            val retryMessage = CompanionPrompt.missingTagMessage(task.goal, swoopReply.spokenText)
            return StepRequest(retryMessage, retryMessage, STEP_SCREEN_SETTLE_MAXIMUM_MILLIS, isMissingTagRetry = true)
        }

        val replyText = swoopReply.spokenText.ifBlank {
            when (action) {
                is SwoopAction.Point -> action.label?.let { "right here, the $it." } ?: "right here."
                SwoopAction.Done -> "all done."
                SwoopAction.Nothing -> "hmm, i'm not sure."
                else -> "on it."
            }
        }
        // Text-only history of the last ten exchanges, like Clicky's Mac app, but with the tags kept:
        // models copy the format of their own earlier replies, and without tags they stop acting.
        conversationHistory.addLast(ConversationExchange(step.rememberedUserText, swoopReply.replyForHistory.ifBlank { replyText }))
        while (conversationHistory.size > MAXIMUM_REMEMBERED_EXCHANGES) conversationHistory.removeFirst()

        if (action is SwoopAction.DeviceAction) return actAndPrepareNextStep(action, replyText, capturedScreenFrame, task)

        // A point, an answer, or done. The user said something while this step was
        // being worked out: answer that before waiting or finishing.
        if (task.feedbackNotYetSent.isNotEmpty()) return feedbackStep(task)
        if (action is SwoopAction.Point) {
            pointAndWaitForUserTouch(action, replyText, capturedScreenFrame, task)
        } else {
            finishTask(replyText)
        }
        return null
    }

    private fun feedbackStep(task: SwoopTask): StepRequest {
        val unsentFeedback = task.feedbackNotYetSent.joinToString("; ")
        task.feedbackNotYetSent.clear()
        return StepRequest(
            messageForAi = CompanionPrompt.feedbackDuringTaskMessage(task.goal, task.finishedStepCount, unsentFeedback),
            rememberedUserText = unsentFeedback,
        )
    }

    private fun pointAndWaitForUserTouch(
        point: SwoopAction.Point,
        replyText: String,
        capturedScreenFrame: CapturedScreenFrame,
        task: SwoopTask,
    ) {
        buddyBubbleView?.isCursorAwayPointing = true
        cursorOverlayView?.flyCursorToTarget(
            bubbleCenterScreenPoint = bubbleCenterOnScreen(),
            targetScreenPoint = screenPointFor(point.coordinate, capturedScreenFrame),
            elementLabel = point.label,
        )
        task.isWaitingForUserTouch = true
        speak(replyText) {
            // The caption is this step's instruction: keep it up until they do it.
            if (activeTask === task) armTaskIdleTimeout()
        }
    }

    private fun finishTask(replyText: String) {
        endTask()
        returnCursorToBubble()
        speak(replyText) { scheduleCaptionHide(afterMillis = 3_000) }
    }

    /** Does what the AI asked for, then returns the step that looks at the result. */
    private suspend fun actAndPrepareNextStep(
        action: SwoopAction.DeviceAction,
        replyText: String,
        capturedScreenFrame: CapturedScreenFrame,
        task: SwoopTask,
    ): StepRequest? {
        val accessibilityService = SwoopAccessibilityService.connectedService
        if (accessibilityService == null) {
            finishTask("i can't tap for you yet. switch on \"tap for you\" in the swoop app and i'll do it myself.")
            return null
        }
        if (task.actionCount >= MAXIMUM_ACTIONS_PER_TASK) {
            finishTask("that's taken a lot of steps, so i'm stopping here. tell me how you'd like to carry on.")
            return null
        }
        task.actionCount += 1

        // Shown, not spoken: the user watches it happen.
        cursorOverlayView?.showCaption(replyText)
        val actionReport = carryOut(action, accessibilityService, capturedScreenFrame)
        Log.i(LOG_TAG, "Did: $actionReport")
        task.finishedStepCount += 1

        // Give the app a moment to start reacting; the next screenshot then waits for it to settle.
        delay(AFTER_ACTION_REACTION_MILLIS)
        val nextStepMessage = CompanionPrompt.nextStepAfterActionMessage(
            goal = task.goal,
            finishedStepCount = task.finishedStepCount,
            actionReport = actionReport,
            feedbackDuringTask = task.feedbackDuringTask,
        )
        return StepRequest(nextStepMessage, nextStepMessage, STEP_SCREEN_SETTLE_MAXIMUM_MILLIS)
    }

    /** Performs [action] and describes what happened, for the AI's next look at the screen. */
    private suspend fun carryOut(
        action: SwoopAction.DeviceAction,
        accessibilityService: SwoopAccessibilityService,
        capturedScreenFrame: CapturedScreenFrame,
    ): String = when (action) {
        is SwoopAction.Tap -> {
            val tapPoint = screenPointFor(action.coordinate, capturedScreenFrame)
            flyCursorQuicklyTo(tapPoint, action.label)
            val targetName = action.label?.let { "\"$it\"" } ?: "the spot you chose"
            if (gestureAsSwoop { accessibilityService.tap(tapPoint) }) {
                "you tapped $targetName"
            } else {
                "your tap on $targetName didn't go through"
            }
        }

        is SwoopAction.Type -> {
            val fieldPoint = screenPointFor(action.fieldCoordinate, capturedScreenFrame)
            flyCursorQuicklyTo(fieldPoint, "typing")
            val typingResult = if (gestureAsSwoop { accessibilityService.tap(fieldPoint) }) {
                accessibilityService.typeIntoFocusedField(action.text, action.pressEnter)
            } else {
                SwoopAccessibilityService.TypingResult.NoTextField
            }
            when (typingResult) {
                SwoopAccessibilityService.TypingResult.NoTextField ->
                    "you tried to type \"${action.text}\", but no text field took it"
                SwoopAccessibilityService.TypingResult.PasswordField ->
                    "that's a password field, so you didn't type into it. ask the user to type it themselves"
                SwoopAccessibilityService.TypingResult.Typed ->
                    if (action.pressEnter) "you typed \"${action.text}\" and pressed enter" else "you typed \"${action.text}\""
            }
        }

        is SwoopAction.Scroll -> {
            val directionName = action.direction.name.lowercase()
            if (gestureAsSwoop { accessibilityService.scroll(action.direction) }) {
                "you scrolled $directionName"
            } else {
                "your scroll $directionName didn't go through"
            }
        }

        is SwoopAction.OpenApp -> appLauncher.open(action.appName)
            ?.let { openedApp -> "you opened ${openedApp.label}" }
            ?: "there's no app called \"${action.appName}\" on this phone"

        SwoopAction.Back -> if (accessibilityService.goBack()) "you went back" else "going back didn't work"
        SwoopAction.Home -> if (accessibilityService.goHome()) "you went to the home screen" else "going home didn't work"
        SwoopAction.Wait -> {
            delay(LOADING_SCREEN_WAIT_MILLIS)
            "you waited a moment for the screen to load"
        }
    }

    /**
     * Runs one of Swoop's own touch gestures. The bubble steps aside so the
     * gesture can't land on it, and the touch isn't mistaken for the user
     * taking over.
     */
    private suspend fun gestureAsSwoop(gesture: suspend () -> Boolean): Boolean {
        ignoreOutsideTouchesUntilUptimeMillis = Long.MAX_VALUE
        setBubbleTouchable(false)
        try {
            // Let the window change reach the input system before the gesture starts.
            delay(BUBBLE_STEP_ASIDE_MILLIS)
            return gesture()
        } finally {
            ignoreOutsideTouchesUntilUptimeMillis = SystemClock.uptimeMillis() + OWN_GESTURE_ECHO_MILLIS
            setBubbleTouchable(true)
        }
    }

    private suspend fun flyCursorQuicklyTo(targetScreenPoint: PointF, label: String?) {
        val overlayView = cursorOverlayView ?: return
        buddyBubbleView?.isCursorAwayPointing = true
        // A newer flight cancels this one without landing, so don't wait for it forever.
        withTimeoutOrNull(CURSOR_FLIGHT_TIMEOUT_MILLIS) {
            suspendCancellableCoroutine { continuation ->
                overlayView.flyCursorToTarget(
                    bubbleCenterScreenPoint = bubbleCenterOnScreen(),
                    targetScreenPoint = targetScreenPoint,
                    elementLabel = label,
                    isQuick = true,
                ) { if (continuation.isActive) continuation.resume(Unit) }
            }
        }
    }

    private fun screenPointFor(coordinate: ScreenshotPixelCoordinate, capturedScreenFrame: CapturedScreenFrame): PointF {
        val screenPoint = ScreenshotToScreenCoordinateMapper.mapToScreen(
            screenshotCoordinate = coordinate,
            screenshotWidthInPixels = capturedScreenFrame.screenshotWidthInPixels,
            screenshotHeightInPixels = capturedScreenFrame.screenshotHeightInPixels,
            screenWidthInPixels = capturedScreenFrame.screenWidthInPixels,
            screenHeightInPixels = capturedScreenFrame.screenHeightInPixels,
        )
        return PointF(screenPoint.x, screenPoint.y)
    }

    /**
     * Swoop's own windows would show up in the screenshot (and confuse the
     * AI), so they are hidden for the instant the frame is taken.
     */
    private suspend fun captureScreenWithoutSwoop(
        activeScreenCaptureSession: ScreenCaptureSession,
        maximumScreenSettleWaitMillis: Long,
    ): CapturedScreenFrame {
        buddyBubbleView?.visibility = View.INVISIBLE
        cursorOverlayView?.visibility = View.INVISIBLE
        // Let the hide reach the screen; captureFrame then waits for the screen to settle.
        delay(SCREEN_SETTLE_MILLIS)
        val swoopHiddenSinceUptimeMillis = SystemClock.uptimeMillis()
        try {
            return activeScreenCaptureSession.captureFrame(
                notBeforeUptimeMillis = swoopHiddenSinceUptimeMillis,
                maximumWaitMillis = maximumScreenSettleWaitMillis,
            )
        } finally {
            buddyBubbleView?.visibility = View.VISIBLE
            cursorOverlayView?.visibility = View.VISIBLE
        }
    }

    private fun friendlyErrorCaption(stepException: Exception): String = when (stepException) {
        is UnknownHostException -> "i couldn't reach your ai. is the phone online, and is the endpoint address right?"
        is SocketTimeoutException -> "your ai took too long to answer. try again, or pick a faster model."
        is VisionChatException -> "that didn't work: ${stepException.message?.take(160)}"
        else -> "something went wrong while i was thinking. try again?"
    }

    private fun endTask() {
        activeTask = null
        taskIdleTimeoutJob?.cancel()
        taskIdleTimeoutJob = null
    }

    /** A guided task nobody touches for a while is over: the cursor shouldn't hover forever. */
    private fun armTaskIdleTimeout() {
        taskIdleTimeoutJob?.cancel()
        taskIdleTimeoutJob = serviceScope.launch {
            delay(TASK_IDLE_TIMEOUT_MILLIS)
            endTask()
            cursorOverlayView?.hideCaption()
            returnCursorToBubble()
        }
    }

    private fun stopCurrentWork(endTask: Boolean) {
        // End the task first: stopSpeaking() runs the reply's finish callback, which looks at it.
        if (endTask) endTask()
        currentStepsJob?.cancel()
        currentStepsJob = null
        voiceInput.cancelHoldToTalk()
        swoopVoice.stopSpeaking()
        pendingCaptionHideJob?.cancel()
        taskIdleTimeoutJob?.cancel()
        setBubbleTouchable(true)
        ignoreOutsideTouchesUntilUptimeMillis = 0L
        cursorOverlayView?.hideCaption()
        returnCursorToBubble()
        buddyVoiceState = BuddyVoiceState.Idle
    }

    // endregion

    // region Speech, caption and cursor

    /** Speaks and captions [replyText]. Listening pauses meanwhile so Swoop doesn't hear itself. */
    private fun speak(replyText: String, onFinished: () -> Unit) {
        buddyVoiceState = BuddyVoiceState.Speaking
        cursorOverlayView?.showCaption(replyText)
        voiceInput.pauseWhileSwoopSpeaks()
        swoopVoice.speak(replyText) {
            voiceInput.resumeAfterSwoopSpoke()
            buddyVoiceState = BuddyVoiceState.Idle
            onFinished()
        }
    }

    private fun returnCursorToBubble() {
        val overlayView = cursorOverlayView ?: return
        if (!overlayView.isPointing) return
        overlayView.flyCursorBackToBubble(bubbleCenterOnScreen()) {
            buddyBubbleView?.isCursorAwayPointing = false
        }
    }

    private fun showCaptionForAWhile(captionText: String, visibleMillis: Long = 4_500) {
        cursorOverlayView?.showCaption(captionText)
        scheduleCaptionHide(visibleMillis)
    }

    private fun scheduleCaptionHide(afterMillis: Long) {
        pendingCaptionHideJob?.cancel()
        pendingCaptionHideJob = serviceScope.launch {
            delay(afterMillis)
            cursorOverlayView?.hideCaption()
        }
    }

    // endregion

    // region Foreground notification

    private fun startForegroundWithNotification() {
        val notificationManager = getSystemService(NotificationManager::class.java)
        notificationManager.createNotificationChannel(
            NotificationChannel(
                NOTIFICATION_CHANNEL_ID,
                getString(R.string.notification_channel_name),
                NotificationManager.IMPORTANCE_LOW,
            ),
        )

        val openAppPendingIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val stopSwoopPendingIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, SwoopOverlayService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val notificationText = getString(
            if (shouldAlwaysListen()) R.string.notification_text_always_listening else R.string.notification_text,
        )
        val ongoingNotification = Notification.Builder(this, NOTIFICATION_CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(getString(R.string.notification_title))
            .setContentText(notificationText)
            .setContentIntent(openAppPendingIntent)
            .setOngoing(true)
            .addAction(
                Notification.Action.Builder(null, getString(R.string.notification_stop), stopSwoopPendingIntent).build(),
            )
            .build()

        // The microphone type may only be claimed once the user has granted the microphone.
        val foregroundServiceTypes = ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION or
            (if (microphoneIsGranted()) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0)
        startForeground(NOTIFICATION_ID, ongoingNotification, foregroundServiceTypes)
    }

    // endregion

    override fun onDestroy() {
        mutableIsRunning.value = false
        serviceScope.cancel()
        stopObservingAlwaysListening?.invoke()
        voiceInput.destroy()
        swoopVoice.shutdown()
        removeOverlayWindows()
        screenCaptureSession?.stop()
        screenCaptureSession = null
        super.onDestroy()
    }

    /** Something the user asked for, followed step by step until it's done. */
    private class SwoopTask(val goal: String) {
        var finishedStepCount = 0
        /** Actions Swoop did itself (taps, typing, ...), as opposed to steps the user tapped. */
        var actionCount = 0
        /** True while Swoop points and waits for the user to tap; false while it works. */
        var isWaitingForUserTouch = false
        val feedbackDuringTask = mutableListOf<String>()
        /** Said while a step was already on its way to the AI. */
        val feedbackNotYetSent = mutableListOf<String>()
    }

    /** One look at the screen: what to tell the AI, and what the conversation history keeps of it. */
    private data class StepRequest(
        val messageForAi: String,
        val rememberedUserText: String,
        val maximumScreenSettleWaitMillis: Long = FIRST_STEP_SCREEN_SETTLE_MAXIMUM_MILLIS,
        val isMissingTagRetry: Boolean = false,
    )

    companion object {
        private const val LOG_TAG = "Swoop"
        private const val ACTION_START = "dev.swoop.android.action.START"
        private const val ACTION_STOP = "dev.swoop.android.action.STOP"
        private const val EXTRA_PROJECTION_RESULT_CODE = "projection_result_code"
        private const val EXTRA_PROJECTION_RESULT_DATA = "projection_result_data"
        private const val NOTIFICATION_CHANNEL_ID = "swoop_running"
        private const val NOTIFICATION_ID = 1
        private const val MAXIMUM_REMEMBERED_EXCHANGES = 10
        private const val SCREEN_SETTLE_MILLIS = 60L
        private const val FIRST_STEP_SCREEN_SETTLE_MAXIMUM_MILLIS = 1_200L
        // After a tap the app may open a new screen, which takes longer to settle.
        private const val STEP_SCREEN_SETTLE_MAXIMUM_MILLIS = 2_000L
        private const val USER_TOUCH_REACTION_MILLIS = 450L
        private const val AFTER_ACTION_REACTION_MILLIS = 250L
        private const val LOADING_SCREEN_WAIT_MILLIS = 1_500L
        private const val TASK_IDLE_TIMEOUT_MILLIS = 120_000L
        // A loop guard: every action is another AI request, and a confused model could otherwise go on forever.
        private const val MAXIMUM_ACTIONS_PER_TASK = 30
        private const val BUBBLE_STEP_ASIDE_MILLIS = 32L
        private const val OWN_GESTURE_ECHO_MILLIS = 400L
        private const val CURSOR_FLIGHT_TIMEOUT_MILLIS = 1_000L

        private val mutableIsRunning = MutableStateFlow(false)

        /** Whether Swoop is currently on, for the setup screen's start/stop button. */
        val isRunning: StateFlow<Boolean> = mutableIsRunning.asStateFlow()

        /** Starts Swoop with the screen-sharing consent the user just gave. */
        fun start(context: Context, projectionResultCode: Int, projectionResultData: Intent) {
            val startIntent = Intent(context, SwoopOverlayService::class.java)
                .setAction(ACTION_START)
                .putExtra(EXTRA_PROJECTION_RESULT_CODE, projectionResultCode)
                .putExtra(EXTRA_PROJECTION_RESULT_DATA, projectionResultData)
            context.startForegroundService(startIntent)
        }

        fun stop(context: Context) {
            context.startService(Intent(context, SwoopOverlayService::class.java).setAction(ACTION_STOP))
        }
    }
}
