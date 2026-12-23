package app.tandem.android

import android.accessibilityservice.AccessibilityService
import android.graphics.Bitmap
import android.graphics.Rect
import android.os.Build
import android.os.SystemClock
import android.util.Base64
import android.view.Display
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import app.tandem.android.core.El
import app.tandem.android.core.Screen
import java.io.ByteArrayOutputStream
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Reads the screen as a list of things with names and places, the same way a screen reader for blind users does. */
class Eyes(private val s: AccessibilityService) {
    @Volatile var lastChange = 0L
    @Volatile var halted: () -> Boolean = { false }
    private var nodes = emptyMap<Int, AccessibilityNodeInfo>()
    private var lastShot = 0L

    fun node(e: El) = nodes[e.id]

    /** While a page slides in there is no app window at all for a moment. An empty list would only send Claude looking at pictures. */
    fun read(): Screen {
        var sc = once(); var left = 20
        while ((sc.app == "unknown" || sc.els.isEmpty()) && left-- > 0) { Thread.sleep(40); if (halted()) break; sc = once() }
        return sc
    }

    private fun once(): Screen {
        val m = s.getSystemService(android.view.WindowManager::class.java).maximumWindowMetrics.bounds
        val els = ArrayList<El>(); val map = HashMap<Int, AccessibilityNodeInfo>()
        var app = "unknown"
        val wins = runCatching { s.windows }.getOrDefault(emptyList())
            .filter { it.type != AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY }
        for (w in wins) {
            val root = (if (Build.VERSION.SDK_INT >= 33) w.getRoot(AccessibilityNodeInfo.FLAG_PREFETCH_DESCENDANTS_BREADTH_FIRST) else w.root) ?: continue
            // Text goes in directly, so the keys on the keyboard are only clutter.
            if (w.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD) continue
            // The navigation bar and the edge handle are always there and only cost reading time.
            if (w.type == AccessibilityWindowInfo.TYPE_SYSTEM && Rect().also(w::getBoundsInScreen).let { it.height() < m.height() / 8 || it.width() < m.width() / 8 }) continue
            if (w.isActive && w.type == AccessibilityWindowInfo.TYPE_APPLICATION) app = root.packageName?.toString() ?: app
            walk(root, els, map, m, 0)
            if (els.size >= MAX) break
        }
        nodes = map
        return Screen(app, m.width(), m.height(), els)
    }

    private fun walk(n: AccessibilityNodeInfo, out: MutableList<El>, map: MutableMap<Int, AccessibilityNodeInfo>, full: Rect, depth: Int, said: String = "") {
        if (out.size >= MAX || depth > 60 || !n.isVisibleToUser) return
        val r = Rect().also(n::getBoundsInScreen)
        val inside = r.intersect(full) && r.width() > 4 && r.height() > 4
        val press = n.isClickable || n.isLongClickable || n.isCheckable
        val hint = if (n.isEditable) (n.hintText ?: n.contentDescription)?.toString()?.trim().orEmpty() else ""
        val own = (n.text?.takeIf { it.isNotBlank() && !(n.isEditable && n.isShowingHintText) } ?: n.contentDescription.takeIf { !n.isEditable })?.toString().orEmpty()
        var known = said
        // Words that already named the row around them are not listed a second time.
        val repeat = !press && !n.isEditable && !n.isScrollable && own.isNotBlank() && said.contains(own.take(60))
        // A clickable box that only holds other buttons adds nothing: the buttons inside are listed anyway.
        val shell = press && !n.isEditable && own.isBlank() && n.viewIdResourceName == null && holdsButtons(n, 0) && ArrayList<String>().also { inner(n, it, 0) }.isEmpty()
        if (inside && !repeat && !shell && (press || n.isEditable || n.isScrollable || own.isNotBlank())) {
            var text = own
            if (press && !n.isEditable && text.isBlank()) {
                // A row is named by the words inside it.
                val parts = ArrayList<String>(); inner(n, parts, 0)
                text = parts.distinct().joinToString(" · ")
            }
            if (press) known = text
            val id = out.size + 1
            out += El(
                id = id,
                role = when { n.isEditable -> "field"; n.isCheckable -> "switch"; press -> "button"; n.isScrollable -> "list"; else -> "text" },
                text = text.replace(Regex("\\s+"), " ").trim().take(120),
                viewId = n.viewIdResourceName?.substringAfter('/').orEmpty(),
                l = r.left, t = r.top, r = r.right, b = r.bottom,
                hint = hint.take(60), clickable = press, editable = n.isEditable, scrollable = n.isScrollable,
                checked = if (n.isCheckable) n.isChecked else null, password = n.isPassword,
            )
            map[id] = n
        }
        for (i in 0 until n.childCount) {
            val c = n.getChild(i) ?: continue
            walk(c, out, map, full, depth + 1, known)
        }
    }

    private fun holdsButtons(n: AccessibilityNodeInfo, depth: Int): Boolean = depth < 8 && (0 until n.childCount).any { i ->
        val c = n.getChild(i); c != null && (c.isClickable || holdsButtons(c, depth + 1))
    }
    private fun inner(n: AccessibilityNodeInfo, out: MutableList<String>, depth: Int) {
        if (depth > 6 || out.size >= 6) return
        for (i in 0 until n.childCount) {
            val c = n.getChild(i) ?: continue
            if (c.isPassword) continue
            if (c.isClickable) continue
            (c.text ?: c.contentDescription)?.toString()?.takeIf { it.isNotBlank() }?.let { out += it.take(60) }
            inner(c, out, depth + 1)
        }
    }

    /** What a quick look for one name found: the thing itself, or the same thing further down the page. */
    class Spot(val here: El?, val below: AccessibilityNodeInfo?)

    /** Looks for one button by its name and stops as soon as it is there. Listing the whole screen first takes a slow phone a third of a second. */
    fun spot(label: String, pick: Boolean, deep: Boolean = true): Spot {
        val q = Screen.norm(label); if (q.length < 3) return Spot(null, null)
        val m = s.getSystemService(android.view.WindowManager::class.java).maximumWindowMetrics.bounds
        var below: AccessibilityNodeInfo? = null; var almost: El? = null; var almostNode: AccessibilityNodeInfo? = null; var seen = 0
        fun go(n: AccessibilityNodeInfo, depth: Int): El? {
            if (depth > 70 || ++seen > 6000 || !deep && !n.isVisibleToUser) return null
            if (!n.isPassword && (n.isClickable || n.isEditable)) {
                val edit = n.isEditable
                val t = (if (edit) n.hintText ?: n.contentDescription else n.text?.takeIf { it.isNotBlank() } ?: n.contentDescription)?.toString().orEmpty()
                val w = Screen.norm(t); val same = w == q; val begins = !edit && " $w ".startsWith(" $q ")
                if (same && !(pick && edit) || begins) {
                    val r = Rect().also(n::getBoundsInScreen)
                    // Half hidden behind the bar at the bottom counts as not here yet.
                    val full = Rect(r)
                    if (n.isVisibleToUser && r.intersect(m) && r.width() > 4 && r.height() > 4 && r.height() * 2 > full.height()) {
                        val e = El(id = SPOT, role = if (edit) "field" else "button", text = t.replace(Regex("\\s+"), " ").trim().take(120), viewId = n.viewIdResourceName?.substringAfter('/').orEmpty(),
                            l = r.left, t = r.top, r = r.right, b = r.bottom, hint = if (edit) t.take(60) else "", clickable = n.isClickable, editable = edit, scrollable = false, checked = if (n.isCheckable) n.isChecked else null, password = false)
                        if (same || pick) { nodes = nodes + (SPOT to n); return e }
                        if (almost == null) { almost = e; almostNode = n }
                    } else if (below == null && (same || pick)) below = n
                }
            }
            for (i in 0 until n.childCount) n.getChild(i)?.let { c -> go(c, depth + 1)?.let { return it } }
            return null
        }
        for (w in runCatching { s.windows }.getOrDefault(emptyList())) {
            if (w.type == AccessibilityWindowInfo.TYPE_ACCESSIBILITY_OVERLAY || w.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD) continue
            if (w.type == AccessibilityWindowInfo.TYPE_SYSTEM && Rect().also(w::getBoundsInScreen).let { it.height() < m.height() / 8 || it.width() < m.width() / 8 }) continue
            val root = (if (Build.VERSION.SDK_INT >= 33) w.getRoot(AccessibilityNodeInfo.FLAG_PREFETCH_DESCENDANTS_DEPTH_FIRST) else w.root) ?: continue
            go(root, 0)?.let { return Spot(it, null) }
        }
        almostNode?.let { nodes = nodes + (SPOT to it) }
        return Spot(almost, below)
    }

    /** Where it is right now, without reading anything else. Null when it is gone. */
    fun again(e: El): El? {
        val n = nodes[e.id] ?: return null
        if (!n.refresh() || !n.isVisibleToUser) return null
        val r = Rect().also(n::getBoundsInScreen)
        return e.copy(l = r.left, t = r.top, r = r.right, b = r.bottom)
    }
    fun show(n: AccessibilityNodeInfo) = n.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.id)

    /** Scrolls a button or line with this label into view, if the page already holds it further down. */
    fun bring(label: String): Boolean {
        val q = Screen.norm(label); if (q.isEmpty()) return false
        var seen = 0
        fun go(n: AccessibilityNodeInfo?, depth: Int): AccessibilityNodeInfo? {
            if (n == null || depth > 70 || ++seen > 6000) return null
            // "Friday, January 15, 2027" is on the page as "Friday, January 15, 2027, 988 euros".
            if (" ${Screen.norm((n.text ?: n.contentDescription)?.toString().orEmpty())} ".startsWith(" $q ") && (n.isClickable || depth > 0 && n.childCount == 0)) return n
            for (i in 0 until n.childCount) go(n.getChild(i), depth + 1)?.let { return it }
            return null
        }
        return go(s.rootInActiveWindow, 0)?.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.id) == true
    }

    /** Web pages cut one line into pieces: "3 cups" in one, "flour" in the next. This puts the whole line back together. */
    private fun whole(n: AccessibilityNodeInfo, own: String): String {
        var best = own; var p = n.parent
        for (i in 0 until 4) {
            p ?: break
            val parts = ArrayList<String>()
            fun go(x: AccessibilityNodeInfo, d: Int) {
                if (d > 8 || parts.sumOf { it.length } > 260) return
                if (x.childCount == 0 || parts.isEmpty() && x.text?.isNotBlank() == true && d > 0) { (x.text ?: x.contentDescription)?.toString()?.trim()?.takeIf { it.isNotEmpty() }?.let { parts += it }; return }
                for (k in 0 until x.childCount) x.getChild(k)?.let { go(it, d + 1) }
            }
            go(p, 0)
            val line = parts.joinToString(" ").replace(Regex("\\s+"), " ")
            if (line.length > 200) break
            if (line.length > best.length) best = line
            p = p.parent
        }
        return best
    }

    private val amount = Regex("\\d\\s*(g|kg|ml|l|cups?|tbsp|tsp|oz|lb|min|minutes|hours?|hrs?|km|m|€|\\$|£|%|°)(\\b|\\s|$)", RegexOption.IGNORE_CASE)

    /** Every line on the page with these words, also far below the screen. The best one is scrolled into view. */
    fun find(words: String): List<String> {
        // "Moon | Galileo | space": the first idea that is on the page wins, the others are listed too.
        if ('|' in words) {
            return ideas(words.split('|').map { it.trim() }.filter { it.isNotEmpty() }.take(9))
        }
        return lines(words, jump = true)
    }

    /** Several words in one walk through the page. Links go first, with the exact name to press. */
    private fun ideas(all: List<String>): List<String> {
        class Hit(val text: String, val node: AccessibilityNodeInfo, val link: String?)
        val qs = all.map { Screen.norm(it) }; val hits = qs.map { ArrayList<Hit>() }; var seen = 0
        val links = LinkedHashMap<String, Int>()
        fun go(n: AccessibilityNodeInfo?, depth: Int, link: String?) {
            if (n == null || depth > 70 || ++seen > 9000) return
            val t = (n.text ?: n.contentDescription)?.toString()?.replace(Regex("\\s+"), " ")?.trim().orEmpty()
            val inLink = if (n.isClickable && t.length in 2..60) t else link
            if (n.isClickable && t.length in 3..45 && t.first().isLetter()) links[t] = (links[t] ?: 0) + 1
            if (t.isNotEmpty() && !n.isPassword) { val w = " ${Screen.norm(t)}"
                qs.forEachIndexed { i, q -> if (q.isNotEmpty() && hits[i].size < 30 && w.contains(" $q")) hits[i] += Hit(t, n, inLink) } }
            for (i in 0 until n.childCount) go(n.getChild(i), depth + 1, inLink)
        }
        val t0 = SystemClock.uptimeMillis()
        go(s.rootInActiveWindow, 0, null)
        if (BuildConfig.TESTS) android.util.Log.i("Tandem", "    walked $seen things in ${SystemClock.uptimeMillis() - t0} ms")
        val best = hits.map { h -> h.sortedBy { if (it.link == null) 1 else 0 }.distinctBy { Screen.norm(it.link ?: it.text) } }
        best.firstOrNull { it.isNotEmpty() }?.first()?.node?.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.id)
        return best.flatMapIndexed { i, h -> h.take(3).map { if (it.link != null) "${all[i]}: link \"${it.link}\"" else "${all[i]}: only text, ${it.text.take(90)}" } }.take(16) +
            // Looking for a way to a page: every link there is beats guessing what could be there.
            (if (all.size >= 5 && best[0].none { Screen.norm(it.link.orEmpty()) == qs[0] } && links.size > 30) listOf("ALL LINKS on this page: " + links.keys.take(320).joinToString(", ")) else emptyList())
    }

    /** Goes to a link by its name. The same words can also be a folded heading or a hidden copy, so each one is tried until one can be seen. */
    fun goTo(label: String): El? {
        val q = Screen.norm(label); val c = ArrayList<AccessibilityNodeInfo>(); var seen = 0
        fun go(n: AccessibilityNodeInfo?, d: Int) { if (n == null || d > 70 || ++seen > 9000 || c.size >= 8) return
            if (n.isClickable && Screen.norm((n.text?.takeIf { it.isNotBlank() } ?: n.contentDescription)?.toString().orEmpty()) == q) c += n
            for (i in 0 until n.childCount) go(n.getChild(i), d + 1) }
        go(s.rootInActiveWindow, 0)
        val m = s.getSystemService(android.view.WindowManager::class.java).maximumWindowMetrics.bounds
        for (n in c) { if (halted()) return null
            show(n); var left = 8
            while (left-- > 0) { Thread.sleep(30); if (!n.refresh() || !n.isVisibleToUser) continue
                val r = Rect().also(n::getBoundsInScreen); Thread.sleep(25); n.refresh(); val r2 = Rect().also(n::getBoundsInScreen)
                if (r == r2 && r.width() > 8 && r.height() > 8 && m.contains(r)) { nodes = nodes + (SPOT to n)
                    return El(id = SPOT, role = "button", text = label, viewId = "", l = r.left, t = r.top, r = r.right, b = r.bottom, hint = "", clickable = true, editable = false, scrollable = false, checked = null, password = false) } } }
        return null
    }

    /** There is a whole page here already, not an empty one that is still loading. */
    fun full(): Boolean { var seen = 0
        fun go(n: AccessibilityNodeInfo?, d: Int) { if (n == null || d > 70 || seen > 80) return; seen++; for (i in 0 until n.childCount) go(n.getChild(i), d + 1) }
        go(s.rootInActiveWindow, 0); return seen > 80 }

    private fun lines(words: String, jump: Boolean): List<String> {
        val q = Screen.norm(words); if (q.isEmpty()) return emptyList()
        val hits = ArrayList<Pair<String, AccessibilityNodeInfo>>(); var seen = 0
        fun go(n: AccessibilityNodeInfo?, depth: Int) {
            if (n == null || depth > 70 || hits.size >= 40 || ++seen > 6000) return
            val t = (n.text ?: n.contentDescription)?.toString()?.replace(Regex("\\s+"), " ")?.trim().orEmpty()
            if (t.isNotEmpty() && !n.isPassword && " ${Screen.norm(t)}".contains(" $q")) hits += whole(n, t) to n
            for (i in 0 until n.childCount) go(n.getChild(i), depth + 1)
        }
        go(s.rootInActiveWindow, 0)
        if (hits.isEmpty()) return emptyList()
        // "2 cups flour" answers more questions than "Which flour is best?", so short lines with a number go first.
        val order = hits.distinctBy { it.first }.sortedBy { (t, _) -> (if (amount.containsMatchIn(t)) 0 else if (t.any(Char::isDigit)) 2 else 4) + (if (t.length > 120) 1 else 0) }
        if (jump) order.first().second.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SHOW_ON_SCREEN.id)
        return order.take(12).map { it.first.take(200) }
    }

    /** Waits until the screen has been still for a moment. */
    fun settle(from: Long, quiet: Long = 120, atLeast: Long = 60, atMost: Long = 1600) {
        while (true) {
            val now = SystemClock.uptimeMillis(); val run = now - from
            if (run >= atMost || halted()) return
            if (run >= atLeast) {
                // Nothing moved yet: give slow apps a little longer before deciding nothing will.
                if (lastChange >= from) { if (now - lastChange >= quiet) return } else if (run >= 350) return
            }
            Thread.sleep(15)
        }
    }

    /** A JPEG at exactly the size Claude will look at. */
    fun photo(size: Pair<Int, Int>): String? {
        val wait = 350 - (SystemClock.uptimeMillis() - lastShot)
        if (wait > 0) Thread.sleep(wait)
        val done = CountDownLatch(1); var bmp: Bitmap? = null
        s.takeScreenshot(Display.DEFAULT_DISPLAY, { it.run() }, object : AccessibilityService.TakeScreenshotCallback {
            override fun onSuccess(r: AccessibilityService.ScreenshotResult) {
                r.hardwareBuffer.use { hb -> bmp = Bitmap.wrapHardwareBuffer(hb, r.colorSpace)?.copy(Bitmap.Config.ARGB_8888, false) }
                done.countDown()
            }
            override fun onFailure(code: Int) = done.countDown()
        })
        done.await(2, TimeUnit.SECONDS)
        lastShot = SystemClock.uptimeMillis()
        val b = bmp ?: return null
        val out = ByteArrayOutputStream()
        Bitmap.createScaledBitmap(b, size.first, size.second, true).compress(Bitmap.CompressFormat.JPEG, 70, out)
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP)
    }

    private companion object { const val MAX = 160; private const val SPOT = -7 }
}
