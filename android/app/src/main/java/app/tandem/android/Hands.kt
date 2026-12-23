package app.tandem.android

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.graphics.Path
import android.os.Bundle
import android.os.SystemClock
import android.view.accessibility.AccessibilityNodeInfo
import app.tandem.android.core.Dir
import app.tandem.android.core.El
import app.tandem.android.core.Screen
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.math.hypot

/** Real touches, with the pointer flying to each place first so you can see what it presses. */
class Hands(private val s: AccessibilityService, private val overlay: Overlay, private val watch: Stopwatch) {
    /** Our own touches also show up as touches. This is how the "you touched the screen, so I stop" check tells them apart. */
    @Volatile var busyUntil = 0L; private set

    fun tap(x: Int, y: Int, long: Boolean = false): Boolean {
        overlay.fly(x, y, press = true)
        return play(listOf(Path().apply { moveTo(x.toFloat(), y.toFloat()) } to if (long) 650L else 45L))
    }

    /** Presses the button itself instead of the spot it was seen at, so a page that is still sliding in can't make us hit its neighbour. */
    fun press(x: Int, y: Int, n: AccessibilityNodeInfo?): Boolean {
        if (n == null || !n.isClickable || !n.refresh()) return false
        overlay.fly(x, y, press = true)
        watch.action()
        busyUntil = SystemClock.uptimeMillis() + 400
        return n.performAction(AccessibilityNodeInfo.ACTION_CLICK)
    }

    fun swipe(d: Dir, sc: Screen, fast: Boolean): Boolean {
        val cx = sc.w / 2f; val cy = sc.h * .55f; val dx = sc.w * .28f; val dy = sc.h * .16f
        val p = Path()
        when (d) {
            Dir.LEFT -> { p.moveTo(cx + dx, cy); p.lineTo(cx - dx, cy) }
            Dir.RIGHT -> { p.moveTo(cx - dx, cy); p.lineTo(cx + dx, cy) }
            Dir.UP -> { p.moveTo(cx, cy + dy); p.lineTo(cx, cy - dy) }
            Dir.DOWN -> { p.moveTo(cx, cy - dy); p.lineTo(cx, cy + dy) }
        }
        overlay.trail(p, if (fast) 90 else 180)
        return play(listOf(p to if (fast) 90L else 180L))
    }

    /** Pulls the page up by this many pixels, and ends sideways, so the page does not glide on. */
    fun pull(by: Int, sc: Screen): Boolean {
        val cx = sc.w / 2f; val y = sc.h * .74f
        return play(listOf(Path().apply { moveTo(cx, y); lineTo(cx, y - by); lineTo(cx + 170, y - by) } to 330L))
    }

    /** "Scroll down" moves the page up, like a thumb would. */
    fun scroll(d: Dir, sc: Screen, inside: El?): Boolean {
        val l = inside?.l ?: 0; val r = inside?.r ?: sc.w
        val t = maxOf(inside?.t ?: 0, (sc.h * .18).toInt()); val b = minOf(inside?.b ?: sc.h, (sc.h * .82).toInt())
        val cx = (l + r) / 2f; val cy = (t + b) / 2f; val dy = (b - t) * .4f; val dx = (r - l) * .35f
        val p = Path()
        when (d) {
            Dir.DOWN -> { p.moveTo(cx, cy + dy); p.lineTo(cx, cy - dy) }
            Dir.UP -> { p.moveTo(cx, cy - dy); p.lineTo(cx, cy + dy) }
            Dir.RIGHT -> { p.moveTo(cx + dx, cy); p.lineTo(cx - dx, cy) }
            Dir.LEFT -> { p.moveTo(cx - dx, cy); p.lineTo(cx + dx, cy) }
        }
        overlay.trail(p, 260)
        return play(listOf(p to 260L))
    }

    fun draw(pts: List<Pair<Int, Int>>): Boolean {
        val p = Path(); var len = 0.0
        pts.forEachIndexed { i, (x, y) ->
            if (i == 0) p.moveTo(x.toFloat(), y.toFloat())
            else { p.lineTo(x.toFloat(), y.toFloat()); len += hypot((x - pts[i - 1].first).toDouble(), (y - pts[i - 1].second).toDouble()) }
        }
        val ms = (len / 3.2).toLong().coerceIn(120, 6000)
        overlay.trail(p, ms)
        return play(listOf(p to ms))
    }

    fun type(n: AccessibilityNodeInfo, text: String): Boolean {
        n.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
        watch.action()
        return n.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply {
            putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text)
        })
    }

    fun enter(n: AccessibilityNodeInfo): Boolean { watch.action(); return n.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id) }

    fun global(what: String): Boolean {
        watch.action()
        return s.performGlobalAction(when (what) {
            "BACK" -> AccessibilityService.GLOBAL_ACTION_BACK
            "HOME" -> AccessibilityService.GLOBAL_ACTION_HOME
            "RECENTS" -> AccessibilityService.GLOBAL_ACTION_RECENTS
            else -> AccessibilityService.GLOBAL_ACTION_NOTIFICATIONS
        })
    }

    private fun play(strokes: List<Pair<Path, Long>>): Boolean {
        val g = GestureDescription.Builder()
        var at = 0L
        for ((p, ms) in strokes) { g.addStroke(GestureDescription.StrokeDescription(p, at, ms)); at += ms + 30 }
        val done = CountDownLatch(1); var ok = false
        busyUntil = SystemClock.uptimeMillis() + at + 400
        watch.action()
        val sent = s.dispatchGesture(g.build(), object : AccessibilityService.GestureResultCallback() {
            override fun onCompleted(d: GestureDescription?) { ok = true; done.countDown() }
            override fun onCancelled(d: GestureDescription?) { done.countDown() }
        }, null)
        if (sent) done.await(at + 1500, TimeUnit.MILLISECONDS)
        busyUntil = SystemClock.uptimeMillis() + 250
        return sent && ok
    }
}
