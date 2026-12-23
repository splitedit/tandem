package app.tandem.android.core

/** What worked before, so it doesn't have to be found out twice. One line of text per note. */
data class Note(val words: String, val steps: String, val taught: Boolean, val good: Int = 0, val bad: Int = 0) {
    fun line() = listOf(words, steps, if (taught) "1" else "0", "$good", "$bad").joinToString("\t") { it.replace('\t', ' ').replace('\n', ' ') }
    fun forClaude() = if (taught) "THE PERSON TAUGHT YOU EARLIER: $steps" else "THIS WORKED BEFORE for \"$words\" (the app may have changed since): ${steps.replace(" ;; ", " // ")}"
    companion object {
        fun of(line: String) = line.split('\t').takeIf { it.size == 5 }?.let { Note(it[0], it[1], it[2] == "1", it[3].toIntOrNull() ?: 0, it[4].toIntOrNull() ?: 0) }
    }
}

object Notes {
    private val small = "a an the to of in on at for and or me my i you it is this that please can could do does how what with from remember".split(' ').toSet()
    /** Word starts, so "screenshot" and "screenshots" still match. */
    fun keys(s: String) = Screen.norm(s).split(' ').filter { it.isNotEmpty() && it !in small }.map { it.take(5) }.toSet()

    /** The notes that fit what was said, best first. */
    fun fitting(said: String, all: List<Note>, most: Int = 2): List<Note> {
        val q = keys(said); if (q.isEmpty()) return emptyList()
        return all.mapNotNull { n ->
            val k = if (n.taught) keys(n.steps) else keys(n.words)
            val both = (k intersect q).size
            val score = if (n.taught) both.toDouble() / q.size else 2.0 * both / (k.size + q.size)
            if (both > 0 && score >= if (n.taught) .5 else .6) n to score else null
        }.sortedByDescending { it.second }.take(most).map { it.first }
    }

    /** Keeps only action lines that still mean something another day: no list numbers, no coordinates, nothing that was typed for one occasion. */
    fun clean(reply: String): String? {
        val out = reply.lines().map { it.trim() }.filter { it.isNotEmpty() }.mapNotNull { l ->
            when (val a = Protocol.parse(l)) {
                is Act.Tap -> l.takeIf { a.on is On.Field || a.on is On.Label && a.on.text.length <= 40 }
                is Act.Type -> if (a.on is On.Label) "TYPE \"${a.on.text.take(40)}\" | <text>" else "TYPE | <text>"
                is Act.Url -> l.takeIf { it.length < 120 }
                is Act.Open, is Act.Global, is Act.Find, is Act.Swipe, is Act.Scroll, is Act.Phone, Act.Enter -> l
                else -> null
            }
        }
        return out.takeIf { it.isNotEmpty() && it.size <= 12 }?.joinToString(" ;; ")
    }
}
