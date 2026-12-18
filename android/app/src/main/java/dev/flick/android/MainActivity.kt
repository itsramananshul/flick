package dev.flick.android

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color as AndroidColor
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicSecureTextField
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.rememberTextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import dev.flick.android.link.LinkIntents
import dev.flick.android.link.LinkSection
import dev.flick.android.link.LinkStore
import dev.flick.android.link.linkTargetName
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.password
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import androidx.core.net.toUri
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import kotlinx.coroutines.delay

/**
 * Flick's app: first-run onboarding on white dot-wave pages, then home (one control that turns
 * Flick on and off) and Settings, both in black smoked glass.
 * Once on, Flick lives in its Strip at the top and this screen steps out of the way.
 */
class MainActivity : ComponentActivity() {
    private var systemBarsAreOnPaper: Boolean? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        useSystemBarsFor(isOnPaper = false)
        LinkIntents.take(intent) // a desktop's pairing QR code opened Flick
        setContent {
            FlickSetupScreen(
                onFlickStarted = { moveTaskToBack(true) },
                onPaperChanged = ::useSystemBarsFor,
            )
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        LinkIntents.take(intent)
    }

    override fun onResume() {
        super.onResume()
        FlickOverlayService.flickAppIsInFront(true)
    }

    override fun onPause() {
        FlickOverlayService.flickAppIsInFront(false)
        super.onPause()
    }

    /**
     * Dark status and navigation bar icons on the white onboarding pages, light ones on the
     * black app, whatever the phone's own light or dark mode.
     */
    private fun useSystemBarsFor(isOnPaper: Boolean) {
        if (systemBarsAreOnPaper == isOnPaper) return
        systemBarsAreOnPaper = isOnPaper
        val barStyle = if (isOnPaper) {
            SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT)
        } else {
            SystemBarStyle.dark(AndroidColor.TRANSPARENT)
        }
        enableEdgeToEdge(statusBarStyle = barStyle, navigationBarStyle = barStyle)
    }
}

/** Which page the app shows. */
private enum class FlickScreen { Setup, Home, Settings }

/** How long home shows "Starting" after screen-sharing consent, if Flick's service never reports in. */
private const val SERVICE_START_GRACE_MS = 6_000L

@Composable
private fun FlickSetupScreen(onFlickStarted: () -> Unit, onPaperChanged: (isOnPaper: Boolean) -> Unit) {
    val context = LocalContext.current
    val flickSettings = remember { FlickSettings(context) }
    val flickIsRunning by FlickOverlayService.isRunning.collectAsState()

    var canDrawOverApps by remember { mutableStateOf(Settings.canDrawOverlays(context)) }
    var microphoneIsGranted by remember { mutableStateOf(isPermissionGranted(context, Manifest.permission.RECORD_AUDIO)) }
    var notificationsAreGranted by remember { mutableStateOf(notificationsGranted(context)) }
    var canTapForUser by remember { mutableStateOf(FlickAccessibilityService.isEnabledInSettings(context)) }
    var isAlwaysListening by remember { mutableStateOf(flickSettings.isAlwaysListening) }
    var isFullAccess by remember { mutableStateOf(flickSettings.isFullAccess) }

    // Permissions can change in system Settings while this screen is away; re-check on return.
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val resumeObserver = LifecycleEventObserver { _, lifecycleEvent ->
            if (lifecycleEvent == Lifecycle.Event.ON_RESUME) {
                canDrawOverApps = Settings.canDrawOverlays(context)
                microphoneIsGranted = isPermissionGranted(context, Manifest.permission.RECORD_AUDIO)
                notificationsAreGranted = notificationsGranted(context)
                canTapForUser = FlickAccessibilityService.isEnabledInSettings(context)
            }
        }
        lifecycleOwner.lifecycle.addObserver(resumeObserver)
        onDispose { lifecycleOwner.lifecycle.removeObserver(resumeObserver) }
    }

    val savedAiEndpointSettings = remember { flickSettings.loadAiEndpointSettings() }
    val aiBaseUrlFieldState = rememberTextFieldState(savedAiEndpointSettings.chatCompletionsBaseUrl)
    val aiApiKeyFieldState = rememberTextFieldState(savedAiEndpointSettings.apiKey)
    val aiModelNameFieldState = rememberTextFieldState(savedAiEndpointSettings.modelName)

    // Save as the user types, so Flick (running in its own service) always reads the latest values.
    LaunchedEffect(Unit) {
        snapshotFlow {
            AiEndpointSettings(
                chatCompletionsBaseUrl = aiBaseUrlFieldState.text.toString(),
                apiKey = aiApiKeyFieldState.text.toString(),
                modelName = aiModelNameFieldState.text.toString(),
            )
        }.collect(flickSettings::saveAiEndpointSettings)
    }

    val microphonePermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { wasGranted -> microphoneIsGranted = wasGranted }
    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { wasGranted -> notificationsAreGranted = wasGranted }
    // "Starting" on home: from the tap until Android's screen-sharing answer, then until the service reports in.
    var isAwaitingScreenSharingConsent by remember { mutableStateOf(false) }
    var isAwaitingFlickService by remember { mutableStateOf(false) }
    LaunchedEffect(isAwaitingFlickService, flickIsRunning) {
        if (!isAwaitingFlickService) return@LaunchedEffect
        if (!flickIsRunning) delay(SERVICE_START_GRACE_MS)
        isAwaitingFlickService = false
    }
    val isStarting = !flickIsRunning && (isAwaitingScreenSharingConsent || isAwaitingFlickService)

    val screenSharingConsentLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) { consentResult ->
        isAwaitingScreenSharingConsent = false
        val consentData = consentResult.data
        if (consentResult.resultCode == Activity.RESULT_OK && consentData != null) {
            isAwaitingFlickService = true
            FlickOverlayService.start(context, consentResult.resultCode, consentData)
            onFlickStarted()
        }
    }

    val setupStatus = SetupStatus(
        canDrawOverApps = canDrawOverApps,
        microphoneIsGranted = microphoneIsGranted,
        canTapForUser = canTapForUser,
        notificationsAreGranted = notificationsAreGranted,
        modelIsSet = aiBaseUrlFieldState.text.isNotBlank() && aiModelNameFieldState.text.isNotBlank(),
    )

    // Onboarding shows on a launch that finds Flick not fully set up; after that the user moves
    // between pages only by their own taps, so nothing jumps while they type.
    var screen by rememberSaveable { mutableStateOf(if (setupStatus.requiredIsDone) FlickScreen.Home else FlickScreen.Setup) }
    // A pairing QR code opens Settings → Link with the computer filled in (never paired without a tap).
    val pendingPairLink by LinkIntents.pending.collectAsState()
    LaunchedEffect(pendingPairLink) {
        if (pendingPairLink != null && setupStatus.requiredIsDone) screen = FlickScreen.Settings
    }
    val linkStore = remember { LinkStore(context) }
    val linkVersion by LinkStore.version.collectAsState()
    val linkTarget = remember(linkVersion) { linkTargetName(linkStore) }
    var setupStep by rememberSaveable { mutableStateOf(SetupStep.Welcome) }
    var setupIsFixing by rememberSaveable { mutableStateOf(false) }
    val firstRunSteps = remember { firstRunSetupSteps() }
    SideEffect { onPaperChanged(screen == FlickScreen.Setup) }

    val startFlick = {
        val mediaProjectionManager = context.getSystemService(MediaProjectionManager::class.java)
        // Ask for the whole screen: Flick has to see whichever app the user is in.
        val consentIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            mediaProjectionManager.createScreenCaptureIntent(
                MediaProjectionConfig.createConfigForDefaultDisplay(),
            )
        } else {
            mediaProjectionManager.createScreenCaptureIntent()
        }
        isAwaitingScreenSharingConsent = true
        screenSharingConsentLauncher.launch(consentIntent)
    }
    val allowSetupStep: (SetupStep) -> Unit = { step ->
        when (step) {
            SetupStep.FloatOverApps -> context.startActivity(
                Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, "package:${context.packageName}".toUri()),
            )
            SetupStep.Microphone -> microphonePermissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
            SetupStep.TapForYou -> context.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
            SetupStep.Notification -> notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            SetupStep.Welcome, SetupStep.Model, SetupStep.Mode, SetupStep.Done -> Unit
        }
    }
    val setFullAccess: (Boolean) -> Unit = { turnedOn ->
        isFullAccess = turnedOn
        flickSettings.isFullAccess = turnedOn
    }
    val goHome = {
        setupIsFixing = false
        screen = FlickScreen.Home
    }
    val continueSetup = {
        if (setupIsFixing) {
            // Sent here from home for one missing thing: go to the next missing one, or back home.
            val nextMissingStep = setupStatus.firstMissingRequiredStep
            if (nextMissingStep == null) goHome() else setupStep = nextMissingStep
        } else {
            val stepIndex = firstRunSteps.indexOf(setupStep)
            if (stepIndex >= firstRunSteps.lastIndex) goHome() else setupStep = firstRunSteps[stepIndex + 1]
        }
    }
    val setupStepIndex = firstRunSteps.indexOf(setupStep)
    val goBackInSetup: (() -> Unit)? = when {
        setupIsFixing -> goHome
        setupStepIndex > 0 -> { { setupStep = firstRunSteps[setupStepIndex - 1] } }
        else -> null
    }
    BackHandler(enabled = screen == FlickScreen.Settings) { screen = FlickScreen.Home }
    BackHandler(enabled = screen == FlickScreen.Setup && goBackInSetup != null) { goBackInSetup?.invoke() }

    AnimatedContent(
        targetState = screen,
        modifier = Modifier
            .fillMaxSize()
            .background(FlickPalette.pageBackground),
        transitionSpec = {
            when {
                targetState == FlickScreen.Settings ->
                    (slideInHorizontally(tween(320)) { width -> width / 6 } + fadeIn(tween(260))) togetherWith
                        fadeOut(tween(200))
                initialState == FlickScreen.Settings ->
                    fadeIn(tween(260)) togetherWith
                        (slideOutHorizontally(tween(300)) { width -> width / 6 } + fadeOut(tween(220)))
                // Onboarding and the app: a short crossfade from paper to black glass.
                else -> fadeIn(tween(420)) togetherWith fadeOut(tween(320))
            }
        },
        label = "Flick screen",
    ) { shownScreen ->
        when (shownScreen) {
            FlickScreen.Setup -> FlickOnboarding(
                step = setupStep,
                isFixing = setupIsFixing,
                status = setupStatus,
                isFullAccess = isFullAccess,
                endpointField = aiBaseUrlFieldState,
                apiKeyField = aiApiKeyFieldState,
                modelField = aiModelNameFieldState,
                onAllow = allowSetupStep,
                onFullAccessChanged = setFullAccess,
                onContinue = continueSetup,
                onSkip = { if (setupIsFixing) goHome() else continueSetup() },
                onBack = goBackInSetup,
            )
            FlickScreen.Home -> FlickHome(
                flickIsRunning = flickIsRunning,
                isStarting = isStarting,
                setupIsComplete = setupStatus.requiredIsDone,
                isAlwaysListening = isAlwaysListening && microphoneIsGranted,
                isFullAccess = isFullAccess,
                modelName = aiModelNameFieldState.text.toString(),
                linkTargetName = linkTarget,
                onControlTap = {
                    val missingStep = setupStatus.firstMissingRequiredStep
                    when {
                        flickIsRunning -> FlickOverlayService.stop(context)
                        isStarting -> Unit
                        // Something required is missing: take the user to that step instead of starting.
                        missingStep != null -> {
                            setupStep = missingStep
                            setupIsFixing = true
                            screen = FlickScreen.Setup
                        }
                        else -> startFlick()
                    }
                },
                onOpenSettings = { screen = FlickScreen.Settings },
            )
            FlickScreen.Settings -> FlickSettingsPage(
                status = setupStatus,
                isAlwaysListening = isAlwaysListening,
                isFullAccess = isFullAccess,
                endpointField = aiBaseUrlFieldState,
                apiKeyField = aiApiKeyFieldState,
                modelField = aiModelNameFieldState,
                onAllow = allowSetupStep,
                onAlwaysListeningChanged = { turnedOn ->
                    isAlwaysListening = turnedOn
                    flickSettings.isAlwaysListening = turnedOn
                },
                onFullAccessChanged = setFullAccess,
                onBack = { screen = FlickScreen.Home },
            )
        }
    }
}

/** Settings: every option, in today's black smoked-glass sections. */
@Composable
private fun FlickSettingsPage(
    status: SetupStatus,
    isAlwaysListening: Boolean,
    isFullAccess: Boolean,
    endpointField: TextFieldState,
    apiKeyField: TextFieldState,
    modelField: TextFieldState,
    onAllow: (SetupStep) -> Unit,
    onAlwaysListeningChanged: (Boolean) -> Unit,
    onFullAccessChanged: (Boolean) -> Unit,
    onBack: () -> Unit,
) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(FlickPalette.pageBrush)
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 18.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        Row(Modifier.height(56.dp), verticalAlignment = Alignment.CenterVertically) {
            RoundIconButton(contentDescription = "Back", onClick = onBack, isOnPaper = false) { iconColor ->
                backChevron(iconColor)
            }
            Spacer(Modifier.width(14.dp))
            Text(
                "Settings",
                fontSize = 26.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = (-0.4).sp,
                color = FlickPalette.primaryText,
            )
        }

        val withHint = { explanation: String, step: SetupStep ->
            listOfNotNull(explanation, restrictedSettingHint(step).takeUnless { status.isDone(step) }).joinToString(" ")
        }
        SectionLabel("Permissions")
        SetupCard {
            PermissionRow(
                title = "Float over apps",
                explanation = withHint("So the Strip and the cursor can sit on top of anything.", SetupStep.FloatOverApps),
                isDone = status.canDrawOverApps,
                onAllow = { onAllow(SetupStep.FloatOverApps) },
            )
            Hairline()
            PermissionRow(
                title = "Microphone",
                explanation = "So you can talk to it. It only listens while Flick is on.",
                isDone = status.microphoneIsGranted,
                onAllow = { onAllow(SetupStep.Microphone) },
            )
            Hairline()
            PermissionRow(
                title = "Tap for you",
                explanation = withHint("Lets Flick tap, type and scroll to do what you ask.", SetupStep.TapForYou),
                isDone = status.canTapForUser,
                onAllow = { onAllow(SetupStep.TapForYou) },
            )
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                Hairline()
                PermissionRow(
                    title = "Notification",
                    explanation = "A quiet notification with a stop button. Optional.",
                    isDone = status.notificationsAreGranted,
                    onAllow = { onAllow(SetupStep.Notification) },
                )
            }
        }

        SectionLabel("Voice")
        SetupCard {
            ModeRow(
                title = "Always listening",
                explanation = "Talk while Flick speaks or works. Say “stop” to end a task.",
                isSelected = isAlwaysListening,
                onSelect = { onAlwaysListeningChanged(true) },
            )
            Hairline()
            ModeRow(
                title = "Push to talk",
                explanation = "Hold the Strip while you speak. Release to send.",
                isSelected = !isAlwaysListening,
                onSelect = { onAlwaysListeningChanged(false) },
            )
        }

        SectionLabel("Mode")
        SetupCard {
            ModeRow(
                title = "Auto",
                explanation = "Does it all, but asks you before deleting, buying, sending or signing out.",
                isSelected = !isFullAccess,
                onSelect = { onFullAccessChanged(false) },
            )
            Hairline()
            ModeRow(
                title = "Full access",
                explanation = "Does anything you ask, without stopping to check.",
                isSelected = isFullAccess,
                onSelect = { onFullAccessChanged(true) },
            )
        }

        LinkSection()

        SectionLabel("Model")
        SetupCard {
            Text(
                "Any OpenAI-compatible endpoint with a model that can see images: LiteLLM, OpenRouter, OpenCode, Ollama.",
                fontSize = 13.sp,
                lineHeight = 18.sp,
                color = FlickPalette.secondaryText,
            )
            SettingsTextField(
                label = "Endpoint",
                textFieldState = endpointField,
                placeholder = "https://your-proxy.example.com/v1",
                keyboardType = KeyboardType.Uri,
            )
            SettingsTextField(
                label = "API key",
                textFieldState = apiKeyField,
                placeholder = "Leave empty if your proxy needs none",
                isSecret = true,
            )
            SettingsTextField(
                label = "Model",
                textFieldState = modelField,
                placeholder = "A vision model name",
            )
        }

        Text(
            "Flick only looks at your screen while it's working on something you asked.",
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 2.dp, bottom = 8.dp),
            fontSize = 12.sp,
            lineHeight = 17.sp,
            color = FlickPalette.tertiaryText,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
internal fun SectionLabel(text: String) {
    Text(
        text,
        modifier = Modifier.padding(start = 6.dp, top = 6.dp),
        fontSize = 13.sp,
        fontWeight = FontWeight.Medium,
        color = FlickPalette.secondaryText,
    )
}

@Composable
internal fun SetupCard(content: @Composable () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(18.dp))
            .background(FlickPalette.glassBrush)
            .border(1.dp, FlickPalette.glassRim, RoundedCornerShape(18.dp))
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        content()
    }
}

@Composable
private fun PermissionRow(title: String, explanation: String, isDone: Boolean, onAllow: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 16.sp, fontWeight = FontWeight.Medium, color = FlickPalette.primaryText)
            Text(explanation, fontSize = 13.sp, lineHeight = 18.sp, color = FlickPalette.secondaryText)
        }
        Spacer(Modifier.width(12.dp))
        if (isDone) {
            Text("✓ On", fontSize = 14.sp, color = FlickPalette.onGreen, fontWeight = FontWeight.SemiBold)
        } else {
            Box(
                Modifier
                    .clip(CircleShape)
                    .background(FlickPalette.solid)
                    .clickable(onClick = onAllow)
                    .padding(horizontal = 16.dp, vertical = 7.dp),
            ) {
                Text("Allow", fontSize = 14.sp, fontWeight = FontWeight.SemiBold, color = FlickPalette.ink)
            }
        }
    }
}

@Composable
internal fun ModeRow(title: String, explanation: String, isSelected: Boolean, onSelect: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onSelect),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 16.sp, fontWeight = FontWeight.Medium, color = FlickPalette.primaryText)
            Text(explanation, fontSize = 13.sp, lineHeight = 18.sp, color = FlickPalette.secondaryText)
        }
        Spacer(Modifier.width(12.dp))
        // A white disc with a black dot: selected. An empty ring: not.
        Box(
            Modifier
                .size(22.dp)
                .clip(CircleShape)
                .background(if (isSelected) FlickPalette.solid else Color(0xFF3A3A3D)),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                Modifier
                    .size(if (isSelected) 8.dp else 18.dp)
                    .clip(CircleShape)
                    .background(if (isSelected) FlickPalette.ink else FlickPalette.glassBottom),
            )
        }
    }
}

@Composable
internal fun Hairline() {
    Box(
        Modifier
            .fillMaxWidth()
            .height(1.dp)
            .background(FlickPalette.hairline),
    )
}

/** Colours for [SettingsTextField]: dark glass in Settings, paper in onboarding. */
internal class FieldLook(val label: Color, val background: Color, val text: Color, val placeholder: Color)

internal val DarkFieldLook = FieldLook(
    label = FlickPalette.primaryText,
    background = FlickPalette.fieldBackground,
    text = FlickPalette.primaryText,
    placeholder = FlickPalette.tertiaryText,
)

internal val PaperFieldLook = FieldLook(
    label = PaperPalette.ink,
    background = PaperPalette.wash,
    text = PaperPalette.ink,
    placeholder = PaperPalette.quietText,
)

@Composable
internal fun SettingsTextField(
    label: String,
    textFieldState: TextFieldState,
    placeholder: String,
    keyboardType: KeyboardType = KeyboardType.Text,
    isSecret: Boolean = false,
    look: FieldLook = DarkFieldLook,
) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(label, fontSize = 13.sp, fontWeight = FontWeight.Medium, color = look.label)
        Box(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(look.background)
                .padding(horizontal = 14.dp, vertical = 13.dp),
        ) {
            if (textFieldState.text.isEmpty()) Text(placeholder, fontSize = 15.sp, color = look.placeholder)
            val fieldTextStyle = TextStyle(fontSize = 15.sp, color = look.text)
            val fieldCursorBrush = SolidColor(FlickPalette.cursorBlue)
            if (isSecret) {
                BasicSecureTextField(
                    state = textFieldState,
                    textStyle = fieldTextStyle,
                    cursorBrush = fieldCursorBrush,
                    // Dots on screen aren't enough: without this the key itself is
                    // readable by every accessibility service (and screen readers).
                    modifier = Modifier
                        .fillMaxWidth()
                        .clearAndSetSemantics {
                            password()
                            contentDescription = label
                        },
                )
            } else {
                BasicTextField(
                    state = textFieldState,
                    lineLimits = TextFieldLineLimits.SingleLine,
                    textStyle = fieldTextStyle,
                    cursorBrush = fieldCursorBrush,
                    keyboardOptions = KeyboardOptions(keyboardType = keyboardType, autoCorrectEnabled = false),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

private fun isPermissionGranted(context: Context, permission: String): Boolean =
    ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

private fun notificationsGranted(context: Context): Boolean =
    Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
        isPermissionGranted(context, Manifest.permission.POST_NOTIFICATIONS)
