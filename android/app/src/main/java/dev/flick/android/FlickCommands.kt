package dev.flick.android

import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.flow

/**
 * Flick's reply grammar, modelled on the desktop agent's command lines
 * (src/flick/brain/prompt.py, src/flick/commands.py): the model writes one command
 * per line, and each line runs the moment it is complete while the model
 * keeps writing. Any other line is what Flick says.
 *
 * A command must be the whole line in its exact form, so ordinary speech
 * like "tap the plus at the bottom" or "open the clock and tap alarms" stays
 * speech and never turns into an action.
 */

enum class ScrollDirection { Up, Down, Left, Right }

/** What a command aims at: a numbered element from the table, or a pixel of the screenshot. */
sealed interface CommandTarget {
    data class Element(val number: Int) : CommandTarget
    data class Pixel(val x: Double, val y: Double) : CommandTarget
}

sealed interface FlickCommand {
    /** Something Flick does to the phone (needs "tap for you"). */
    sealed interface DeviceAction : FlickCommand

    /**
     * [expectedLabel] is the name the model read for element #N. Flick checks it
     * against the live element before tapping, so a wrong number on a packed
     * keypad is refused instead of pressing the wrong key.
     */
    data class Tap(val target: CommandTarget, val expectedLabel: String? = null) : DeviceAction

    /** Replaces the text of [field], or of the field that already has focus when null. */
    data class Type(val field: CommandTarget.Element?, val text: String) : DeviceAction

    /** The keyboard's enter or search key, in the focused field. */
    data object Enter : DeviceAction

    data class Focus(val element: CommandTarget.Element) : DeviceAction

    data class Scroll(val direction: ScrollDirection) : DeviceAction

    data class OpenApp(val appName: String) : DeviceAction

    data object Back : DeviceAction

    data object Home : DeviceAction

    /** Gives a loading screen a moment, then Flick looks again. */
    data class Wait(val millis: Long) : DeviceAction

    /** Show-me mode: the cursor points, the user taps. */
    data class Point(val target: CommandTarget, val label: String?) : FlickCommand

    /** The task is finished. */
    data object Done : FlickCommand

    /** Overheard speech that wasn't meant for Flick. */
    data object Ignore : FlickCommand
}

/**
 * True when nothing after this command may run in the same turn: the screen
 * changes a lot (or Flick waits for the user), so later lines were planned
 * on a screen that is gone. A tap can do that too, which Flick measures.
 */
val FlickCommand.alwaysEndsTurn: Boolean
    get() = when (this) {
        is FlickCommand.Tap, is FlickCommand.Type, is FlickCommand.Focus -> false
        FlickCommand.Enter, is FlickCommand.Scroll, is FlickCommand.OpenApp, FlickCommand.Back,
        FlickCommand.Home, is FlickCommand.Wait, is FlickCommand.Point, FlickCommand.Done, FlickCommand.Ignore,
        -> true
    }

object CommandLineParser {

    private const val TARGET = """(?:#(\d+)|(\d+(?:\.\d+)?)\s*[\s,]\s*(\d+(?:\.\d+)?))"""
    private const val QUOTED = """[“"](.*)[”"]"""

    private val tapPattern = Regex("""^tap\s+$TARGET(?:\s+$QUOTED)?$""", RegexOption.IGNORE_CASE)
    private val typePattern = Regex("""^type\s+(?:#(\d+)\s+)?$QUOTED$""", RegexOption.IGNORE_CASE)
    private val focusPattern = Regex("""^focus\s+#(\d+)$""", RegexOption.IGNORE_CASE)
    private val pointPattern = Regex("""^point\s+$TARGET(?:\s+$QUOTED)?$""", RegexOption.IGNORE_CASE)
    private val scrollPattern = Regex("""^scroll\s+(up|down|left|right)$""", RegexOption.IGNORE_CASE)
    private val openPattern = Regex("""^open\s+$QUOTED$""", RegexOption.IGNORE_CASE)
    private val waitPattern = Regex("""^wait(?:\s+(\d+)\s*(?:ms)?)?$""", RegexOption.IGNORE_CASE)
    private val listMarkerPattern = Regex("""^(?:[-*•>]\s+)+""")

    const val DEFAULT_WAIT_MILLIS = 1_000L
    private const val MAXIMUM_WAIT_MILLIS = 5_000L
    private const val MINIMUM_WAIT_MILLIS = 100L

    /** The command [line] spells out exactly, or null when it is speech (or a malformed command). */
    fun parse(line: String): FlickCommand? {
        val commandText = normalized(line)
        if (commandText.isEmpty()) return null
        when (commandText.lowercase()) {
            "enter", "press enter" -> return FlickCommand.Enter
            "back" -> return FlickCommand.Back
            "home" -> return FlickCommand.Home
            "done" -> return FlickCommand.Done
            "ignore" -> return FlickCommand.Ignore
        }
        tapPattern.matchEntire(commandText)?.let { match ->
            val expectedLabel = unescaped(match.groupValues[4]).trim().takeIf { it.isNotEmpty() }
            return FlickCommand.Tap(target(match.groupValues[1], match.groupValues[2], match.groupValues[3]), expectedLabel)
        }
        typePattern.matchEntire(commandText)?.let { match ->
            val textToType = unescaped(match.groupValues[2])
            if (textToType.isEmpty()) return null
            val field = match.groupValues[1].takeIf { it.isNotEmpty() }?.let { CommandTarget.Element(it.toInt()) }
            return FlickCommand.Type(field, textToType)
        }
        focusPattern.matchEntire(commandText)?.let { match ->
            return FlickCommand.Focus(CommandTarget.Element(match.groupValues[1].toInt()))
        }
        pointPattern.matchEntire(commandText)?.let { match ->
            val label = unescaped(match.groupValues[4]).trim().takeIf { it.isNotEmpty() }
            return FlickCommand.Point(target(match.groupValues[1], match.groupValues[2], match.groupValues[3]), label)
        }
        scrollPattern.matchEntire(commandText)?.let { match ->
            return FlickCommand.Scroll(ScrollDirection.entries.first { it.name.equals(match.groupValues[1], ignoreCase = true) })
        }
        openPattern.matchEntire(commandText)?.let { match ->
            val appName = unescaped(match.groupValues[1]).trim()
            return if (appName.isEmpty()) null else FlickCommand.OpenApp(appName)
        }
        waitPattern.matchEntire(commandText)?.let { match ->
            val millis = match.groupValues[1].toLongOrNull() ?: DEFAULT_WAIT_MILLIS
            return FlickCommand.Wait(millis.coerceIn(MINIMUM_WAIT_MILLIS, MAXIMUM_WAIT_MILLIS))
        }
        return null
    }

    /** Models dress lines up as list items or inline code; a lone trailing full stop is harmless too. */
    private fun normalized(line: String): String {
        var commandText = line.trim().replace(listMarkerPattern, "").trim().trim('`').trim()
        if (commandText.endsWith('.') && !commandText.endsWith("..")) commandText = commandText.dropLast(1).trimEnd()
        return commandText
    }

    private fun target(elementNumber: String, pixelX: String, pixelY: String): CommandTarget =
        if (elementNumber.isNotEmpty()) {
            CommandTarget.Element(elementNumber.toInt())
        } else {
            CommandTarget.Pixel(pixelX.toDouble(), pixelY.toDouble())
        }

    private fun unescaped(quotedText: String): String = quotedText.replace("\\\"", "\"").replace("\\\\", "\\")
}

/** One complete line of a reply. */
sealed interface ReplyLine {
    data class Command(val command: FlickCommand, val writtenLine: String) : ReplyLine
    data class Speech(val text: String) : ReplyLine
}

/**
 * Turns a reply streamed in arbitrary chunks into complete lines, as soon as
 * each line ends. A chunk may stop in the middle of a line, or of a word;
 * that line waits for the rest. Reasoning models sometimes think out loud
 * in <think> blocks: that is never spoken or run, even across lines.
 */
class StreamingReplyParser {

    private val pendingText = StringBuilder()
    private var isInsideReasoning = false

    fun feed(chunk: String): List<ReplyLine> {
        pendingText.append(chunk)
        val completeLines = mutableListOf<ReplyLine>()
        while (true) {
            val lineEnd = pendingText.indexOf("\n")
            if (lineEnd < 0) break
            val line = pendingText.substring(0, lineEnd)
            pendingText.delete(0, lineEnd + 1)
            replyLineFor(line)?.let(completeLines::add)
        }
        return completeLines
    }

    /** The last line, which has no line break after it. */
    fun finish(): List<ReplyLine> {
        val lastLine = pendingText.toString()
        pendingText.clear()
        return listOfNotNull(replyLineFor(lastLine))
    }

    private fun replyLineFor(rawLine: String): ReplyLine? {
        val visibleLine = withoutReasoning(rawLine.trimEnd('\r')).trim()
        if (visibleLine.isEmpty()) return null
        CommandLineParser.parse(visibleLine)?.let { return ReplyLine.Command(it, visibleLine) }
        // A code fence, or the language tag after one, is formatting, not speech.
        if (visibleLine.startsWith("```")) return null
        val speech = visibleLine.replace(Regex("""^(?:[-*•>#]+\s*)+"""), "").replace("**", "").trim()
        return if (speech.isEmpty()) null else ReplyLine.Speech(speech)
    }

    private fun withoutReasoning(line: String): String {
        val visibleText = StringBuilder()
        var remainingText = line
        while (remainingText.isNotEmpty()) {
            if (isInsideReasoning) {
                val reasoningEnd = remainingText.indexOf(REASONING_CLOSE, ignoreCase = true)
                if (reasoningEnd < 0) return visibleText.toString()
                remainingText = remainingText.substring(reasoningEnd + REASONING_CLOSE.length)
                isInsideReasoning = false
            } else {
                val reasoningStart = remainingText.indexOf(REASONING_OPEN, ignoreCase = true)
                if (reasoningStart < 0) return visibleText.append(remainingText).toString()
                visibleText.append(remainingText, 0, reasoningStart)
                remainingText = remainingText.substring(reasoningStart + REASONING_OPEN.length)
                isInsideReasoning = true
            }
        }
        return visibleText.toString()
    }

    private companion object {
        const val REASONING_OPEN = "<think>"
        const val REASONING_CLOSE = "</think>"
    }
}

/** A streamed reply as complete lines, each emitted as soon as it ends. */
fun Flow<String>.replyLines(): Flow<ReplyLine> = flow {
    val replyParser = StreamingReplyParser()
    collect { replyChunk -> replyParser.feed(replyChunk).forEach { emit(it) } }
    replyParser.finish().forEach { emit(it) }
}
