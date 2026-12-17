package dev.flick.android

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.drawable.GradientDrawable
import android.view.View
import androidx.core.graphics.withTranslation

/** Flick's smoked glass, black and white only (brand/DESIGN.md), for views built from drawables. */
internal object FlickGlass {
    private const val GLASS_ALPHA = 214

    fun background(context: Context, cornerRadiusPx: Float): GradientDrawable =
        GradientDrawable(
            GradientDrawable.Orientation.TOP_BOTTOM,
            intArrayOf(Color.argb(GLASS_ALPHA, 0x2A, 0x2A, 0x2D), Color.argb(GLASS_ALPHA, 0x0B, 0x0B, 0x0C)),
        ).apply {
            cornerRadius = cornerRadiusPx
            setStroke(context.dp(1), Color.argb(30, 255, 255, 255))
        }

    /** A white pill: the one solid button ("Do it", send). */
    fun solidPill(context: Context): GradientDrawable = GradientDrawable().apply {
        setColor(Color.WHITE)
        cornerRadius = context.dp(20).toFloat()
    }

    /** A see-through pill with a faint white rim ("Cancel"). */
    fun outlinePill(context: Context): GradientDrawable = GradientDrawable().apply {
        setColor(Color.argb(20, 255, 255, 255))
        cornerRadius = context.dp(20).toFloat()
        setStroke(context.dp(1), Color.argb(70, 255, 255, 255))
    }
}

/** The Flick mark in white, as on the Strip. */
internal class FlickMarkView(context: Context, private val markHeightPx: Float) : View(context) {
    private val markPath = FlickMark.centeredPath(markHeightPx)
    private val markPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        style = Paint.Style.FILL_AND_STROKE
        strokeJoin = Paint.Join.ROUND
        strokeWidth = FlickMark.STROKE_UNITS * FlickMark.scaleForHeight(markHeightPx)
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val side = (markHeightPx * 1.4f).toInt()
        setMeasuredDimension(side, side)
    }

    override fun onDraw(canvas: Canvas) {
        canvas.withTranslation(width / 2f, height / 2f) { drawPath(markPath, markPaint) }
    }
}
