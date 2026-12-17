package dev.flick.android

/**
 * The phone's accessibility tree as a numbered table the model can act on
 * ("tap #12"), modelled on Freefall's element tables (src/freefall/elements.py).
 * The model gets the table next to the screenshot; Flick acts on the real
 * node, so a small, packed key is hit exactly instead of one key over.
 *
 * Everything here is plain Kotlin: [FlickAccessibilityService] walks the
 * nodes into [ElementCandidate]s and keeps the nodes themselves, indexed by
 * [ElementCandidate.sourceIndex].
 */

/** Where an element sits, in the order the model should prefer it. */
enum class ElementLayer(val promptMark: String?) {
    /** Android's own "allow …?" prompts: Flick never answers those. */
    PermissionPrompt("in permission prompt"),

    /** A dialog, menu or sheet on top of the app: a control behind it with the same name is covered. */
    Dialog("in dialog"),
    App(null),

    /** Status bar, navigation bar, notification shade. */
    System("system"),

    /** Keyboard keys, listed only after typing failed and tapping keys is the way left. */
    Keyboard("keyboard"),
}

enum class WindowKind { Application, InputMethod, System, Other }

/** One window on screen, as Android lists them: topmost first. */
data class WindowSummary(val kind: WindowKind, val screenBounds: PixelBounds, val packageName: String?)

/** A classified window; [zOrder] 0 is the topmost. */
data class WindowArea(val zOrder: Int, val screenBounds: PixelBounds, val layer: ElementLayer)

object WindowLayering {

    // Android's permission prompts and app installer. Protocol facts, not choices.
    private val permissionPromptPackages = setOf(
        "com.google.android.permissioncontroller",
        "com.android.permissioncontroller",
        "com.google.android.packageinstaller",
        "com.android.packageinstaller",
    )

    /**
     * [windowsTopFirst] as Android lists them. An app window above the
     * lowest one that overlaps it is a dialog (two app windows side by side
     * in split screen don't overlap, so neither is).
     */
    fun classify(windowsTopFirst: List<WindowSummary>): List<WindowArea> {
        val lowestAppWindow = windowsTopFirst.lastOrNull { it.kind == WindowKind.Application }
        return windowsTopFirst.mapIndexed { zOrder, window ->
            val layer = when {
                window.packageName in permissionPromptPackages -> ElementLayer.PermissionPrompt
                window.kind == WindowKind.InputMethod -> ElementLayer.Keyboard
                window.kind == WindowKind.Application && window !== lowestAppWindow &&
                    lowestAppWindow != null && overlaps(window.screenBounds, lowestAppWindow.screenBounds) ->
                    ElementLayer.Dialog
                window.kind == WindowKind.Application -> ElementLayer.App
                else -> ElementLayer.System
            }
            WindowArea(zOrder, window.screenBounds, layer)
        }
    }

    private fun overlaps(first: PixelBounds, second: PixelBounds): Boolean =
        first.left < second.right && second.left < first.right && first.top < second.bottom && second.top < first.bottom
}

/** One accessibility node as read, before numbering. */
data class ElementCandidate(
    val sourceIndex: Int,
    val className: String,
    val text: String?,
    val contentDescription: String?,
    val hint: String?,
    /** The view id's entry name ("send_button"): often the only name an icon button has. */
    val resourceName: String?,
    /** Text of the non-clickable children of a clickable row that has none of its own. */
    val childText: String?,
    val isShowingHintText: Boolean,
    val isEnabled: Boolean,
    val isClickable: Boolean,
    val isEditable: Boolean,
    val isCheckable: Boolean,
    val isChecked: Boolean,
    val isFocused: Boolean,
    val screenBounds: PixelBounds,
    val windowZOrder: Int,
    val layer: ElementLayer,
)

/** One numbered row of the table. */
data class ScreenElement(
    val number: Int,
    val sourceIndex: Int,
    val role: String,
    val name: String?,
    /** What an editable field holds. */
    val value: String?,
    val isEnabled: Boolean,
    /** Null when the element can't be checked. */
    val isChecked: Boolean?,
    val isFocused: Boolean,
    val isEditable: Boolean,
    val isActionable: Boolean,
    val screenBounds: PixelBounds,
    val screenshotBounds: PixelBounds,
    val windowZOrder: Int,
    val layer: ElementLayer,
    /** Every name the element goes by, for the safety gate. */
    val safetyText: String,
)

object ElementRoles {
    /** A short role from the node's class and flags, the same way for the table and the live re-read. */
    fun roleFor(className: String, isEditable: Boolean, isCheckable: Boolean, isClickable: Boolean): String {
        val simpleClassName = className.substringAfterLast('.')
        return when {
            isEditable -> "field"
            simpleClassName.endsWith("Switch") || simpleClassName == "ToggleButton" -> "switch"
            simpleClassName.endsWith("CheckBox") -> "checkbox"
            simpleClassName.endsWith("RadioButton") -> "radio"
            simpleClassName.endsWith("SeekBar") || simpleClassName.endsWith("Slider") -> "slider"
            isCheckable -> "checkbox"
            simpleClassName.contains("Button") -> "button"
            isClickable && simpleClassName.contains("Image") -> "button"
            simpleClassName.contains("Tab") && isClickable -> "tab"
            isClickable -> "item"
            simpleClassName.contains("Image") -> "image"
            else -> "text"
        }
    }
}

class ElementTable(
    val elements: List<ScreenElement>,
    val windows: List<WindowArea>,
    /** True when more elements were on screen than the table could hold. */
    val wasTruncated: Boolean,
) {
    fun element(number: Int): ScreenElement? = elements.getOrNull(number - 1)?.takeIf { it.number == number }

    /** The smallest element under a screen point: what a pixel tap there would hit. */
    fun smallestElementAt(point: ScreenPoint): ScreenElement? =
        topWindowAt(point)?.let { window ->
            elements
                .filter { it.windowZOrder == window.zOrder && it.screenBounds.contains(point.x, point.y) }
                .minByOrNull { it.screenBounds.area }
        }

    fun topWindowAt(point: ScreenPoint): WindowArea? =
        windows.firstOrNull { it.screenBounds.contains(point.x, point.y) }

    /**
     * Compact lines like `#12 button "7" @96,1010 130x120`: the point is the
     * element's centre in screenshot pixels, so the model can match ids to
     * the image.
     */
    fun promptLines(): List<String> = elements.map { element ->
        buildString {
            append('#').append(element.number).append(' ').append(element.role)
            element.name?.let { append(' ').append(quoted(it)) }
            element.value?.let { append(" = ").append(quoted(it)) }
            when (element.isChecked) {
                true -> append(" (on)")
                false -> append(" (off)")
                null -> Unit
            }
            if (element.isFocused && element.isEditable) append(" (focused)")
            if (!element.isEnabled) append(" (disabled)")
            element.layer.promptMark?.let { append(" (").append(it).append(')') }
            val bounds = element.screenshotBounds
            append(" @").append(bounds.centerX.toInt()).append(',').append(bounds.centerY.toInt())
            append(' ').append(bounds.width).append('x').append(bounds.height)
        }
    }

    private fun quoted(text: String): String = "\"" + text.take(PROMPT_TEXT_CHARACTERS).replace('"', '\'') + "\""

    private companion object {
        const val PROMPT_TEXT_CHARACTERS = 60
    }
}

object ElementTableBuilder {

    const val MAXIMUM_ELEMENTS = 150

    /**
     * Numbers the elements the screenshot can show: on screen, not covered by
     * a window above them, dialogs before the app, actionable and enabled
     * before plain text, then in reading order. At most [maximumElements].
     */
    fun build(
        candidates: List<ElementCandidate>,
        windows: List<WindowArea>,
        geometry: ScreenGeometry,
        maximumElements: Int = MAXIMUM_ELEMENTS,
    ): ElementTable {
        val visibleCandidates = candidates.filter { candidate ->
            val bounds = candidate.screenBounds
            !bounds.isEmpty &&
                bounds.centerX >= 0 && bounds.centerX < geometry.screenWidth &&
                bounds.centerY >= 0 && bounds.centerY < geometry.screenHeight &&
                !isCoveredByAWindowAbove(candidate, windows) &&
                (isActionable(candidate) || nameOf(candidate) != null)
        }
        val rankedCandidates = visibleCandidates.withIndex().sortedWith(
            compareBy<IndexedValue<ElementCandidate>>(
                { layerRank(it.value.layer) },
                { it.value.windowZOrder },
                { if (isActionable(it.value)) 0 else 1 },
                { it.index },
            ),
        ).map { it.value }

        val numberedElements = rankedCandidates.take(maximumElements).mapIndexed { index, candidate ->
            toElement(number = index + 1, candidate = candidate, geometry = geometry)
        }
        return ElementTable(numberedElements, windows, wasTruncated = rankedCandidates.size > maximumElements)
    }

    private fun layerRank(layer: ElementLayer): Int = when (layer) {
        ElementLayer.PermissionPrompt, ElementLayer.Dialog -> 0
        ElementLayer.App -> 1
        ElementLayer.System -> 2
        ElementLayer.Keyboard -> 3
    }

    private fun isCoveredByAWindowAbove(candidate: ElementCandidate, windows: List<WindowArea>): Boolean =
        windows.any { window ->
            window.zOrder < candidate.windowZOrder &&
                window.screenBounds.contains(candidate.screenBounds.centerX, candidate.screenBounds.centerY)
        }

    private fun isActionable(candidate: ElementCandidate): Boolean =
        candidate.isEnabled && (candidate.isClickable || candidate.isEditable || candidate.isCheckable)

    private fun toElement(number: Int, candidate: ElementCandidate, geometry: ScreenGeometry): ScreenElement {
        val value = if (candidate.isEditable && !candidate.isShowingHintText) cleanText(candidate.text) else null
        return ScreenElement(
            number = number,
            sourceIndex = candidate.sourceIndex,
            role = ElementRoles.roleFor(
                candidate.className,
                candidate.isEditable,
                candidate.isCheckable,
                candidate.isClickable,
            ),
            name = nameOf(candidate),
            value = value,
            isEnabled = candidate.isEnabled,
            isChecked = if (candidate.isCheckable) candidate.isChecked else null,
            isFocused = candidate.isFocused,
            isEditable = candidate.isEditable,
            isActionable = isActionable(candidate),
            screenBounds = candidate.screenBounds,
            screenshotBounds = geometry.toScreenshot(candidate.screenBounds),
            windowZOrder = candidate.windowZOrder,
            layer = candidate.layer,
            safetyText = listOfNotNull(
                cleanText(candidate.text),
                cleanText(candidate.contentDescription),
                cleanText(candidate.hint),
                humanizedResourceName(candidate.resourceName),
                cleanText(candidate.childText),
            ).joinToString(" | "),
        )
    }

    /** A field is named by its label or hint (its text is its value); anything else by what it shows. */
    private fun nameOf(candidate: ElementCandidate): String? {
        val shownText = if (candidate.isEditable) null else cleanText(candidate.text)
        return shownText
            ?: cleanText(candidate.contentDescription)
            ?: (if (candidate.isEditable) cleanText(candidate.hint) else null)
            ?: cleanText(candidate.childText)
            ?: humanizedResourceName(candidate.resourceName)
    }

    /** "com.example:id/send_button" -> "send button". */
    private fun humanizedResourceName(resourceName: String?): String? =
        resourceName?.substringAfterLast('/')?.replace('_', ' ')?.let(::cleanText)

    /**
     * One line of printable text. Invisible format characters (zero-width
     * spaces, direction marks) are dropped rather than spaced, so "Se​nd"
     * still reads as "Send" to the safety gate; line breaks become spaces, so
     * screen text can't forge rows of its own.
     */
    fun cleanText(text: String?): String? {
        if (text == null) return null
        val printableText = buildString {
            for (character in text) {
                when {
                    Character.getType(character) == Character.FORMAT.toInt() -> Unit
                    character.isISOControl() || character.isWhitespace() -> append(' ')
                    else -> append(character)
                }
            }
        }
        return printableText.split(' ').filter { it.isNotEmpty() }.joinToString(" ")
            .take(MAXIMUM_TEXT_CHARACTERS)
            .ifEmpty { null }
    }

    private const val MAXIMUM_TEXT_CHARACTERS = 200
}

/** What a node looks like right now, read again just before Flick acts on it. */
data class LiveElementState(val role: String, val screenBounds: PixelBounds, val isVisibleToUser: Boolean)

object ElementFreshness {
    /**
     * Null when [live] is still the element the model chose from the table;
     * otherwise why not. A changed role or position means the screen moved
     * on, and acting would hit something else.
     */
    fun staleReason(listed: ScreenElement, live: LiveElementState?): String? = when {
        live == null -> "#${listed.number} is gone from the screen"
        !live.isVisibleToUser -> "#${listed.number} is no longer visible"
        live.role != listed.role -> "#${listed.number} changed from a ${listed.role} to a ${live.role}"
        live.screenBounds != listed.screenBounds -> "#${listed.number} moved"
        else -> null
    }
}
