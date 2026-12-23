package app.tandem.android.core

import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.roundToInt

/** One thing on the screen. Bounds are real screen pixels. */
data class El(
    val id: Int, val role: String, val text: String, val viewId: String,
    val l: Int, val t: Int, val r: Int, val b: Int,
    val clickable: Boolean = false, val editable: Boolean = false, val scrollable: Boolean = false,
    val checked: Boolean? = null, val password: Boolean = false, val hint: String = "",
) {
    val cx get() = (l + r) / 2
    val cy get() = (t + b) / 2
    fun has(x: Int, y: Int) = x in l until r && y in t until b
    val area get() = (r - l).toLong() * (b - t)
}

class Screen(val app: String, val w: Int, val h: Int, val els: List<El>) {

    /** The size the screenshot is sent at. The button list uses the same numbers, so Claude sees one set of coordinates. */
    val img: Pair<Int, Int> by lazy { imageSize(w, h) }
    fun toReal(x: Int, y: Int): Pair<Int, Int> =
        (x.toLong() * w / img.first).toInt().coerceIn(1, w - 2) to (y.toLong() * h / img.second).toInt().coerceIn(1, h - 2)
    private fun ix(x: Int) = (x.toLong() * img.first / w).toInt()
    private fun iy(y: Int) = (y.toLong() * img.second / h).toInt()

    fun describe(): String = buildString {
        append("app ").append(app).append(", ").append(img.first).append('x').append(img.second).append('\n')
        for (e in els) {
            append(e.id).append(' ').append(e.role)
            val t = if (e.password) "(hidden)" else e.text
            if (t.isNotEmpty()) append(" \"").append(t).append('"')
            if (e.hint.isNotEmpty() && e.hint != t) append(" for \"").append(e.hint).append('"')
            else if (t.isEmpty() && e.viewId.isNotEmpty()) append(" #").append(e.viewId)
            append(" @").append(ix(e.cx)).append(',').append(iy(e.cy))
            if (e.checked == true) append(" on") else if (e.checked == false) append(" off")
            if (e.scrollable) append(" scrolls")
            append('\n')
        }
    }

    /** Find the same thing again after the screen moved. Numbers are never trusted across two readings. */
    fun resolve(old: El): El? {
        val same = els.filter { it.role == old.role && it.viewId == old.viewId && it.text == old.text }
        val pool = same.ifEmpty {
            if (old.text.isNotEmpty()) els.filter { it.text == old.text && it.clickable == old.clickable }
            else emptyList()
        }.ifEmpty {
            // A field whose content changed, or a like button whose counter moved.
            if (old.viewId.isNotEmpty()) els.filter { it.viewId == old.viewId && it.role == old.role }.takeIf { it.size == 1 }.orEmpty()
            else if (old.hint.isNotEmpty()) els.filter { it.hint == old.hint && it.role == old.role }.takeIf { it.size == 1 }.orEmpty()
            else emptyList()
        }
        return pool.minByOrNull { abs(it.cx - old.cx) + abs(it.cy - old.cy) }
    }

    /** Text fields of the page itself, from the top. The browser's own address bar doesn't count. */
    fun field(n: Int): El? = els.filter { it.editable && it.viewId != "url_bar" && !it.text.startsWith("google.com/") }.sortedWith(compareBy({ it.cy / 40 }, { it.cx })).getOrNull(n - 1)

    /** [loose] also takes a button that only has the word somewhere inside: "Done. Search for flights" is not the Search button, so that comes last. */
    fun by(on: On, loose: Boolean = true): El? = when (on) {
        is On.Field -> field(on.n)
        is On.Under -> els.firstOrNull { !it.clickable && norm(it.text) == norm(on.heading) }?.let { h -> els.filter { it.clickable && it.cy > h.cy && it.viewId != "toolbar" }.sortedBy { it.cy }.getOrNull(on.n - 1) }
        is On.Label -> if (on.pick) norm(on.text).let { q -> els.filter { it.clickable && !it.editable && " ${norm(it.text)} ".startsWith(" $q ") }.minByOrNull { it.cy } } else byLabel(on.text, loose)
        else -> null
    }

    fun byLabel(label: String, loose: Boolean = true): El? {
        val q = norm(label)
        if (q.isEmpty()) {
            // "×" and "%": screen readers get a word for these, so look for the sign and for the word.
            val sign = label.trim(); val names = signs[sign].orEmpty()
            return els.firstOrNull { it.clickable && it.text.trim() == sign } ?: els.firstOrNull { it.clickable && norm(it.text) in names }
        }
        val usable = els.filter { !it.password }
        fun best(p: (String) -> Boolean) =
            usable.filter { p(norm(it.text)) }.sortedWith(compareBy({ !(it.clickable || it.editable) }, { it.text.length })).firstOrNull()
        // "Message" means the message field, even when something is already typed in it.
        usable.firstOrNull { it.editable && norm(it.hint) == q }?.let { return it }
        return best { it == q } ?: best { it.startsWith(q) } ?: if (loose) best { " $it ".contains(" $q ") } else null
    }

    /** The smallest clickable thing under a point: what a finger there would really press. */
    fun at(x: Int, y: Int): El? = els.filter { it.has(x, y) && (it.clickable || it.editable) }.minByOrNull { it.area }

    companion object {
        private val signs = mapOf(
            "×" to setOf("multiplication", "multiply", "times"), "*" to setOf("multiplication", "multiply", "times"),
            "÷" to setOf("division", "divide", "divided by"), "/" to setOf("division", "divide", "divided by", "slash"),
            "+" to setOf("plus", "addition", "add"), "-" to setOf("minus", "subtraction", "subtract"), "−" to setOf("minus", "subtraction", "subtract"),
            "%" to setOf("percent", "percentage", "per cent"), "=" to setOf("equals", "equal", "calculation", "result"), "." to setOf("point", "decimal", "decimal point", "dot"),
            "," to setOf("comma", "point", "decimal", "decimal point"),
        )

        fun norm(s: String) = s.lowercase().replace(Regex("[^\\p{L}\\p{N}]+"), " ").trim()

        /** About 1,000 image tokens: small enough to be quick, under the model's limits so it is never resized behind our back. */
        fun imageSize(w: Int, h: Int, maxEdge: Int = 1344, maxTokens: Int = 1100): Pair<Int, Int> {
            var s = minOf(1.0, maxEdge.toDouble() / max(w, h))
            while (ceil(w * s / 28) * ceil(h * s / 28) > maxTokens) s *= 0.99
            return max(1, (w * s).roundToInt()) to max(1, (h * s).roundToInt())
        }
    }
}
