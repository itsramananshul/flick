package dev.swoop.android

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
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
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
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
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

/**
 * Setup screen: grant the permissions, point Swoop at an AI, and turn it on.
 * Once on, Swoop lives in its floating bubble and this screen steps out of the way.
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        // The page is always light, so the status and navigation bar icons must always be dark,
        // even when the phone itself is in dark mode.
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT),
        )
        setContent { SwoopSetupScreen(onSwoopStarted = { moveTaskToBack(true) }) }
    }
}

private object SwoopPalette {
    val pageBackground = Color(0xFFF3F6FC)
    val cardBackground = Color(0xFFE8EDF7)
    val cardBorder = Color(0xFFD3DCEC)
    val primaryText = Color(SwoopColors.PRIMARY_TEXT)
    val secondaryText = Color(0xFF7A7A7E)
    val cursorBlue = Color(SwoopColors.CURSOR_BLUE)
    val pillTopBlue = Color(SwoopColors.PILL_TOP_BLUE)
    val pillMiddleBlue = Color(SwoopColors.PILL_MIDDLE_BLUE)
    val pillBottomBlue = Color(SwoopColors.PILL_BOTTOM_BLUE)
    val pillBorder = Color(SwoopColors.PILL_BORDER)
    val pillText = Color(SwoopColors.PILL_TEXT)
    val doneGreen = Color(0xFF2E9E5B)
}

@Composable
private fun SwoopSetupScreen(onSwoopStarted: () -> Unit) {
    val context = LocalContext.current
    val swoopSettings = remember { SwoopSettings(context) }
    val swoopIsRunning by SwoopOverlayService.isRunning.collectAsState()

    var canDrawOverApps by remember { mutableStateOf(Settings.canDrawOverlays(context)) }
    var microphoneIsGranted by remember { mutableStateOf(isPermissionGranted(context, Manifest.permission.RECORD_AUDIO)) }
    var notificationsAreGranted by remember { mutableStateOf(notificationsGranted(context)) }
    var canTapForUser by remember { mutableStateOf(SwoopAccessibilityService.isEnabledInSettings(context)) }
    var isAlwaysListening by remember { mutableStateOf(swoopSettings.isAlwaysListening) }

    // Permissions can change in system Settings while this screen is away; re-check on return.
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val resumeObserver = LifecycleEventObserver { _, lifecycleEvent ->
            if (lifecycleEvent == Lifecycle.Event.ON_RESUME) {
                canDrawOverApps = Settings.canDrawOverlays(context)
                microphoneIsGranted = isPermissionGranted(context, Manifest.permission.RECORD_AUDIO)
                notificationsAreGranted = notificationsGranted(context)
                canTapForUser = SwoopAccessibilityService.isEnabledInSettings(context)
            }
        }
        lifecycleOwner.lifecycle.addObserver(resumeObserver)
        onDispose { lifecycleOwner.lifecycle.removeObserver(resumeObserver) }
    }

    val savedAiEndpointSettings = remember { swoopSettings.loadAiEndpointSettings() }
    val aiBaseUrlFieldState = rememberTextFieldState(savedAiEndpointSettings.chatCompletionsBaseUrl)
    val aiApiKeyFieldState = rememberTextFieldState(savedAiEndpointSettings.apiKey)
    val aiModelNameFieldState = rememberTextFieldState(savedAiEndpointSettings.modelName)

    // Save as the user types, so Swoop (running in its own service) always reads the latest values.
    LaunchedEffect(Unit) {
        snapshotFlow {
            AiEndpointSettings(
                chatCompletionsBaseUrl = aiBaseUrlFieldState.text.toString(),
                apiKey = aiApiKeyFieldState.text.toString(),
                modelName = aiModelNameFieldState.text.toString(),
            )
        }.collect(swoopSettings::saveAiEndpointSettings)
    }

    val microphonePermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { wasGranted -> microphoneIsGranted = wasGranted }
    val notificationPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { wasGranted -> notificationsAreGranted = wasGranted }
    val screenSharingConsentLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) { consentResult ->
        val consentData = consentResult.data
        if (consentResult.resultCode == Activity.RESULT_OK && consentData != null) {
            SwoopOverlayService.start(context, consentResult.resultCode, consentData)
            onSwoopStarted()
        }
    }

    val everythingIsReady = canDrawOverApps && microphoneIsGranted

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(SwoopPalette.pageBackground)
            .safeDrawingPadding()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 20.dp, vertical = 24.dp),
        verticalArrangement = Arrangement.spacedBy(18.dp),
    ) {
        Text("swoop", fontSize = 38.sp, fontWeight = FontWeight.Medium, color = SwoopPalette.primaryText)
        Text(
            "an ai buddy that lives on your phone. it sees your screen when you ask, talks back, " +
                "points at exactly what to tap, and can tap it for you.",
            fontSize = 16.sp,
            lineHeight = 22.sp,
            color = SwoopPalette.secondaryText,
        )

        SetupCard(title = "let swoop in") {
            PermissionRow(
                title = "float over your apps",
                explanation = "so the bubble and the blue cursor can sit on top of anything.",
                isDone = canDrawOverApps,
                onAllow = {
                    context.startActivity(
                        Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, "package:${context.packageName}".toUri()),
                    )
                },
            )
            DottedDivider()
            PermissionRow(
                title = "hear you",
                explanation = "so you can talk to it. it only listens while swoop is on.",
                isDone = microphoneIsGranted,
                onAllow = { microphonePermissionLauncher.launch(Manifest.permission.RECORD_AUDIO) },
            )
            DottedDivider()
            PermissionRow(
                title = "tap for you",
                explanation = "lets swoop tap, type and scroll when you ask it to do something. optional." +
                    if (canTapForUser) {
                        ""
                    } else {
                        " if android says it's restricted, open swoop's app info, tap ⋮ and allow restricted settings."
                    },
                isDone = canTapForUser,
                onAllow = { context.startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) },
            )
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                DottedDivider()
                PermissionRow(
                    title = "show that it's on",
                    explanation = "a quiet notification with a stop button. optional.",
                    isDone = notificationsAreGranted,
                    onAllow = { notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS) },
                )
            }
        }

        SetupCard(title = "talking") {
            ToggleRow(
                title = "just talk",
                explanation = "swoop listens the whole time it's on, so you never have to touch it. " +
                    "turn off to talk only while you hold the bubble.",
                isOn = isAlwaysListening,
                onToggle = { turnedOn ->
                    isAlwaysListening = turnedOn
                    swoopSettings.isAlwaysListening = turnedOn
                },
            )
        }

        SetupCard(title = "your ai") {
            Text(
                "any openai-compatible endpoint with a model that can see images: litellm, openrouter, opencode, ollama…",
                fontSize = 14.sp,
                lineHeight = 19.sp,
                color = SwoopPalette.secondaryText,
            )
            SettingsTextField(
                label = "endpoint",
                textFieldState = aiBaseUrlFieldState,
                placeholder = "https://your-proxy.example.com/v1",
                keyboardType = KeyboardType.Uri,
            )
            SettingsTextField(
                label = "api key",
                textFieldState = aiApiKeyFieldState,
                placeholder = "leave empty if your proxy needs none",
                isSecret = true,
            )
            SettingsTextField(
                label = "model",
                textFieldState = aiModelNameFieldState,
                placeholder = "a vision model name",
            )
        }

        Spacer(Modifier.height(4.dp))
        Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
            if (swoopIsRunning) {
                GlossyPillButton(text = "stop swoop", onClick = { SwoopOverlayService.stop(context) })
            } else {
                GlossyPillButton(
                    text = "start swoop",
                    isEnabled = everythingIsReady,
                    onClick = {
                        val mediaProjectionManager = context.getSystemService(MediaProjectionManager::class.java)
                        // Ask for the whole screen: Swoop has to see whichever app the user is in.
                        val consentIntent = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                            mediaProjectionManager.createScreenCaptureIntent(
                                MediaProjectionConfig.createConfigForDefaultDisplay(),
                            )
                        } else {
                            mediaProjectionManager.createScreenCaptureIntent()
                        }
                        screenSharingConsentLauncher.launch(consentIntent)
                    },
                )
            }
        }
        Text(
            if (swoopIsRunning && isAlwaysListening && microphoneIsGranted) {
                "swoop is on. talk to it any time, tap the bubble to type, drag it anywhere."
            } else if (swoopIsRunning) {
                "swoop is on. hold the bubble to talk, tap it to type, drag it anywhere."
            } else if (!everythingIsReady) {
                "let swoop float over apps and hear you first."
            } else {
                "android will ask to share your screen. swoop only looks at it when you ask something."
            },
            modifier = Modifier.fillMaxWidth(),
            fontSize = 14.sp,
            lineHeight = 19.sp,
            color = SwoopPalette.secondaryText,
            textAlign = TextAlign.Center,
        )
    }
}

@Composable
private fun SetupCard(title: String, content: @Composable () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(SwoopPalette.cardBackground)
            .border(1.dp, SwoopPalette.cardBorder, RoundedCornerShape(14.dp))
            .padding(18.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(title, fontSize = 20.sp, color = SwoopPalette.primaryText)
        content()
    }
}

@Composable
private fun PermissionRow(title: String, explanation: String, isDone: Boolean, onAllow: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 17.sp, color = SwoopPalette.primaryText)
            Text(explanation, fontSize = 14.sp, lineHeight = 19.sp, color = SwoopPalette.secondaryText)
        }
        Spacer(Modifier.width(12.dp))
        if (isDone) {
            Text("✓ on", fontSize = 15.sp, color = SwoopPalette.doneGreen, fontWeight = FontWeight.Medium)
        } else {
            GlossyPillButton(text = "allow", isCompact = true, onClick = onAllow)
        }
    }
}

@Composable
private fun ToggleRow(title: String, explanation: String, isOn: Boolean, onToggle: (Boolean) -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 17.sp, color = SwoopPalette.primaryText)
            Text(explanation, fontSize = 14.sp, lineHeight = 19.sp, color = SwoopPalette.secondaryText)
        }
        Spacer(Modifier.width(12.dp))
        Switch(
            checked = isOn,
            onCheckedChange = onToggle,
            colors = SwitchDefaults.colors(
                checkedTrackColor = SwoopPalette.cursorBlue,
                checkedThumbColor = Color.White,
                uncheckedTrackColor = SwoopPalette.cardBorder,
                uncheckedThumbColor = Color.White,
                uncheckedBorderColor = SwoopPalette.cardBorder,
            ),
        )
    }
}

@Composable
private fun DottedDivider() {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
        repeat(60) {
            Box(
                Modifier
                    .size(width = 2.dp, height = 1.dp)
                    .background(SwoopPalette.cardBorder),
            )
        }
    }
}

@Composable
private fun SettingsTextField(
    label: String,
    textFieldState: TextFieldState,
    placeholder: String,
    keyboardType: KeyboardType = KeyboardType.Text,
    isSecret: Boolean = false,
) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, fontSize = 13.sp, color = SwoopPalette.secondaryText)
        Box(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(10.dp))
                .background(Color.White)
                .border(1.dp, SwoopPalette.cardBorder, RoundedCornerShape(10.dp))
                .padding(horizontal = 12.dp, vertical = 11.dp),
        ) {
            if (textFieldState.text.isEmpty()) Text(placeholder, fontSize = 15.sp, color = Color(0xFFAAAAAE))
            val fieldTextStyle = TextStyle(fontSize = 15.sp, color = SwoopPalette.primaryText)
            val fieldCursorBrush = SolidColor(SwoopPalette.cursorBlue)
            if (isSecret) {
                BasicSecureTextField(
                    state = textFieldState,
                    textStyle = fieldTextStyle,
                    cursorBrush = fieldCursorBrush,
                    modifier = Modifier.fillMaxWidth(),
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

/** Swoop's sky-gradient pill button. */
@Composable
private fun GlossyPillButton(
    text: String,
    onClick: () -> Unit,
    isEnabled: Boolean = true,
    isCompact: Boolean = false,
) {
    val pillShape = CircleShape
    Box(
        modifier = Modifier
            .alpha(if (isEnabled) 1f else 0.45f)
            .shadow(if (isEnabled) 8.dp else 0.dp, pillShape, ambientColor = SwoopPalette.cursorBlue)
            .clip(pillShape)
            .background(
                Brush.verticalGradient(
                    listOf(SwoopPalette.pillTopBlue, SwoopPalette.pillMiddleBlue, SwoopPalette.pillBottomBlue),
                ),
            )
            .border(1.dp, SwoopPalette.pillBorder, pillShape)
            .clickable(enabled = isEnabled, onClick = onClick)
            .padding(
                horizontal = if (isCompact) 18.dp else 34.dp,
                vertical = if (isCompact) 7.dp else 12.dp,
            ),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, fontSize = if (isCompact) 15.sp else 18.sp, color = SwoopPalette.pillText, fontWeight = FontWeight.Medium)
    }
}

private fun isPermissionGranted(context: Context, permission: String): Boolean =
    ContextCompat.checkSelfPermission(context, permission) == PackageManager.PERMISSION_GRANTED

private fun notificationsGranted(context: Context): Boolean =
    Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
        isPermissionGranted(context, Manifest.permission.POST_NOTIFICATIONS)
