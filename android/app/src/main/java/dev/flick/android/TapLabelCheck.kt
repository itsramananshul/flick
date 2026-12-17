package dev.flick.android

import java.text.Normalizer

/**
 * Does the label the model wrote for `tap #N "label"` fit element #N?
 *
 * Lenient on purpose: it only refuses when the two clearly name different
 * things ("7" against an element called "5"), never over wording like
 * "search icon" against "Search". Calculator and dial-pad symbols match their
 * spoken names ("+" and "plus", "×" and "times").
 */
object TapLabelCheck {

    private val symbolNames: Map<String, Set<String>> = mapOf(
        "+" to setOf("plus", "add", "addition"),
        "-" to setOf("minus", "subtract", "subtraction"),
        "x" to setOf("times", "multiply", "multiplication", "multiplied", "close", "dismiss", "cancel"),
        "/" to setOf("divide", "divided", "division", "divided by"),
        "=" to setOf("equals", "equal", "equals sign", "result"),
        "." to setOf("point", "decimal", "decimal point", "dot"),
        "%" to setOf("percent", "percentage"),
        "0" to setOf("zero"), "1" to setOf("one"), "2" to setOf("two"), "3" to setOf("three"),
        "4" to setOf("four"), "5" to setOf("five"), "6" to setOf("six"), "7" to setOf("seven"),
        "8" to setOf("eight"), "9" to setOf("nine"),
        "*" to setOf("star", "asterisk"), "#" to setOf("pound", "hash"),
    )

    /** True when [label] could name an element called [elementName] (or holding [elementValue]). */
    fun fits(label: String, elementName: String?, elementValue: String? = null): Boolean {
        val namesOnElement = listOfNotNull(elementName, elementValue).map(::canonical).filter { it.isNotEmpty() }
        if (namesOnElement.isEmpty()) return true // nothing to check against
        val wanted = canonical(label)
        if (wanted.isEmpty()) return true
        return namesOnElement.any { have -> fitsOne(wanted, have) }
    }

    private fun fitsOne(wanted: String, have: String): Boolean {
        if (wanted == have) return true
        val wantedKey = symbolKeyOf(wanted)
        val haveKey = symbolKeyOf(have)
        // Two keys on a keypad must be the same key ("7" never fits "5").
        if (wantedKey != null && haveKey != null) return wantedKey == haveKey
        // One key name against a longer name: "plus" fits "Add alarm", "x" fits "Close".
        if (wantedKey != null) return keyFitsText(wantedKey, have)
        if (haveKey != null) return keyFitsText(haveKey, wanted)
        if (have.contains(wanted) || wanted.contains(have)) return true
        val wantedWords = words(wanted)
        val haveWords = words(have)
        return wantedWords.any { word -> word.length > 2 && haveWords.any { it.startsWith(word) || word.startsWith(it) } }
    }

    private fun keyFitsText(key: String, text: String): Boolean {
        val textWords = words(text)
        return key in textWords || symbolNames[key].orEmpty().any { spoken -> spoken in textWords || text.contains(spoken) }
    }

    /** The key a short label names ("4", "four", "plus", "×"), or null when it isn't a key. */
    private fun symbolKeyOf(text: String): String? {
        if (text in symbolNames) return text
        symbolNames.entries.firstOrNull { (_, spoken) -> text in spoken }?.let { return it.key }
        // Keys often carry a word: "4 button", "plus key", "digit 4".
        val keyWords = words(text).filterNot { it in setOf("button", "key", "digit", "sign", "the", "number") }
        if (keyWords.size == 1 && keyWords[0] != text) return symbolKeyOf(keyWords[0])
        return null
    }

    private fun words(text: String): List<String> = text.split(' ').filter { it.isNotEmpty() }

    private fun canonical(text: String): String =
        Normalizer.normalize(text, Normalizer.Form.NFKC)
            .lowercase()
            .replace('×', 'x').replace('*', '*').replace('÷', '/').replace('−', '-').replace('–', '-')
            .replace(Regex("""[“”"'`]"""), "")
            .replace(Regex("""\s+"""), " ")
            .trim()
}
