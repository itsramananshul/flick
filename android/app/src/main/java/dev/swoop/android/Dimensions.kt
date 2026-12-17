package dev.swoop.android

import android.content.Context
import android.util.TypedValue
import android.view.View
import kotlin.math.roundToInt

/** Density-independent pixels to screen pixels. */
internal fun Context.dp(value: Float): Float =
    TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, value, resources.displayMetrics)

internal fun Context.dp(value: Int): Int = dp(value.toFloat()).roundToInt()

internal fun View.dp(value: Float): Float = context.dp(value)
