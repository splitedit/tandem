package app.tandem.android.core

enum class Dir { LEFT, RIGHT, UP, DOWN }

sealed interface On {
    data class Id(val id: Int) : On
    /** [pick]: a choice in a list, never the text field it was typed into. */
    data class Label(val text: String, val pick: Boolean = false) : On
    /** The first, second... text field of the page, for fields without a name. */
    data class Field(val n: Int) : On
    /** The first, second... button or switch below a heading, for switches a page gives no name. */
    data class Under(val n: Int, val heading: String) : On
    data class Point(val x: Int, val y: Int) : On
}

/** One line from Claude = one action. Short lines mean the first tap leaves while the rest is still being written. */
sealed interface Act {
    data class Tap(val on: On, val long: Boolean = false) : Act
    data class Type(val on: On?, val text: String) : Act
    data object Enter : Act
    /** [on] is a list on the screen, [times] how many screens to move. */
    data class Scroll(val dir: Dir, val on: Int? = null, val times: Int = 1) : Act
    data class Find(val words: String) : Act
    data class Swipe(val dir: Dir) : Act
    data class Draw(val points: List<Pair<Int, Int>>) : Act
    data class Open(val app: String) : Act
    data class Url(val url: String) : Act
    data class Global(val what: String) : Act
    /** Done by the phone itself: volume, flashlight, screenshot, messages... */
    data class Phone(val what: String, val arg: String = "") : Act
    /** Several lines in a row, as if Claude had written them. */
    data class Script(val lines: List<String>) : Act
    data class Wait(val ms: Long) : Act
    data class Show(val on: On, val text: String) : Act
    data class Say(val text: String) : Act
    data object Look : Act
    data object Next : Act
    data class Done(val text: String) : Act
}

object Protocol {
    private val xy = Regex("(-?\\d+)\\s*,\\s*(-?\\d+)")

    fun parse(raw: String): Act? {
        val line = raw.trim().trim('`').trim()
        if (line.isEmpty()) return null
        val word = line.substringBefore(' ').uppercase().trimEnd(':')
        val rest = line.substringAfter(' ', "").trim()
        return when (word) {
            "TAP" -> target(rest)?.let { Act.Tap(it) }
            "PICK" -> rest.trim('"').takeIf { it.isNotBlank() }?.let { Act.Tap(On.Label(it, pick = true)) }
            "HOLD" -> target(rest)?.let { Act.Tap(it, long = true) }
            "TYPE" -> {
                val cut = rest.indexOf('|')
                if (cut < 0) rest.takeIf { it.isNotEmpty() }?.let { Act.Type(null, unescape(it)) }
                else {
                    val head = rest.substring(0, cut).trim()
                    val on = if (head.isEmpty()) null else target(head) ?: return null
                    Act.Type(on, unescape(rest.substring(cut + 1).trim()))
                }
            }
            "ENTER" -> Act.Enter
            "SCROLL" -> {
                val p = rest.split(Regex("\\s+"))
                dir(p[0])?.let { d ->
                    if (p.getOrNull(1).equals("in", true)) Act.Scroll(d, p.getOrNull(2)?.toIntOrNull())
                    else Act.Scroll(d, null, (p.getOrNull(1)?.toIntOrNull() ?: 1).coerceIn(1, 6))
                }
            }
            "FIND" -> rest.trim('"').takeIf { it.isNotBlank() }?.let { Act.Find(it) }
            "SWIPE" -> dir(rest)?.let { Act.Swipe(it) }
            "DRAW" -> xy.findAll(rest).map { it.groupValues[1].toInt() to it.groupValues[2].toInt() }.toList()
                .takeIf { it.size >= 2 }?.let { Act.Draw(it) }
            "OPEN" -> rest.trim('"').takeIf { it.isNotEmpty() }?.let { Act.Open(it) }
            "URL" -> rest.takeIf { it.startsWith("https://") || it.startsWith("http://") }?.let { Act.Url(it) }
            "BACK", "HOME", "RECENTS", "NOTIFICATIONS" -> Act.Global(word)
            "SCREENSHOT", "MUTE", "UNMUTE", "VIBRATE", "LOCK", "PLAY", "PAUSE", "NEXTTRACK", "PREVTRACK" -> Act.Phone(word)
            "VOLUME", "BRIGHTNESS", "FLASHLIGHT", "TIMER", "ALARM", "MAIL", "MAPS", "YOUTUBE" -> rest.takeIf { it.isNotEmpty() || word == "MAIL" }?.let { Act.Phone(word, it) }
            "WAIT" -> Act.Wait((rest.toLongOrNull() ?: 500).coerceIn(0, 5000))
            "SHOW" -> target(rest.substringBefore('|').trim())?.let { Act.Show(it, rest.substringAfter('|', "").trim()) }
            "SAY" -> rest.takeIf { it.isNotEmpty() }?.let { Act.Say(it) }
            "LOOK" -> Act.Look
            "NEXT" -> Act.Next
            "DONE" -> Act.Done(rest)
            else -> null
        }
    }

    private val under = Regex("(\\d+) under \"?([^\"]+)\"?", RegexOption.IGNORE_CASE)
    private fun target(s: String): On? {
        if (s.startsWith('"')) return s.drop(1).substringBefore('"').takeIf { it.isNotBlank() }?.let { On.Label(it) }
        xy.matchEntire(s)?.let { return On.Point(it.groupValues[1].toInt(), it.groupValues[2].toInt()) }
        if (s.startsWith("field ", true)) return s.substring(6).trim().toIntOrNull()?.let { On.Field(it) }
        under.matchEntire(s)?.let { return On.Under(it.groupValues[1].toInt(), it.groupValues[2]) }
        return s.toIntOrNull()?.let { On.Id(it) }
    }

    private val question = Regex("\\b(how|what|which|when|who|where|why|tell me|work out|calculate|read|check|is there|are there|do i|compare)\\b", RegexOption.IGNORE_CASE)
    /** Did they ask for something that has to be read off the screen? */
    fun wantsAnswer(words: String) = question.containsMatchIn(words)

    fun dir(s: String): Dir? = Dir.entries.firstOrNull { it.name.equals(s.trim(), true) }
    private fun unescape(s: String) = s.replace("\\n", "\n")
}

/** Turns streamed text into whole lines as early as possible. */
class LineBuffer(private val onLine: (String) -> Unit) {
    private val buf = StringBuilder()
    fun add(s: String) {
        buf.append(s)
        while (true) {
            val i = buf.indexOf("\n")
            if (i < 0) return
            val line = buf.substring(0, i)
            buf.delete(0, i + 1)
            onLine(line)
        }
    }
    fun end() { if (buf.isNotBlank()) onLine(buf.toString()); buf.setLength(0) }
}
