package dev.flick.android

import android.os.Build
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.animateDpAsState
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
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/** The first-run pages, one thing each. */
internal enum class SetupStep(val eyebrow: String) {
    Welcome("Welcome"),
    FloatOverApps("Permission 1 of 3"),
    Microphone("Permission 2 of 3"),
    TapForYou("Permission 3 of 3"),
    Notification("Optional"),
    Model("Model"),
    Mode("Mode"),
    Done("Ready"),
}

/** The pages a first run walks through, in order. The notification page only exists on Android 13+. */
internal fun firstRunSetupSteps(): List<SetupStep> =
    SetupStep.entries.filter { it != SetupStep.Notification || Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU }

/** What Flick has so far. Flick can turn on only when every required step is done. */
internal class SetupStatus(
    val canDrawOverApps: Boolean,
    val microphoneIsGranted: Boolean,
    val canTapForUser: Boolean,
    val notificationsAreGranted: Boolean,
    val modelIsSet: Boolean,
) {
    fun isDone(step: SetupStep): Boolean = when (step) {
        SetupStep.FloatOverApps -> canDrawOverApps
        SetupStep.Microphone -> microphoneIsGranted
        SetupStep.TapForYou -> canTapForUser
        SetupStep.Notification -> notificationsAreGranted
        SetupStep.Model -> modelIsSet
        SetupStep.Welcome, SetupStep.Mode, SetupStep.Done -> true
    }

    val firstMissingRequiredStep: SetupStep?
        get() = requiredSteps.firstOrNull { !isDone(it) }

    val requiredIsDone: Boolean
        get() = firstMissingRequiredStep == null

    private companion object {
        val requiredSteps = listOf(SetupStep.FloatOverApps, SetupStep.Microphone, SetupStep.TapForYou, SetupStep.Model)
    }
}

/**
 * Onboarding: paper white with moving ink dot waves, and one step per page in a white card
 * with big type and one primary button. [isFixing] means home sent the user here for one
 * missing thing, so there is no progress bar and "Not now" goes back home.
 */
@Composable
internal fun FlickOnboarding(
    step: SetupStep,
    isFixing: Boolean,
    status: SetupStatus,
    isFullAccess: Boolean,
    endpointField: TextFieldState,
    apiKeyField: TextFieldState,
    modelField: TextFieldState,
    onAllow: (SetupStep) -> Unit,
    onFullAccessChanged: (Boolean) -> Unit,
    onContinue: () -> Unit,
    onSkip: () -> Unit,
    onBack: (() -> Unit)?,
) {
    val steps = remember { firstRunSetupSteps() }
    Box(Modifier.fillMaxSize().background(PaperPalette.page)) {
        DotWaveBackground(Modifier.fillMaxSize())
        Column(
            Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .padding(horizontal = 16.dp, vertical = 12.dp),
        ) {
            Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
                if (onBack != null) {
                    RoundIconButton(contentDescription = "Back", onClick = onBack, isOnPaper = true) { iconColor ->
                        backChevron(iconColor)
                    }
                } else {
                    Spacer(Modifier.size(44.dp))
                }
                Spacer(Modifier.weight(1f))
                if (!isFixing) SetupProgress(steps = steps, current = step)
                Spacer(Modifier.weight(1f))
                Spacer(Modifier.size(44.dp))
            }
            AnimatedContent(
                targetState = step,
                transitionSpec = {
                    val isForward = targetState.ordinal > initialState.ordinal
                    val enter = slideInHorizontally(tween(340)) { width -> if (isForward) width / 5 else -width / 5 } +
                        fadeIn(tween(durationMillis = 260, delayMillis = 60))
                    val exit = slideOutHorizontally(tween(260)) { width -> if (isForward) -width / 8 else width / 8 } +
                        fadeOut(tween(durationMillis = 160))
                    enter togetherWith exit
                },
                modifier = Modifier.weight(1f).fillMaxWidth(),
                label = "setup step",
            ) { shownStep ->
                Column(Modifier.fillMaxSize()) {
                    Box(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
                        if (shownStep == SetupStep.Welcome) WelcomeMarkTile()
                    }
                    SetupStepCard(
                        step = shownStep,
                        status = status,
                        isFixing = isFixing,
                        isFullAccess = isFullAccess,
                        endpointField = endpointField,
                        apiKeyField = apiKeyField,
                        modelField = modelField,
                        onAllow = onAllow,
                        onFullAccessChanged = onFullAccessChanged,
                        onContinue = onContinue,
                        onSkip = onSkip,
                    )
                }
            }
        }
    }
}

@Composable
private fun SetupStepCard(
    step: SetupStep,
    status: SetupStatus,
    isFixing: Boolean,
    isFullAccess: Boolean,
    endpointField: TextFieldState,
    apiKeyField: TextFieldState,
    modelField: TextFieldState,
    onAllow: (SetupStep) -> Unit,
    onFullAccessChanged: (Boolean) -> Unit,
    onContinue: () -> Unit,
    onSkip: () -> Unit,
) {
    val isPermission = step in setOf(SetupStep.FloatOverApps, SetupStep.Microphone, SetupStep.TapForYou, SetupStep.Notification)
    val stepIsDone = status.isDone(step)
    val cardShape = RoundedCornerShape(28.dp)
    Column(
        Modifier
            .fillMaxWidth()
            .shadow(
                elevation = 22.dp,
                shape = cardShape,
                ambientColor = PaperPalette.ink.copy(alpha = 0.10f),
                spotColor = PaperPalette.ink.copy(alpha = 0.14f),
            )
            .clip(cardShape)
            .background(PaperPalette.page)
            .border(1.dp, PaperPalette.hairline, cardShape)
            .padding(horizontal = 24.dp, vertical = 24.dp),
    ) {
        Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState())) {
            Eyebrow(step.eyebrow)
            Spacer(Modifier.height(14.dp))
            Text(
                titleFor(step, status),
                fontSize = 30.sp,
                lineHeight = 36.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = (-0.6).sp,
                color = PaperPalette.ink,
            )
            Spacer(Modifier.height(10.dp))
            Text(bodyFor(step, status), fontSize = 16.sp, lineHeight = 23.sp, color = PaperPalette.secondaryText)

            if (isPermission && stepIsDone) {
                Spacer(Modifier.height(18.dp))
                AllowedBadge()
            }
            val restrictedHint = restrictedSettingHint(step)
            if (restrictedHint != null && !stepIsDone) {
                Spacer(Modifier.height(12.dp))
                Text(
                    restrictedHint,
                    fontSize = 14.sp,
                    lineHeight = 20.sp,
                    color = PaperPalette.quietText,
                )
            }
            if (step == SetupStep.Model) {
                Spacer(Modifier.height(20.dp))
                Column(verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    SettingsTextField(
                        label = "Endpoint",
                        textFieldState = endpointField,
                        placeholder = "https://your-proxy.example.com/v1",
                        keyboardType = KeyboardType.Uri,
                        look = PaperFieldLook,
                    )
                    SettingsTextField(
                        label = "API key",
                        textFieldState = apiKeyField,
                        placeholder = "Leave empty if your proxy needs none",
                        isSecret = true,
                        look = PaperFieldLook,
                    )
                    SettingsTextField(
                        label = "Model",
                        textFieldState = modelField,
                        placeholder = "A vision model name",
                        look = PaperFieldLook,
                    )
                }
            }
            if (step == SetupStep.Mode) {
                Spacer(Modifier.height(20.dp))
                Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    PaperOptionRow(
                        title = "Auto",
                        explanation = "Does it all, but asks you before deleting, buying, sending or signing out.",
                        isSelected = !isFullAccess,
                        onSelect = { onFullAccessChanged(false) },
                    )
                    PaperOptionRow(
                        title = "Full access",
                        explanation = "Does anything you ask, without stopping to check.",
                        isSelected = isFullAccess,
                        onSelect = { onFullAccessChanged(true) },
                    )
                }
            }
        }

        Spacer(Modifier.height(24.dp))
        when {
            step == SetupStep.Welcome -> PaperPrimaryButton("Get started", onClick = onContinue)
            step == SetupStep.Done -> PaperPrimaryButton("Go to Flick", onClick = onContinue)
            isPermission && !stepIsDone -> PaperPrimaryButton("Allow", onClick = { onAllow(step) })
            step == SetupStep.Model -> PaperPrimaryButton("Continue", isEnabled = stepIsDone, onClick = onContinue)
            else -> PaperPrimaryButton("Continue", onClick = onContinue)
        }
        val canSkip = (isPermission || step == SetupStep.Model) && !stepIsDone
        if (canSkip) {
            Spacer(Modifier.height(4.dp))
            PaperQuietButton(if (isFixing) "Back to home" else "Not now", onClick = onSkip)
        }
    }
}

/**
 * Android keeps some permissions from apps that didn't come from a store until the user allows
 * them in app info: the accessibility service since Android 13, drawing over apps since Android 15.
 * The menu entry appears once the switch was tried.
 */
internal fun restrictedSettingHint(step: SetupStep, sdk: Int = Build.VERSION.SDK_INT): String? {
    val restrictedSince = when (step) {
        SetupStep.FloatOverApps -> Build.VERSION_CODES.VANILLA_ICE_CREAM
        SetupStep.TapForYou -> Build.VERSION_CODES.TIRAMISU
        else -> return null
    }
    if (sdk < restrictedSince) return null
    return "If Android won't let you, tap the switch once anyway. Then open Flick's app info, tap ⋮ and " +
        "“Allow restricted settings”, and come back."
}

private fun titleFor(step: SetupStep, status: SetupStatus): String = when (step) {
    SetupStep.Welcome -> "Meet Flick"
    SetupStep.FloatOverApps -> "Float over your apps"
    SetupStep.Microphone -> "Talk to Flick"
    SetupStep.TapForYou -> "Let Flick tap for you"
    SetupStep.Notification -> "Keep a stop button close"
    SetupStep.Model -> "Connect a model"
    SetupStep.Mode -> "How much should Flick ask?"
    SetupStep.Done -> if (status.requiredIsDone) "You're all set" else "Almost there"
}

private fun bodyFor(step: SetupStep, status: SetupStatus): String = when (step) {
    SetupStep.Welcome ->
        "Say what you need. Flick looks at your screen and taps, types and scrolls to get it done."
    SetupStep.FloatOverApps -> "So the Strip and the cursor can sit on top of anything."
    SetupStep.Microphone -> "So you can just talk to it. It only listens while Flick is on."
    SetupStep.TapForYou -> "Lets Flick tap, type and scroll to do what you ask."
    SetupStep.Notification -> "A quiet notification with a stop button. Optional."
    SetupStep.Model ->
        "Any OpenAI-compatible endpoint with a model that can see images: LiteLLM, OpenRouter, OpenCode, Ollama."
    SetupStep.Mode -> "You can change this any time in Settings."
    SetupStep.Done ->
        if (status.requiredIsDone) {
            "Turn Flick on from home, then just say what you need. It only looks at your screen while it works for you."
        } else {
            "A few things are still off. Flick will ask for them when you turn it on."
        }
}

@Composable
private fun Eyebrow(text: String) {
    Text(
        text,
        modifier = Modifier
            .clip(CircleShape)
            .background(PaperPalette.wash)
            .padding(horizontal = 12.dp, vertical = 5.dp),
        fontSize = 13.sp,
        fontWeight = FontWeight.Medium,
        color = PaperPalette.ink,
    )
}

@Composable
private fun AllowedBadge() {
    Row(
        Modifier
            .clip(CircleShape)
            .background(PaperPalette.wash)
            .padding(horizontal = 12.dp, vertical = 7.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(7.dp).clip(CircleShape).background(PaperPalette.onGreen))
        Spacer(Modifier.width(8.dp))
        Text("Allowed", fontSize = 14.sp, fontWeight = FontWeight.Medium, color = PaperPalette.ink)
    }
}

/** Thin progress pills: the current page is a longer ink pill. */
@Composable
private fun SetupProgress(steps: List<SetupStep>, current: SetupStep) {
    val currentIndex = steps.indexOf(current)
    Row(
        Modifier
            .clip(CircleShape)
            .background(PaperPalette.page)
            .border(1.dp, PaperPalette.hairline, CircleShape)
            .padding(horizontal = 12.dp, vertical = 10.dp)
            .semantics { contentDescription = "Step ${currentIndex + 1} of ${steps.size}" },
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        steps.forEachIndexed { index, _ ->
            val pillWidth by animateDpAsState(if (index == currentIndex) 22.dp else 6.dp, label = "progress")
            Box(
                Modifier
                    .width(pillWidth)
                    .height(6.dp)
                    .clip(CircleShape)
                    .background(if (index <= currentIndex) PaperPalette.ink else PaperPalette.hairline),
            )
        }
    }
}

@Composable
private fun WelcomeMarkTile() {
    val tileShape = RoundedCornerShape(32.dp)
    Box(
        Modifier
            .size(112.dp)
            .shadow(
                elevation = 20.dp,
                shape = tileShape,
                ambientColor = PaperPalette.ink.copy(alpha = 0.10f),
                spotColor = PaperPalette.ink.copy(alpha = 0.16f),
            )
            .clip(tileShape)
            .background(PaperPalette.page)
            .border(1.dp, PaperPalette.hairline, tileShape),
        contentAlignment = Alignment.Center,
    ) {
        FlickMarkGlyph(PaperPalette.ink, 54.dp)
    }
}

@Composable
private fun PaperPrimaryButton(label: String, isEnabled: Boolean = true, onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .height(56.dp)
            .alpha(if (isEnabled) 1f else 0.3f)
            .clip(CircleShape)
            .background(PaperPalette.ink)
            .clickable(enabled = isEnabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = PaperPalette.page)
    }
}

@Composable
private fun PaperQuietButton(label: String, onClick: () -> Unit) {
    Box(
        Modifier
            .fillMaxWidth()
            .height(44.dp)
            .clip(CircleShape)
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, fontSize = 15.sp, fontWeight = FontWeight.Medium, color = PaperPalette.secondaryText)
    }
}

@Composable
private fun PaperOptionRow(title: String, explanation: String, isSelected: Boolean, onSelect: () -> Unit) {
    val rowShape = RoundedCornerShape(18.dp)
    Row(
        Modifier
            .fillMaxWidth()
            .clip(rowShape)
            .background(if (isSelected) PaperPalette.wash else PaperPalette.page)
            .border(if (isSelected) 1.5.dp else 1.dp, if (isSelected) PaperPalette.ink else PaperPalette.hairline, rowShape)
            .selectable(selected = isSelected, role = Role.RadioButton, onClick = onSelect)
            .padding(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, fontSize = 16.sp, fontWeight = FontWeight.Medium, color = PaperPalette.ink)
            Text(explanation, fontSize = 14.sp, lineHeight = 20.sp, color = PaperPalette.secondaryText)
        }
        Spacer(Modifier.width(12.dp))
        if (isSelected) {
            Box(
                Modifier.size(22.dp).clip(CircleShape).background(PaperPalette.ink),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(8.dp).clip(CircleShape).background(PaperPalette.page))
            }
        } else {
            Box(Modifier.size(22.dp).border(1.5.dp, PaperPalette.quietText, CircleShape))
        }
    }
}
