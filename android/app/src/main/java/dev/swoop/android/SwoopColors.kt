package dev.swoop.android

/** Colours shared by the Compose setup screen and the overlay views, as ARGB ints. */
internal object SwoopColors {
    const val CURSOR_BLUE = 0xFF2F6FF6.toInt()
    const val PRIMARY_TEXT = 0xFF0B1220.toInt()

    // The "ask" / "start swoop" pill: the sky gradient from Swoop's icon, with white text.
    const val PILL_TOP_BLUE = 0xFF7CCBFF.toInt()
    const val PILL_MIDDLE_BLUE = 0xFF4C95FF.toInt()
    const val PILL_BOTTOM_BLUE = 0xFF2F62F2.toInt()
    const val PILL_BORDER = 0xFF2A56D8.toInt()
    const val PILL_TEXT = 0xFFFFFFFF.toInt()
}
