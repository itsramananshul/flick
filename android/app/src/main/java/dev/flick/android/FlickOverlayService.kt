package dev.flick.android

import android.Manifest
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
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.flow.takeWhile
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import dev.flick.android.link.LinkDiscovery
import dev.flick.android.link.LinkNode
import dev.flick.android.link.LinkStore

/**
 * Flick's brain while it is switched on. It is the Android counterpart of
 * Clicky's Mac app's CompanionManager: it owns the bubble, the cursor overlay,
 * screen sharing, voice in and out, and the conversation, and runs the
 * listen -> screenshot -> AI -> point or act + speak loop.
 *
 * Everything the user asks starts a task, and a task doesn't stop after one
 * step. Each step is a turn on Freefall's model: one screenshot plus the
 * element table, and a streamed reply whose command lines run as they
 * arrive (see [StreamingReplyParser] and [PhoneCommandRunner]). When the AI points,
 * Flick waits for the user to tap, then looks again. When it acts and "tap
 * for you" is on, Flick does it and looks again straight away. The task ends
 * when the AI writes done and the screen backs that up, when it has nothing
 * more to show, when the user taps the bubble or says "stop", when the user
 * grabs the phone while Flick is acting, when Flick is stuck repeating
 * itself, or when a guided task sits untouched for a while.
 *
 * It runs as a foreground service because Android only allows screen sharing
 * and background microphone use from one, with a visible notification.
 */
class FlickOverlayService : Service() {

    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    /** True while the type box or the confirmation stands in for the Strip. */
    private var panelIsStandingIn = false
    /** A display-bound context for the overlay windows: a Service's own context isn't a visual one. */
    private lateinit var overlayContext: Context
    private lateinit var windowManager: WindowManager
    private lateinit var flickSettings: FlickSettings
    private lateinit var flickVoice: FlickVoice
    private lateinit var voiceInput: VoiceInput
    private lateinit var typeQuestionPanel: TypeQuestionPanel
    private lateinit var actionConfirmationPanel: ActionConfirmationPanel
    private lateinit var appLauncher: AppLauncher
    private val visionChatClient = VisionChatClient()

    private var screenCaptureSession: ScreenCaptureSession? = null
    private var cursorOverlayView: CursorOverlayView? = null
    private var cursorOverlayLayoutParams: WindowManager.LayoutParams? = null
    private var buddyBubbleView: FlickStripView? = null
    private var buddyBubbleLayoutParams: WindowManager.LayoutParams? = null
    private var stopObservingAlwaysListening: (() -> Unit)? = null

    private var currentStepsJob: Job? = null
    private var pendingCaptionHideJob: Job? = null
    private var taskIdleTimeoutJob: Job? = null
    private val conversationHistory = ArrayDeque<ConversationExchange>()
    private var activeTask: FlickTask? = null
    private val voiceTurns = VoiceTurns()
    /** Touches Flick itself injects also reach the bubble as "outside" touches; this filters them out. */
    private var ignoreOutsideTouchesUntilUptimeMillis = 0L

    /** Flick Link: tasks to and from paired computers (docs/link.md). */
    private lateinit var linkNode: LinkNode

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
        flickSettings = FlickSettings(this)
        flickVoice = FlickVoice(this)
        voiceInput = VoiceInput(
            context = this,
            scope = serviceScope,
            onSpeechStarted = { echoCancelled ->
                if (!typeQuestionPanel.isShowing) {
                    applyVoiceAction(voiceTurns.onset(echoCancelled, SystemClock.uptimeMillis()))
                }
            },
            onUnavailable = { showCaptionForAWhile("Voice unavailable. Tap the Strip to type.") },
            onMicrophoneLevelChanged = { microphoneLevel -> buddyBubbleView?.updateMicrophoneLevel(microphoneLevel) },
            onPartialTranscript = { handleSpeech(it, final = false) },
            onUtteranceHeard = { handleSpeech(it, final = true) },
            stopsNow = { voiceTurns.stopsNow(it, SystemClock.uptimeMillis()) },
            isEcho = { voiceTurns.isEcho(it, SystemClock.uptimeMillis()) },
        )
        // Each takes the Strip's place while it's open: one Flick thing at the top.
        typeQuestionPanel = TypeQuestionPanel(overlayContext, windowManager, ::setStripStandingIn)
        actionConfirmationPanel = ActionConfirmationPanel(overlayContext, windowManager, ::setStripStandingIn)
        appLauncher = AppLauncher(this)
        linkNode = LinkNode(LinkStore(this), LinkDiscovery(this), serviceScope, linkHost)
        // Flick's own app is the control while it's open: the Strip would only cover its header.
        serviceScope.launch { mutableFlickAppIsInFront.collect { applyStripVisibility() } }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_START) startFlick(intent) else stopSelf()
        return START_NOT_STICKY
    }

    private fun startFlick(startIntent: Intent) {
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
            // The consent was already used or was refused: Flick can't see, so don't pretend to be on.
            Log.w(LOG_TAG, "Screen-sharing consent was not usable")
            stopSelf()
            return
        }
        screenCaptureSession = ScreenCaptureSession(overlayContext, mediaProjection) {
            // The user stopped sharing from the status bar, or the system ended it: Flick can't see, so turn off.
            serviceScope.launch { stopSelf() }
        }.also { it.start() }

        if (buddyBubbleView == null) addOverlayWindows()
        mutableIsRunning.value = true
        linkNode.start()

        voiceInput.setAlwaysListening(shouldAlwaysListen())
        if (stopObservingAlwaysListening == null) {
            stopObservingAlwaysListening = flickSettings.observeAlwaysListening {
                voiceTurns.resetInput()
                voiceInput.setAlwaysListening(shouldAlwaysListen())
                startForegroundWithNotification()
            }
        }

        // Greets like Clicky's Mac buddy, and says how to talk to it.
        val greeting = if (shouldAlwaysListen()) {
            "hey! i'm flick. just talk to me, or tap me to type."
        } else {
            "hey! i'm flick. hold me to talk, or tap me to type."
        }
        showCaptionForAWhile(greeting, visibleMillis = 4_000)
    }

    private fun shouldAlwaysListen(): Boolean =
        flickSettings.isAlwaysListening && microphoneIsGranted() && voiceInput.canAlwaysListen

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
            // app underneath fully usable while Flick draws on top.
            alpha = maximumOverlayOpacityThatStillPassesTouches()
            title = "Flick cursor"
        }
        windowManager.addView(newCursorOverlayView, newCursorOverlayLayoutParams)
        cursorOverlayView = newCursorOverlayView
        cursorOverlayLayoutParams = newCursorOverlayLayoutParams

        val newFlickStripView = FlickStripView(
            context = overlayContext,
            onHoldToTalkStarted = ::handleHoldToTalkStarted,
            onHoldToTalkReleased = ::handleHoldToTalkReleased,
            onQuickTap = ::handleBubbleQuickTap,
            onSlideBy = { horizontalDeltaPixels -> moveBubbleBy(horizontalDeltaPixels, 0f) },
            onSlideFinished = ::saveStripPosition,
            onTouchOutsideStrip = ::handleTouchOutsideBubble,
        )
        val stripHeight = stripWindowHeight()
        val newBuddyBubbleLayoutParams = WindowManager.LayoutParams(
            dp(STRIP_WIDTH_DP).toInt(),
            stripHeight,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                // Lets Flick notice the user touching the phone: the next guided step, or taking over.
                WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            fitInsetsTypes = 0
            layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
            title = "Flick strip"
            moveToSavedBubblePosition(this)
        }
        windowManager.addView(newFlickStripView, newBuddyBubbleLayoutParams)
        buddyBubbleView = newFlickStripView
        applyStripVisibility()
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
        actionConfirmationPanel.dismiss()
        buddyBubbleView?.let { windowManager.removeView(it) }
        cursorOverlayView?.let { windowManager.removeView(it) }
        buddyBubbleView = null
        cursorOverlayView = null
    }

    /** While Flick taps by itself, the bubble lets touches through so a tap can never land on it. */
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

    /**
     * The Strip sits just under the status bar, top centre. (Android hands
     * touches in the status bar itself to the system, so it can't live there.)
     */
    private fun stripWindowHeight(): Int = dp(STRIP_HEIGHT_DP).toInt()

    private fun statusBarHeight(): Int {
        val statusBarHeightId = resources.getIdentifier("status_bar_height", "dimen", "android")
        return if (statusBarHeightId > 0) resources.getDimensionPixelSize(statusBarHeightId) else 0
    }

    /** Top edge, at its saved place along it (centred by default). */
    private fun moveToSavedBubblePosition(bubbleLayoutParams: WindowManager.LayoutParams) {
        val screenWidth = windowManager.maximumWindowMetrics.bounds.width()
        val freeWidth = (screenWidth - bubbleLayoutParams.width).coerceAtLeast(0)
        bubbleLayoutParams.x = (freeWidth * flickSettings.savedStripHorizontalPositionFraction).toInt()
        bubbleLayoutParams.y = statusBarHeight() + dp(4f).toInt()
    }

    private fun moveBubbleBy(horizontalDeltaPixels: Float, @Suppress("UNUSED_PARAMETER") verticalDeltaPixels: Float) {
        val bubbleView = buddyBubbleView ?: return
        val bubbleLayoutParams = buddyBubbleLayoutParams ?: return
        val screenBounds = windowManager.maximumWindowMetrics.bounds
        bubbleLayoutParams.x = (bubbleLayoutParams.x + horizontalDeltaPixels.toInt())
            .coerceIn(0, screenBounds.width() - bubbleLayoutParams.width)
        windowManager.updateViewLayout(bubbleView, bubbleLayoutParams)
    }

    private fun saveStripPosition() {
        val bubbleLayoutParams = buddyBubbleLayoutParams ?: return
        val screenWidth = windowManager.maximumWindowMetrics.bounds.width()
        val freeWidth = (screenWidth - bubbleLayoutParams.width).coerceAtLeast(1)
        flickSettings.savedStripHorizontalPositionFraction = bubbleLayoutParams.x.toFloat() / freeWidth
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
        voiceTurns.resetInput()
        // Talking in the middle of a task is feedback on it, so the task stays.
        stopCurrentWork(endTask = false)
        typeQuestionPanel.dismiss()

        if (!microphoneIsGranted()) {
            endTask()
            showCaptionForAWhile("i need microphone access to hear you. open the flick app to turn it on, or tap me to type.")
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
            buddyVoiceState = BuddyVoiceState.Idle
            handleSpeech(spokenRequest, final = true, pushToTalk = true)
        }
    }

    private fun handleBubbleQuickTap() {
        val flickIsBusy = buddyVoiceState != BuddyVoiceState.Idle
        val cursorIsOut = cursorOverlayView?.isPointing == true
        when {
            // Tapping a talking, thinking, guiding or working Flick means "stop".
            flickIsBusy || cursorIsOut || activeTask != null -> stopCurrentWork(endTask = true)
            typeQuestionPanel.isShowing -> typeQuestionPanel.dismiss()
            else -> {
                hideStatusLine()
                typeQuestionPanel.show(::askFlick)
            }
        }
    }

    /**
     * The user touched somewhere else on the phone. In a guided task that
     * means they did the step; while Flick is acting it means they're taking
     * over; otherwise a cursor that is still out flies home.
     */
    private fun handleTouchOutsideBubble() {
        if (SystemClock.uptimeMillis() < ignoreOutsideTouchesUntilUptimeMillis) return
        // Touches on the confirmation card answer it; they aren't the user taking over.
        if (actionConfirmationPanel.isShowing) return
        val task = activeTask
        when {
            task != null && task.isWaitingForUserTouch && buddyVoiceState != BuddyVoiceState.Thinking ->
                lookAgainAfterUserTouch(task)

            task != null && task.actionCount > 0 && !task.isWaitingForUserTouch -> {
                Log.i(LOG_TAG, "The user touched the phone mid-task: handing it back")
                stopCurrentWork(endTask = true)
                showCaptionForAWhile("okay, it's all yours.", visibleMillis = 2_500)
            }

            cursorOverlayView?.isPointing == true && buddyVoiceState != BuddyVoiceState.Thinking -> {
                returnCursorToBubble()
                if (buddyVoiceState == BuddyVoiceState.Idle) hideStatusLine()
            }
        }
    }

    private fun handleSpeech(text: String, final: Boolean, pushToTalk: Boolean = false) {
        if (typeQuestionPanel.isShowing) return
        val action = voiceTurns.heard(text, final, activeTask != null, SystemClock.uptimeMillis(), pushToTalk)
        applyVoiceAction(action, pushToTalk)
    }

    private fun applyVoiceAction(action: VoiceTurns.Action, pushToTalk: Boolean = false) {
        when (action) {
            VoiceTurns.Action.Ignore -> Unit
            VoiceTurns.Action.CutSpeech -> flickVoice.stopSpeaking()
            VoiceTurns.Action.Stop -> if (pushToTalk || flickHasSomethingToStop()) stopBecauseUserSaidSo()
            VoiceTurns.Action.Acknowledge -> {
                flickVoice.stopSpeaking()
                showCaptionForAWhile("I'm listening.", visibleMillis = 2_500)
            }
            is VoiceTurns.Action.Listening -> {
                if (action.interruptStep) {
                    stopCurrentWork(endTask = false)
                    // Don't leave a suspended task forever if recognition fails.
                    armTaskIdleTimeout()
                } else if (buddyVoiceState == BuddyVoiceState.Speaking) {
                    flickVoice.stopSpeaking()
                }
                if (action.words.isNotBlank()) showCaptionForAWhile(action.words, visibleMillis = 2_000)
            }
            is VoiceTurns.Action.Steer -> {
                // Also covers recognizers that return a final without partials.
                stopCurrentWork(endTask = false)
                askFlick(action.request)
            }
            is VoiceTurns.Action.Start -> {
                flickVoice.stopSpeaking()
                askFlick(action.request)
            }
        }
    }

    private fun flickHasSomethingToStop(): Boolean =
        activeTask != null || buddyVoiceState != BuddyVoiceState.Idle || cursorOverlayView?.isPointing == true ||
            linkNode.isRelaying

    private fun stopBecauseUserSaidSo() {
        stopCurrentWork(endTask = true)
        linkNode.userStopped() // and the tasks this phone sent, wherever they run
        showCaptionForAWhile("okay, stopped.", visibleMillis = 2_000)
    }

    // endregion

    // region Tasks

    /** A typed or spoken request: starts a task, or is feedback on the one in progress. */
    private fun askFlick(userRequest: String) {
        // A new request may name another device ("on my Mac, ..."), or go to the default one.
        val request = if (activeTask == null) linkNode.route(userRequest) ?: return else userRequest
        launchSteps { runSteps(firstStepFor(request)) }
    }

    /** What Flick Link asks of this service. Called on the main thread. */
    private val linkHost = object : LinkNode.Host {
        override fun caption(text: String) = showCaptionForAWhile(text)
        override fun speak(text: String) =
            this@FlickOverlayService.speak(text) { scheduleCaptionHide(afterMillis = 3_000) }
        override suspend fun confirm(summary: String): Boolean = actionConfirmationPanel.askToConfirm(summary)
        override fun runHere(text: String): Boolean {
            if (activeTask != null) return false
            flickVoice.stopSpeaking()
            launchSteps { runSteps(firstStepFor(text)) }
            return true
        }
        override fun stopHere() {
            // Stopped from another device: end it here without sending the stop on again.
            stopCurrentWork(endTask = true)
            showCaptionForAWhile("okay, stopped.", visibleMillis = 2_000)
        }
    }

    private fun firstStepFor(userRequest: String): StepRequest {
        val ongoingTask = activeTask
        if (ongoingTask == null) {
            activeTask = FlickTask(goal = userRequest)
            return StepRequest(messageForAi = userRequest, rememberedUserText = userRequest)
        }
        ongoingTask.feedbackDuringTask += userRequest
        return StepRequest(
            messageForAi = CompanionPrompt.feedbackDuringTaskMessage(
                goal = ongoingTask.goal,
                finishedStepCount = ongoingTask.finishedStepCount,
                userFeedback = ongoingTask.feedbackDuringTask.joinToString("; "),
            ),
            rememberedUserText = userRequest,
        )
    }

    private fun lookAgainAfterUserTouch(task: FlickTask) {
        // Stop talking about the step they already did. stopSpeaking() runs its
        // finish callback right away, so the idle timeout it arms is cancelled after it.
        flickVoice.stopSpeaking()
        taskIdleTimeoutJob?.cancel()
        pendingCaptionHideJob?.cancel()
        hideStatusLine()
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
        // A hold result can synchronously start the next job. Publish this
        // one first so it cannot overwrite the replacement on return.
        val job = serviceScope.launch(start = CoroutineStart.LAZY) { steps() }
        currentStepsJob = job
        job.start()
    }

    /** Runs a step and every step that follows on its own, until Flick waits for the user or the task ends. */
    private suspend fun runSteps(firstStep: StepRequest) {
        var nextStep: StepRequest? = firstStep
        while (nextStep != null) nextStep = runStep(nextStep)
    }

    /**
     * One turn, like a Freefall planner turn: hide Flick -> grab one screen
     * frame and its element table -> stream the AI's reply and run each
     * command line the moment it is complete. Returns the next step when
     * Flick should keep going by itself.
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

        val aiEndpointSettings = flickSettings.loadAiEndpointSettings()
        if (!aiEndpointSettings.isComplete) {
            endTask()
            buddyVoiceState = BuddyVoiceState.Idle
            showCaptionForAWhile("i don't have an ai to think with yet. open the flick app and add one under \"your ai\".")
            return null
        }

        return try {
            val capturedScreenFrame = captureScreenWithoutFlick(activeScreenCaptureSession, step.maximumScreenSettleWaitMillis)
            val accessibilityService = FlickAccessibilityService.connectedService
            val elementSnapshot = accessibilityService?.readScreenElements(capturedScreenFrame.geometry, task.wantsKeyboardKeys)
            val turn = TaskTurn(
                TurnContext(capturedScreenFrame.geometry, elementSnapshot, task.declinedActions),
            )
            Log.i(
                LOG_TAG,
                "Asking ${aiEndpointSettings.modelName} with a ${capturedScreenFrame.geometry.screenshotWidth}x" +
                    "${capturedScreenFrame.geometry.screenshotHeight} screenshot and " +
                    "${elementSnapshot?.table?.elements?.size ?: 0} elements",
            )
            val turnRequest = ScreenTurnRequest(
                systemPrompt = CompanionPrompt.systemPrompt(
                    canActOnScreen = accessibilityService != null,
                    isAlwaysListening = shouldAlwaysListen(),
                    isFullAccess = flickSettings.isFullAccess,
                ),
                conversationHistory = conversationHistory.toList(),
                capturedScreenFrame = capturedScreenFrame,
                elementTableText = CompanionPrompt.elementListSection(elementSnapshot?.table),
                userMessage = step.messageForAi,
            )
            // Each line runs as soon as it's complete; the rest of the reply keeps arriving meanwhile.
            // Once the turn closes, the request is dropped: nothing after it may run.
            visionChatClient.streamReply(aiEndpointSettings, turnRequest)
                .replyLines()
                .takeWhile { replyLine ->
                    waitForSpeech()
                    handleReplyLine(replyLine, turn, task)
                    !turn.isClosed
                }
                .collect()
            Log.i(
                LOG_TAG,
                "Turn ended: ${turn.ending ?: "reply finished"} after ${turn.deviceActionCount} actions; " +
                    "said: ${turn.spokenText.take(TURN_LOG_SPEECH_CHARACTERS)}",
            )
            waitForSpeech()
            finishTurn(turn, step, task, wasWaitingForUserTouch)
        } catch (cancellationException: CancellationException) {
            Log.i(LOG_TAG, "Turn stopped before it finished")
            throw cancellationException
        } catch (stepException: Exception) {
            currentCoroutineContext().ensureActive()
            val safeErrorText = SecretRedactor.redact(stepException.toString(), listOf(aiEndpointSettings.apiKey))
            Log.w(LOG_TAG, "Step failed: $safeErrorText")
            endTask()
            buddyVoiceState = BuddyVoiceState.Idle
            returnCursorToBubble()
            showCaptionForAWhile(friendlyErrorCaption(stepException, aiEndpointSettings.apiKey), visibleMillis = 6_000)
            null
        }
    }

    private suspend fun waitForSpeech() {
        currentCoroutineContext().ensureActive()
        while (true) {
            val remaining = voiceTurns.actionDelay(SystemClock.uptimeMillis())
            if (remaining == 0L) return
            delay(remaining)
        }
    }

    private suspend fun handleReplyLine(replyLine: ReplyLine, turn: TaskTurn, task: FlickTask) {
        when (replyLine) {
            is ReplyLine.Speech -> {
                linkNode.progress(replyLine.text)
                turn.spokenLines += replyLine.text
                turn.writtenLines += replyLine.text
                // Shown at once: the user sees the reply start while Flick works.
                showStatusLine(turn.spokenText)
            }

            is ReplyLine.Command -> {
                turn.writtenLines += replyLine.writtenLine
                Log.i(LOG_TAG, "Command: ${replyLine.command}")
                runCommand(replyLine.command, replyLine.writtenLine, turn, task)
            }
        }
    }

    private suspend fun runCommand(command: FlickCommand, writtenLine: String, turn: TaskTurn, task: FlickTask) {
        when (command) {
            FlickCommand.Ignore -> turn.close(TurnEnding.Ignore)
            // Freefall's rule: a done right after an action that changed nothing is not done.
            FlickCommand.Done -> turn.close(if (turn.lastActionChangedNothing) TurnEnding.DoneRefused else TurnEnding.Done)
            is FlickCommand.Point -> {
                turn.pointTarget = pointTargetFor(command, turn.context)
                turn.close(TurnEnding.Pointed)
            }

            is FlickCommand.DeviceAction -> {
                val accessibilityService = FlickAccessibilityService.connectedService
                    ?: return turn.close(TurnEnding.NeedsTapForYou)
                if (task.actionCount >= MAXIMUM_ACTIONS_PER_TASK) return turn.close(TurnEnding.ActionLimit)
                if (command !is FlickCommand.Wait && task.repeatGuard.shouldSkip(writtenLine.lowercase())) {
                    turn.actionReports += "$writtenLine: skipped, you already tried exactly this and nothing changed"
                    return
                }
                val activeScreenCaptureSession = screenCaptureSession ?: return turn.close(TurnEnding.ActionsRan)
                task.actionCount += 1
                turn.deviceActionCount += 1
                val outcome = PhoneCommandRunner(accessibilityService, appLauncher, activeScreenCaptureSession, actingSurface)
                    .run(command, turn.context)
                Log.i(LOG_TAG, "Did: ${outcome.report}")
                turn.actionReports += outcome.report
                outcome.screenDifference?.let { screenDifference ->
                    if (screenDifference.isVisible) turn.anyActionChangedScreen = true
                }
                turn.lastActionChangedNothing = outcome.screenDifference?.isVisible == false
                if (outcome.wantsKeyboardKeys) task.wantsKeyboardKeys = true
                if (outcome.endsTurn || command.alwaysEndsTurn || turn.deviceActionCount >= MAXIMUM_COMMANDS_PER_TURN) {
                    turn.close(TurnEnding.ActionsRan)
                }
            }
        }
    }

    /** Where a point command lands: the element's live position when it still exists. */
    private suspend fun pointTargetFor(point: FlickCommand.Point, turnContext: TurnContext): PointTarget? =
        when (val target = point.target) {
            is CommandTarget.Pixel -> PointTarget(turnContext.geometry.toScreen(target.x, target.y), point.label)
            is CommandTarget.Element -> {
                val snapshot = turnContext.elementSnapshot
                snapshot?.table?.element(target.number)?.let { element ->
                    val liveBounds = FlickAccessibilityService.connectedService
                        ?.liveStateOf(snapshot.nodeOf(element))
                        ?.screenBounds
                        ?: element.screenBounds
                    PointTarget(ScreenPoint(liveBounds.centerX, liveBounds.centerY), point.label ?: element.name)
                }
            }
        }

    /** After the reply: finish, wait for the user, or return the next turn. */
    private suspend fun finishTurn(turn: TaskTurn, step: StepRequest, task: FlickTask, wasWaitingForUserTouch: Boolean): StepRequest? {
        if (turn.ending == TurnEnding.Ignore) {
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

        // Text-only history of the last ten exchanges, like Clicky's Mac app, with the command lines kept:
        // models copy the format of their own earlier replies, and without commands they stop acting.
        conversationHistory.addLast(ConversationExchange(step.rememberedUserText, turn.writtenLines.joinToString("\n")))
        while (conversationHistory.size > MAXIMUM_REMEMBERED_EXCHANGES) conversationHistory.removeFirst()

        val repeatVerdict = task.repeatGuard.finishTurn(screenChanged = turn.anyActionChangedScreen)
        val spokenText = turn.spokenText
        when {
            turn.ending == TurnEnding.NeedsTapForYou ->
                return finishTask("i can't tap for you yet. switch on \"tap for you\" in the flick app and i'll do it myself.")

            turn.ending == TurnEnding.ActionLimit ->
                return finishTask("that's taken a lot of steps, so i'm stopping here. tell me how you'd like to carry on.")

            repeatVerdict is RepeatGuard.TurnVerdict.Stuck ->
                return finishTask("i keep trying the same thing and nothing changes, so i'll stop here. you might need to do this bit yourself.")

            turn.ending == TurnEnding.Done -> {
                return finishTask(spokenText.ifBlank { "all done." })
            }

            turn.deviceActionCount > 0 || turn.actionReports.isNotEmpty() || turn.ending == TurnEnding.DoneRefused -> {
                task.finishedStepCount += 1
                // Give the app a moment to start reacting; the next screenshot then waits for it to settle.
                delay(AFTER_ACTION_REACTION_MILLIS)
                val nextTurnMessage = CompanionPrompt.nextTurnAfterActionsMessage(
                    goal = task.goal,
                    finishedStepCount = task.finishedStepCount,
                    actionReports = turn.actionReports,
                    doneWasRefused = turn.ending == TurnEnding.DoneRefused,
                    repeatedActions = (repeatVerdict as? RepeatGuard.TurnVerdict.Repeated)?.actions,
                    feedbackDuringTask = task.feedbackDuringTask,
                )
                return StepRequest(nextTurnMessage, nextTurnMessage, STEP_SCREEN_SETTLE_MAXIMUM_MILLIS)
            }
        }

        val pointTarget = turn.pointTarget
        if (pointTarget != null) {
            pointAndWaitForUserTouch(pointTarget, spokenText.ifBlank { "right here." }, task)
            return null
        }
        // Mid-task, a reply that describes an action but has no command line gets one more chance.
        // A question is different: Flick needs the user, so it asks and stops.
        val isQuestionForUser = spokenText.trimEnd().endsWith("?")
        if (task.actionCount > 0 && !isQuestionForUser && !step.isMissingCommandRetry) {
            Log.i(LOG_TAG, "Reply had no command; asking again")
            val retryMessage = CompanionPrompt.missingCommandMessage(task.goal, spokenText)
            return StepRequest(retryMessage, retryMessage, STEP_SCREEN_SETTLE_MAXIMUM_MILLIS, isMissingCommandRetry = true)
        }
        return finishTask(spokenText.ifBlank { "hmm, i'm not sure." })
    }

    private fun pointAndWaitForUserTouch(pointTarget: PointTarget, replyText: String, task: FlickTask) {
        buddyBubbleView?.isCursorAwayPointing = true
        cursorOverlayView?.flyCursorToTarget(
            bubbleCenterScreenPoint = bubbleCenterOnScreen(),
            targetScreenPoint = PointF(pointTarget.screenPoint.x, pointTarget.screenPoint.y),
            elementLabel = pointTarget.label,
        )
        task.isWaitingForUserTouch = true
        speak(replyText) {
            // The caption is this step's instruction: keep it up until they do it.
            if (activeTask === task) armTaskIdleTimeout()
        }
    }

    /** Ends the task and says [replyText]. Always null: there is no next step. */
    private fun finishTask(replyText: String): StepRequest? {
        linkNode.finished(replyText)
        endTask()
        returnCursorToBubble()
        speak(replyText) { scheduleCaptionHide(afterMillis = 3_000) }
        return null
    }

    /** How [PhoneCommandRunner] uses Flick's windows while it acts. */
    private val actingSurface = object : ActingSurface {
        override suspend fun flyCursorQuicklyTo(target: ScreenPoint, label: String?) {
            val overlayView = cursorOverlayView ?: return
            buddyBubbleView?.isCursorAwayPointing = true
            // A newer flight cancels this one without landing, so don't wait for it forever.
            withTimeoutOrNull(CURSOR_FLIGHT_TIMEOUT_MILLIS) {
                suspendCancellableCoroutine { continuation ->
                    overlayView.flyCursorToTarget(
                        bubbleCenterScreenPoint = bubbleCenterOnScreen(),
                        targetScreenPoint = PointF(target.x, target.y),
                        elementLabel = label,
                        isQuick = true,
                    ) { if (continuation.isActive) continuation.resume(Unit) }
                }
            }
        }

        override suspend fun waitUntilFlickIsStill() {
            withTimeoutOrNull(OVERLAY_STILL_TIMEOUT_MILLIS) {
                while (cursorOverlayView?.isAnimating == true) delay(16)
            }
        }

        override suspend fun <T> actAsFlick(action: suspend () -> T): T = gestureAsFlick(action)

        override fun flickOwnScreenAreas(): List<ScreenFraction> {
            val bubbleView = buddyBubbleView ?: return emptyList()
            val screenBounds = windowManager.maximumWindowMetrics.bounds
            val bubbleLocationOnScreen = IntArray(2)
            bubbleView.getLocationOnScreen(bubbleLocationOnScreen)
            return listOf(
                ScreenFraction(
                    left = bubbleLocationOnScreen[0].toFloat() / screenBounds.width(),
                    top = bubbleLocationOnScreen[1].toFloat() / screenBounds.height(),
                    right = (bubbleLocationOnScreen[0] + bubbleView.width).toFloat() / screenBounds.width(),
                    bottom = (bubbleLocationOnScreen[1] + bubbleView.height).toFloat() / screenBounds.height(),
                ),
            )
        }

        override fun holdStill() {
            cursorOverlayView?.holdStill()
        }

        override fun moveFreely() {
            cursorOverlayView?.moveFreely()
        }

        override val isFullAccess: Boolean
            get() = flickSettings.isFullAccess

        override suspend fun askToConfirm(actionDescription: String): Boolean {
            Log.i(LOG_TAG, "Asking the user before: $actionDescription")
            // For a task a paired computer sent, that computer is asked too: the first answer counts.
            return linkNode.confirmAlongside(actionDescription) {
                actionConfirmationPanel.askToConfirm(actionDescription)
            }
        }
    }

    /**
     * Runs one of Flick's own actions. The bubble steps aside so a gesture
     * can't land on it, and the touch isn't mistaken for the user taking over.
     */
    private suspend fun <T> gestureAsFlick(action: suspend () -> T): T {
        ignoreOutsideTouchesUntilUptimeMillis = Long.MAX_VALUE
        setBubbleTouchable(false)
        try {
            // Let the window change reach the input system before the gesture starts.
            delay(BUBBLE_STEP_ASIDE_MILLIS)
            waitForSpeech()
            return action()
        } finally {
            ignoreOutsideTouchesUntilUptimeMillis = SystemClock.uptimeMillis() + OWN_GESTURE_ECHO_MILLIS
            setBubbleTouchable(true)
        }
    }

    /**
     * Flick's own windows would show up in the screenshot (and confuse the
     * AI), so they are hidden for the instant the frame is taken.
     */
    private suspend fun captureScreenWithoutFlick(
        activeScreenCaptureSession: ScreenCaptureSession,
        maximumScreenSettleWaitMillis: Long,
    ): CapturedScreenFrame {
        buddyBubbleView?.visibility = View.INVISIBLE
        cursorOverlayView?.visibility = View.INVISIBLE
        try {
            // Cancellation can land during the initial hide as well as capture.
            delay(SCREEN_SETTLE_MILLIS)
            val flickHiddenSinceUptimeMillis = SystemClock.uptimeMillis()
            return activeScreenCaptureSession.captureFrame(
                notBeforeUptimeMillis = flickHiddenSinceUptimeMillis,
                maximumWaitMillis = maximumScreenSettleWaitMillis,
            )
        } finally {
            applyStripVisibility()
            cursorOverlayView?.visibility = View.VISIBLE
        }
    }

    private fun friendlyErrorCaption(stepException: Exception, apiKey: String): String = when (stepException) {
        is UnknownHostException -> "i couldn't reach your ai. is the phone online, and is the endpoint address right?"
        is SocketTimeoutException -> "your ai took too long to answer. try again, or pick a faster model."
        is VisionChatException ->
            "that didn't work: " + SecretRedactor.redact(stepException.message.orEmpty(), listOf(apiKey)).take(160)
        else -> "something went wrong while i was thinking. try again?"
    }

    private fun endTask() {
        linkNode.ended()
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
            hideStatusLine()
            returnCursorToBubble()
        }
    }

    private fun stopCurrentWork(endTask: Boolean) {
        // End the task first: stopSpeaking() runs the reply's finish callback, which looks at it.
        if (endTask) {
            voiceTurns.resetInput()
            endTask()
        } else {
            activeTask?.isWaitingForUserTouch = false
        }
        currentStepsJob?.cancel()
        currentStepsJob = null
        voiceInput.cancelHoldToTalk()
        flickVoice.stopSpeaking()
        actionConfirmationPanel.dismiss()
        pendingCaptionHideJob?.cancel()
        taskIdleTimeoutJob?.cancel()
        setBubbleTouchable(true)
        ignoreOutsideTouchesUntilUptimeMillis = 0L
        hideStatusLine()
        returnCursorToBubble()
        buddyVoiceState = BuddyVoiceState.Idle
    }

    // endregion

    // region Speech, caption and cursor

    /** Playback and capture overlap. Keep a short echo reference after playback stops. */
    private fun speak(replyText: String, onFinished: () -> Unit) {
        buddyVoiceState = BuddyVoiceState.Speaking
        showStatusLine(replyText)
        voiceTurns.speaking(replyText)
        flickVoice.speak(replyText) {
            voiceTurns.finishedSpeaking(SystemClock.uptimeMillis())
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

    /**
     * Everything Flick says or does is shown inside the Strip, which grows to
     * fit the line: one thing at the top, nothing floating elsewhere.
     */
    private fun showStatusLine(text: String) {
        val stripView = buddyBubbleView ?: return
        val line = text.trim().replaceFirstChar { it.uppercaseChar() }
        val screenWidth = windowManager.maximumWindowMetrics.bounds.width()
        val chromeWidth = stripView.statusChromeWidth
        // Rounded up with a little slack: a pixel short would wrap the last word.
        val stripWidth = kotlin.math.ceil(chromeWidth + stripView.singleLineTextWidth(line) + dp(2f)).toInt()
            .coerceIn(dp(STRIP_WIDTH_DP).toInt(), screenWidth - dp(STRIP_SCREEN_MARGIN_DP * 2).toInt())
        stripView.setStatusLine(line, kotlin.math.ceil(stripWidth - chromeWidth).toInt())
        resizeStrip(stripWidth, stripView.preferredHeight())
    }

    private fun hideStatusLine() {
        val stripView = buddyBubbleView ?: return
        if (stripView.statusLine == null) return
        stripView.setStatusLine(null, 0)
        resizeStrip(dp(STRIP_WIDTH_DP).toInt(), stripWindowHeight())
    }

    /** Hides the Strip while the type box or the confirmation stands in for it. */
    private fun setStripStandingIn(panelIsShowing: Boolean) {
        panelIsStandingIn = panelIsShowing
        applyStripVisibility()
    }

    private fun applyStripVisibility() {
        val stripIsHidden = panelIsStandingIn || mutableFlickAppIsInFront.value
        buddyBubbleView?.visibility = if (stripIsHidden) View.INVISIBLE else View.VISIBLE
    }

        /** Grows or shrinks the Strip around its saved place along the top. */
    private fun resizeStrip(stripWidth: Int, stripHeight: Int) {
        val stripView = buddyBubbleView ?: return
        val stripLayoutParams = buddyBubbleLayoutParams ?: return
        if (stripLayoutParams.width == stripWidth && stripLayoutParams.height == stripHeight) return
        val screenWidth = windowManager.maximumWindowMetrics.bounds.width()
        val idleWidth = dp(STRIP_WIDTH_DP).toInt()
        val idleLeft = ((screenWidth - idleWidth).coerceAtLeast(0) * flickSettings.savedStripHorizontalPositionFraction).toInt()
        val centerX = idleLeft + idleWidth / 2
        stripLayoutParams.width = stripWidth
        stripLayoutParams.height = stripHeight
        stripLayoutParams.x = (centerX - stripWidth / 2).coerceIn(0, (screenWidth - stripWidth).coerceAtLeast(0))
        windowManager.updateViewLayout(stripView, stripLayoutParams)
    }

    private fun showCaptionForAWhile(captionText: String, visibleMillis: Long = 4_500) {
        linkNode.captioned(captionText)
        showStatusLine(captionText)
        scheduleCaptionHide(visibleMillis)
    }

    private fun scheduleCaptionHide(afterMillis: Long) {
        pendingCaptionHideJob?.cancel()
        pendingCaptionHideJob = serviceScope.launch {
            delay(afterMillis)
            hideStatusLine()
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
        val stopFlickPendingIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, FlickOverlayService::class.java).setAction(ACTION_STOP),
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
                Notification.Action.Builder(null, getString(R.string.notification_stop), stopFlickPendingIntent).build(),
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
        if (::linkNode.isInitialized) linkNode.stop()
        serviceScope.cancel()
        stopObservingAlwaysListening?.invoke()
        voiceInput.destroy()
        flickVoice.shutdown()
        removeOverlayWindows()
        screenCaptureSession?.stop()
        screenCaptureSession = null
        super.onDestroy()
    }

    /** Something the user asked for, followed step by step until it's done. */
    private class FlickTask(val goal: String) {
        var finishedStepCount = 0
        /** Actions Flick did itself (taps, typing, ...), as opposed to steps the user tapped. */
        var actionCount = 0
        /** True while Flick points and waits for the user to tap; false while it works. */
        var isWaitingForUserTouch = false
        val feedbackDuringTask = mutableListOf<String>()
        val repeatGuard = RepeatGuard()
        /** Actions the user said no to on the confirmation card. */
        val declinedActions = mutableSetOf<String>()
        /** Typing failed every way, so the keyboard's keys are listed for tapping one by one. */
        var wantsKeyboardKeys = false
    }

    /** One look at the screen: what to tell the AI, and what the conversation history keeps of it. */
    private data class StepRequest(
        val messageForAi: String,
        val rememberedUserText: String,
        val maximumScreenSettleWaitMillis: Long = FIRST_STEP_SCREEN_SETTLE_MAXIMUM_MILLIS,
        val isMissingCommandRetry: Boolean = false,
    )

    private enum class TurnEnding { ActionsRan, Done, DoneRefused, Pointed, Ignore, NeedsTapForYou, ActionLimit }

    /** Where the cursor points in show-me mode, in screen pixels. */
    private data class PointTarget(val screenPoint: ScreenPoint, val label: String?)

    /** What one reply did so far. Closed means: run nothing more, stop reading. */
    private class TaskTurn(val context: TurnContext) {
        val spokenLines = mutableListOf<String>()
        /** Speech and command lines as the model wrote them, for the conversation history. */
        val writtenLines = mutableListOf<String>()
        val actionReports = mutableListOf<String>()
        var deviceActionCount = 0
        var anyActionChangedScreen = false
        var lastActionChangedNothing = false
        var pointTarget: PointTarget? = null
        var ending: TurnEnding? = null
            private set

        val isClosed: Boolean get() = ending != null
        val spokenText: String get() = spokenLines.joinToString(" ")

        fun close(turnEnding: TurnEnding) {
            ending = turnEnding
        }
    }

    companion object {
        private const val LOG_TAG = "Flick"
        /** How much of a turn's spoken reply the log keeps. */
        private const val TURN_LOG_SPEECH_CHARACTERS = 160
        private const val STRIP_WIDTH_DP = 150f
        private const val STRIP_HEIGHT_DP = 38f
        private const val STRIP_SCREEN_MARGIN_DP = 12f
        private const val ACTION_START = "dev.flick.android.action.START"
        private const val ACTION_STOP = "dev.flick.android.action.STOP"
        private const val EXTRA_PROJECTION_RESULT_CODE = "projection_result_code"
        private const val EXTRA_PROJECTION_RESULT_DATA = "projection_result_data"
        private const val NOTIFICATION_CHANNEL_ID = "flick_running"
        private const val NOTIFICATION_ID = 1
        private const val MAXIMUM_REMEMBERED_EXCHANGES = 10
        private const val SCREEN_SETTLE_MILLIS = 60L
        private const val FIRST_STEP_SCREEN_SETTLE_MAXIMUM_MILLIS = 1_200L
        // After a tap the app may open a new screen, which takes longer to settle.
        private const val STEP_SCREEN_SETTLE_MAXIMUM_MILLIS = 2_000L
        private const val USER_TOUCH_REACTION_MILLIS = 450L
        private const val AFTER_ACTION_REACTION_MILLIS = 250L
        private const val TASK_IDLE_TIMEOUT_MILLIS = 120_000L
        // A loop guard: every action is another AI request, and a confused model could otherwise go on forever.
        private const val MAXIMUM_ACTIONS_PER_TASK = 30
        // Freefall's limit: a few confident commands, then look again.
        private const val MAXIMUM_COMMANDS_PER_TURN = 6
        private const val BUBBLE_STEP_ASIDE_MILLIS = 32L
        private const val OWN_GESTURE_ECHO_MILLIS = 400L
        private const val CURSOR_FLIGHT_TIMEOUT_MILLIS = 1_000L
        private const val OVERLAY_STILL_TIMEOUT_MILLIS = 600L

        private val mutableIsRunning = MutableStateFlow(false)
        private val mutableFlickAppIsInFront = MutableStateFlow(false)

        /** Flick's own app tells the Strip when it is on screen, so the Strip steps aside. */
        fun flickAppIsInFront(isInFront: Boolean) {
            mutableFlickAppIsInFront.value = isInFront
        }

        /** Whether Flick is currently on, for the setup screen's start/stop button. */
        val isRunning: StateFlow<Boolean> = mutableIsRunning.asStateFlow()

        /** Starts Flick with the screen-sharing consent the user just gave. */
        fun start(context: Context, projectionResultCode: Int, projectionResultData: Intent) {
            val startIntent = Intent(context, FlickOverlayService::class.java)
                .setAction(ACTION_START)
                .putExtra(EXTRA_PROJECTION_RESULT_CODE, projectionResultCode)
                .putExtra(EXTRA_PROJECTION_RESULT_DATA, projectionResultData)
            context.startForegroundService(startIntent)
        }

        fun stop(context: Context) {
            context.startService(Intent(context, FlickOverlayService::class.java).setAction(ACTION_STOP))
        }
    }
}
