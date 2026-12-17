package dev.flick.android

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.FloatState
import androidx.compose.runtime.State
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlin.math.sin

private val ControlSize = 272.dp
private val DiscSize = 204.dp
private val RingInset = 6.dp

/**
 * Home: one control built around the Flick mark that turns Flick on and off, what it is doing
 * underneath, and a status line with the mode and model. Everything else lives in Settings.
 */
@Composable
internal fun FlickHome(
    flickIsRunning: Boolean,
    isStarting: Boolean,
    setupIsComplete: Boolean,
    isAlwaysListening: Boolean,
    isFullAccess: Boolean,
    modelName: String,
    onControlTap: () -> Unit,
    onOpenSettings: () -> Unit,
    linkTargetName: String? = null,
) {
    val clock = rememberWaveClock(isRunning = flickIsRunning || isStarting)
    val onAmount = animateFloatAsState(
        targetValue = if (flickIsRunning) 1f else 0f,
        animationSpec = tween(durationMillis = if (flickIsRunning) 1400 else 650, easing = FastOutSlowInEasing),
        label = "Flick on",
    )
    val dotsAreShowing by remember { derivedStateOf { onAmount.value > 0f } }
    val ripple = remember { RippleWaves() }
    val density = LocalDensity.current.density
    val discCenterInRoot = remember { mutableStateOf(Offset.Unspecified) }
    val fieldOriginInRoot = remember { floatArrayOf(0f, 0f) }

    fun placeRipple() {
        val center = discCenterInRoot.value
        if (center == Offset.Unspecified) return
        ripple.centerXDp = (center.x - fieldOriginInRoot[0]) / density
        ripple.centerYDp = (center.y - fieldOriginInRoot[1]) / density
        ripple.clearRadiusDp = ControlSize.value / 2f
    }

    Box(
        Modifier
            .fillMaxSize()
            .onGloballyPositioned { coordinates ->
                val origin = coordinates.positionInRoot()
                fieldOriginInRoot[0] = origin.x
                fieldOriginInRoot[1] = origin.y
                placeRipple()
            }
            .drawWithCache {
                // A soft spotlight behind the control, grey only.
                val center = discCenterInRoot.value
                val localCenter = if (center == Offset.Unspecified) {
                    Offset(size.width / 2f, size.height / 2f)
                } else {
                    center - Offset(fieldOriginInRoot[0], fieldOriginInRoot[1])
                }
                val spotlightRadius = 380.dp.toPx()
                val spotlight = Brush.radialGradient(
                    listOf(Color(0xFF1D1D21), FlickPalette.pageBackground),
                    localCenter,
                    spotlightRadius,
                )
                onDrawBehind {
                    drawRect(FlickPalette.pageBackground)
                    drawCircle(spotlight, spotlightRadius, localCenter)
                }
            },
    ) {
        if (dotsAreShowing) {
            DotWaveField(
                clock = clock,
                intensity = ripple,
                dotColor = Color.White,
                lightestAlpha = 0.12f,
                darkestAlpha = 0.48f,
                strength = { onAmount.value },
                modifier = Modifier.fillMaxSize(),
            )
        }
        Column(
            Modifier
                .fillMaxSize()
                .safeDrawingPadding()
                .padding(horizontal = 20.dp, vertical = 12.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            HomeTopBar(onOpenSettings)
            Spacer(Modifier.weight(1f))
            FlickControl(
                flickIsRunning = flickIsRunning,
                isStarting = isStarting,
                onAmount = onAmount,
                clock = clock,
                onClick = onControlTap,
                onDiscPositioned = { coordinates ->
                    val topLeft = coordinates.positionInRoot()
                    discCenterInRoot.value = topLeft + Offset(coordinates.size.width / 2f, coordinates.size.height / 2f)
                    placeRipple()
                },
            )
            Spacer(Modifier.height(36.dp))
            HomeStateText(
                title = when {
                    flickIsRunning -> "Flick is on"
                    isStarting -> "Starting"
                    else -> "Off"
                },
                subtitle = when {
                    flickIsRunning && isAlwaysListening -> "Say what you need"
                    flickIsRunning -> "Hold the Strip to talk"
                    isStarting -> "Allow screen sharing to begin"
                    !setupIsComplete -> "Finish setup to turn on"
                    else -> "Tap to turn on"
                },
            )
            Spacer(Modifier.weight(1.25f))
            HomeStatusLine(
                flickIsRunning = flickIsRunning,
                isFullAccess = isFullAccess,
                modelName = modelName,
                onClick = onOpenSettings,
            )
            if (linkTargetName != null) {
                // Flick Link: requests go to this device unless another is named.
                Spacer(Modifier.height(8.dp))
                dev.flick.android.link.LinkTargetChip(linkTargetName)
            }
            Spacer(Modifier.height(8.dp))
        }
    }
}

@Composable
private fun HomeTopBar(onOpenSettings: () -> Unit) {
    Row(Modifier.fillMaxWidth().height(48.dp), verticalAlignment = Alignment.CenterVertically) {
        FlickMarkGlyph(Color.White, 17.dp)
        Spacer(Modifier.width(4.dp))
        Text(
            "Flick",
            fontSize = 20.sp,
            fontWeight = FontWeight.SemiBold,
            letterSpacing = (-0.2).sp,
            color = FlickPalette.primaryText,
        )
        Spacer(Modifier.weight(1f))
        RoundIconButton(contentDescription = "Settings", onClick = onOpenSettings, isOnPaper = false) { iconColor ->
            sliders(iconColor, knobFill = FlickPalette.glassTop)
        }
    }
}

/**
 * The big control: a smoked-glass disc with the mark, inside a thin ring. Off, the mark is dim and
 * the ring a faint track. Starting, a short arc circles. On, the ring draws itself closed and breathes.
 */
@Composable
private fun FlickControl(
    flickIsRunning: Boolean,
    isStarting: Boolean,
    onAmount: State<Float>,
    clock: FloatState,
    onClick: () -> Unit,
    onDiscPositioned: (LayoutCoordinates) -> Unit,
) {
    val interactionSource = remember { MutableInteractionSource() }
    val isPressed by interactionSource.collectIsPressedAsState()
    val pressScale = animateFloatAsState(
        targetValue = if (isPressed) 0.955f else 1f,
        animationSpec = spring(dampingRatio = 0.55f, stiffness = Spring.StiffnessMediumLow),
        label = "press",
    )
    val markAlpha = animateFloatAsState(
        targetValue = when {
            flickIsRunning -> 1f
            isStarting -> 0.75f
            else -> 0.36f
        },
        animationSpec = tween(durationMillis = 600),
        label = "mark",
    )
    Box(
        Modifier
            .size(ControlSize)
            // Its own layer: the ring's ticks redraw only the ring.
            .graphicsLayer {}
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
                onClickLabel = if (flickIsRunning) "Turn off Flick" else "Turn on Flick",
                onClick = onClick,
            )
            .semantics {
                contentDescription = "Flick"
                stateDescription = when {
                    flickIsRunning -> "On"
                    isStarting -> "Starting"
                    else -> "Off"
                }
            }
            .drawWithCache {
                val ringStrokePx = 1.5.dp.toPx()
                val trackStroke = Stroke(ringStrokePx)
                val arcStroke = Stroke(ringStrokePx, cap = StrokeCap.Round)
                val ringInsetPx = RingInset.toPx()
                val ringTopLeft = Offset(ringInsetPx, ringInsetPx)
                val ringSize = Size(size.width - 2 * ringInsetPx, size.height - 2 * ringInsetPx)
                val ringRadius = ringSize.minDimension / 2f
                onDrawBehind {
                    drawCircle(Color.White.copy(alpha = 0.09f), ringRadius, style = trackStroke)
                    val seconds = clock.floatValue
                    val shownAmount = onAmount.value
                    if (shownAmount > 0f) {
                        val breath = 0.5f + 0.5f * sin(seconds * TWO_PI / BREATH_SECONDS)
                        drawArc(
                            color = Color.White.copy(alpha = 0.7f + 0.3f * breath),
                            startAngle = -90f,
                            sweepAngle = 360f * shownAmount,
                            useCenter = false,
                            topLeft = ringTopLeft,
                            size = ringSize,
                            style = arcStroke,
                        )
                    } else if (isStarting) {
                        drawArc(
                            color = Color.White.copy(alpha = 0.8f),
                            startAngle = -90f + (seconds * 240f) % 360f,
                            sweepAngle = 62f,
                            useCenter = false,
                            topLeft = ringTopLeft,
                            size = ringSize,
                            style = arcStroke,
                        )
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size(DiscSize)
                .onGloballyPositioned(onDiscPositioned)
                .graphicsLayer {
                    scaleX = pressScale.value
                    scaleY = pressScale.value
                }
                .clip(CircleShape)
                .background(Brush.verticalGradient(listOf(Color(0xFF2C2C30), FlickPalette.pageBackground)))
                .border(1.dp, FlickPalette.glassRim, CircleShape)
                .drawWithCache {
                    val highlightStroke = Stroke(1.dp.toPx(), cap = StrokeCap.Round)
                    val insetPx = 1.5.dp.toPx()
                    val highlightTopLeft = Offset(insetPx, insetPx)
                    val highlightSize = Size(size.width - 2 * insetPx, size.height - 2 * insetPx)
                    onDrawBehind {
                        // The glass's top edge catching the light.
                        drawArc(
                            color = FlickPalette.glassHighlight,
                            startAngle = 205f,
                            sweepAngle = 130f,
                            useCenter = false,
                            topLeft = highlightTopLeft,
                            size = highlightSize,
                            style = highlightStroke,
                        )
                    }
                },
            contentAlignment = Alignment.Center,
        ) {
            FlickMarkGlyph(Color.White, 66.dp, alpha = { markAlpha.value })
        }
    }
}

@Composable
private fun HomeStateText(title: String, subtitle: String) {
    AnimatedContent(
        targetState = title to subtitle,
        transitionSpec = {
            (fadeIn(tween(durationMillis = 280, delayMillis = 80)) + slideInVertically(tween(320)) { it / 8 }) togetherWith
                fadeOut(tween(durationMillis = 160))
        },
        label = "home state",
    ) { (shownTitle, shownSubtitle) ->
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                shownTitle,
                fontSize = 36.sp,
                lineHeight = 40.sp,
                fontWeight = FontWeight.SemiBold,
                letterSpacing = (-0.8).sp,
                color = FlickPalette.primaryText,
                textAlign = TextAlign.Center,
            )
            Text(
                shownSubtitle,
                fontSize = 16.sp,
                lineHeight = 22.sp,
                color = FlickPalette.secondaryText,
                textAlign = TextAlign.Center,
            )
        }
    }
}

/** Mode and model in one quiet pill; tapping it opens Settings. */
@Composable
private fun HomeStatusLine(flickIsRunning: Boolean, isFullAccess: Boolean, modelName: String, onClick: () -> Unit) {
    val modeLabel = if (isFullAccess) "Full access" else "Auto"
    val modelLabel = modelName.trim().ifEmpty { "No model yet" }
    Row(
        Modifier
            .clip(CircleShape)
            .background(FlickPalette.glassBrush)
            .border(1.dp, FlickPalette.glassRim, CircleShape)
            .clickable(role = Role.Button, onClickLabel = "Open settings", onClick = onClick)
            .semantics { contentDescription = "$modeLabel mode, model $modelLabel" }
            .padding(start = 16.dp, end = 12.dp, top = 11.dp, bottom = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(6.dp)
                .clip(CircleShape)
                .background(if (flickIsRunning) FlickPalette.onGreen else FlickPalette.tertiaryText),
        )
        Spacer(Modifier.width(10.dp))
        Text(
            modeLabel,
            fontSize = 14.sp,
            fontWeight = FontWeight.Medium,
            color = FlickPalette.primaryText,
        )
        Text("  ·  ", fontSize = 14.sp, color = FlickPalette.tertiaryText)
        Text(
            modelLabel,
            modifier = Modifier.widthIn(max = 180.dp),
            fontSize = 14.sp,
            color = FlickPalette.secondaryText,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.width(6.dp))
        Canvas(Modifier.size(14.dp)) {
            scale(scaleX = -1f, scaleY = 1f) { backChevron(FlickPalette.tertiaryText) }
        }
    }
}

private const val TWO_PI = 6.2831855f
private const val BREATH_SECONDS = 4.2f
