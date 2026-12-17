package dev.flick.android

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.drawIntoCanvas
import androidx.compose.ui.graphics.nativeCanvas
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** Black smoked glass, black and white only (brand/DESIGN.md): the app after onboarding. */
internal object FlickPalette {
    val pageBackground = Color(0xFF0B0B0C)
    val pageGlow = Color(0xFF1A1A1D)
    val glassTop = Color(0xFF1E1E21)
    val glassBottom = Color(0xFF131315)
    val glassRim = Color(0x1AFFFFFF)
    val glassHighlight = Color(0x24FFFFFF)
    val cardBackground = Color(0xFF161618)
    val hairline = Color(0x14FFFFFF)
    val fieldBackground = Color(0xFF0E0E10)
    val primaryText = Color.White
    val secondaryText = Color(0xFF9A9AA0)
    val tertiaryText = Color(0xFF6E6E73)
    val cursorBlue = Color(FlickColors.CURSOR_BLUE)
    val ink = Color(0xFF0B0B0C)

    /** The one solid thing on a dark page: white pills, selected states. */
    val solid = Color.White
    val onGreen = Color(0xFF34C46A)
    val glassBrush = Brush.verticalGradient(listOf(glassTop, glassBottom))
    val pageBrush = Brush.verticalGradient(listOf(pageGlow, pageBackground, pageBackground))
}

/** Paper white with ink: the first-run onboarding pages. */
internal object PaperPalette {
    val page = Color.White
    val ink = Color(0xFF0B0B0C)
    val wash = Color(0xFFF2F2F3)
    val hairline = Color(0xFFE7E7E9)
    val quietText = Color(0xFF9A9AA0)
    val secondaryText = Color(0xFF6E6E73)
    val onGreen = Color(0xFF34C46A)
}

/** A round icon button. Dark glass on the app; white with a hairline on paper. */
@Composable
internal fun RoundIconButton(
    contentDescription: String,
    onClick: () -> Unit,
    isOnPaper: Boolean,
    modifier: Modifier = Modifier,
    icon: DrawScope.(Color) -> Unit,
) {
    val iconColor = if (isOnPaper) PaperPalette.ink else FlickPalette.primaryText
    Box(
        modifier
            .size(44.dp)
            .clip(CircleShape)
            .then(
                if (isOnPaper) {
                    Modifier.background(PaperPalette.page).border(1.dp, PaperPalette.hairline, CircleShape)
                } else {
                    Modifier.background(FlickPalette.glassBrush).border(1.dp, FlickPalette.glassRim, CircleShape)
                },
            )
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { this.contentDescription = contentDescription },
        contentAlignment = Alignment.Center,
    ) {
        Canvas(Modifier.size(20.dp)) { icon(iconColor) }
    }
}

/** A left chevron: back. */
internal fun DrawScope.backChevron(color: Color) {
    val unit = size.minDimension / 20f
    val stroke = 2f * unit
    val center = Offset(size.width / 2f - unit, size.height / 2f)
    drawLine(color, center + Offset(3.5f * unit, -6.5f * unit), center + Offset(-3f * unit, 0f), stroke, StrokeCap.Round)
    drawLine(color, center + Offset(-3f * unit, 0f), center + Offset(3.5f * unit, 6.5f * unit), stroke, StrokeCap.Round)
}

/** Two sliders: settings. */
internal fun DrawScope.sliders(color: Color, knobFill: Color) {
    val unit = size.minDimension / 20f
    val stroke = 1.7f * unit
    val left = 2f * unit
    val right = size.width - 2f * unit
    val topY = 6.5f * unit
    val bottomY = 13.5f * unit
    drawLine(color, Offset(left, topY), Offset(right, topY), stroke, StrokeCap.Round)
    drawLine(color, Offset(left, bottomY), Offset(right, bottomY), stroke, StrokeCap.Round)
    val knobRadius = 2.9f * unit
    for (knob in listOf(Offset(13f * unit, topY), Offset(7f * unit, bottomY))) {
        drawCircle(knobFill, knobRadius, knob)
        drawCircle(color, knobRadius, knob, style = Stroke(stroke))
    }
}

/** Flick's curved-sail mark, [height] tall, centred in its box. */
@Composable
internal fun FlickMarkGlyph(color: Color, height: Dp, modifier: Modifier = Modifier, alpha: () -> Float = { 1f }) {
    val markPaint = remember {
        android.graphics.Paint(android.graphics.Paint.ANTI_ALIAS_FLAG).apply {
            style = android.graphics.Paint.Style.FILL_AND_STROKE
            strokeJoin = android.graphics.Paint.Join.ROUND
        }
    }
    Spacer(
        modifier
            .size(height * 1.25f)
            .drawWithCache {
                // Built once per size, so redraws (the ring ticks next to it) allocate nothing.
                val heightPx = height.toPx()
                val markPath = FlickMark.centeredPath(heightPx)
                markPaint.strokeWidth = FlickMark.STROKE_UNITS * FlickMark.scaleForHeight(heightPx)
                onDrawBehind {
                    markPaint.color = color.copy(alpha = color.alpha * alpha().coerceIn(0f, 1f)).toArgb()
                    drawIntoCanvas { canvas ->
                        canvas.nativeCanvas.save()
                        canvas.nativeCanvas.translate(size.width / 2f, size.height / 2f)
                        canvas.nativeCanvas.drawPath(markPath, markPaint)
                        canvas.nativeCanvas.restore()
                    }
                }
            },
    )
}
