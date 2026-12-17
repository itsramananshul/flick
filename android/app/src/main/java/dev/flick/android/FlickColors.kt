package dev.flick.android

/** Colours shared by the Compose setup screen and the overlay views, as ARGB ints. */
internal object FlickColors {
    // The on-screen cursor stays blue so it stands out over any app.
    const val CURSOR_BLUE = 0xFF2F6FF6.toInt()
    const val PRIMARY_TEXT = 0xFF111111.toInt()

    // The "ask" / "start flick" pill: black, like Flick's logo, with white text.
    const val PILL_TOP = 0xFF2B2B2B.toInt()
    const val PILL_MIDDLE = 0xFF171717.toInt()
    const val PILL_BOTTOM = 0xFF0A0A0A.toInt()
    const val PILL_BORDER = 0xFF000000.toInt()
    const val PILL_TEXT = 0xFFFFFFFF.toInt()
}
