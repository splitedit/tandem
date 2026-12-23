package app.tandem.android

import android.accessibilityservice.AccessibilityService
import android.annotation.SuppressLint
import android.content.Context
import android.graphics.*
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.TextUtils
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.view.WindowManager.LayoutParams
import android.view.accessibility.AccessibilityWindowInfo
import android.widget.LinearLayout
import android.widget.TextView
import java.util.Locale
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.math.hypot
import kotlin.math.sin

/** Everything drawn on top of other apps: the pointer, the trail, the circle that shows where something is, and one line of text. */
@SuppressLint("ClickableViewAccessibility")
class Overlay(
    private val s: AccessibilityService, private val onPill: () -> Unit,
    private val onAnswer: (Boolean) -> Unit, private val onOutsideTouch: () -> Unit,
) {
    enum class Mood(val color: Int) { OFF(0xFF64748B.toInt()), LISTENING(CYAN), THINKING(0xFFFACC15.toInt()), WORKING(LIME) }

    private val ui = Handler(Looper.getMainLooper())
    private val wm = s.getSystemService(WindowManager::class.java)
    private val dp = s.resources.displayMetrics.density
    private val canvas = PointerView(s)
    private val words = label(15f, Color.WHITE)
    private val clock = label(15f, CYAN).apply { typeface = Typeface.MONOSPACE; setPadding(px(10), 0, 0, 0) }
    /** The only part that can be touched. It sits between the phone's own navigation buttons, where no app has anything. */
    private val dot = Dot(s)
    /** What was heard and done. Only to be read: every touch goes straight through to the app below, and it fades away. */
    private val strip = LinearLayout(s).apply {
        gravity = Gravity.CENTER_VERTICAL
        setPadding(px(14), px(6), px(14), px(6))
        background = GradientDrawable().apply { cornerRadius = 18 * dp; setColor(0x730B0F14) }
        addView(words); addView(clock); alpha = 0f
    }
    /** Yes and No are on the screen only while there is a question. */
    private val answer = LinearLayout(s).apply { addView(button("Yes", true)); addView(button("No", false)); visibility = View.GONE }
    private val fade = Runnable { strip.animate().alpha(0f).setDuration(350).start() }
    private var atTop = false
    private var low = false
    private var asking = false

    private fun place(w: Int, h: Int, touch: Boolean) = LayoutParams(w, h, LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
        LayoutParams.FLAG_NOT_FOCUSABLE or LayoutParams.FLAG_LAYOUT_IN_SCREEN or LayoutParams.FLAG_LAYOUT_NO_LIMITS or
            if (touch) LayoutParams.FLAG_NOT_TOUCH_MODAL or LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH else LayoutParams.FLAG_NOT_TOUCHABLE,
        PixelFormat.TRANSLUCENT).apply { layoutInDisplayCutoutMode = LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS }

    fun show() {
        wm.addView(canvas, place(-1, -1, false))
        words.maxWidth = (s.resources.displayMetrics.widthPixels * .74f).toInt()
        wm.addView(strip, place(-2, -2, false).apply { gravity = Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL; y = navBar() + px(6) })
        wm.addView(answer, place(-2, -2, true).apply { gravity = Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL; y = navBar() + px(48) })
        dot.setOnTouchListener { _, e ->
            when (e.action) {
                MotionEvent.ACTION_OUTSIDE -> { onOutsideTouch(); false }
                MotionEvent.ACTION_UP -> { onPill(); true }
                else -> true
            }
        }
        val h = navBar().coerceIn(px(24), px(48))
        wm.addView(dot, place(px(44), h, true).apply { gravity = Gravity.BOTTOM or Gravity.START; x = (s.resources.displayMetrics.widthPixels * .36f).toInt() - px(22); y = 0 })
        say("Tap the dot to talk", Mood.OFF)
    }

    fun remove() { for (v in listOf(canvas, strip, answer, dot)) runCatching { wm.removeView(v) } }

    fun visible(on: Boolean) { ui.post { val v = if (on) View.VISIBLE else View.GONE; strip.visibility = v; dot.visibility = v } }
    fun say(t: String, mood: Mood? = null) { ui.post {
        words.text = t; mood?.let { dot.mood = it; dot.invalidate() }
        keepClear(); wake()
    } }
    fun time(ms: Long?) { ui.post { clock.text = if (ms == null) "" else "%.2f s".format(Locale.US, ms / 1000.0); wake() } }
    fun ask(on: Boolean) {
        val ready = CountDownLatch(1)
        ui.post { asking = on; answer.visibility = if (on) View.VISIBLE else View.GONE; wake(); ui.postDelayed({ ready.countDown() }, if (on) 0 else 40) }
        // The buttons must be gone before anything is tapped where they were.
        if (!on && Looper.myLooper() != Looper.getMainLooper()) ready.await(250, TimeUnit.MILLISECONDS)
    }

    private fun wake() {
        ui.removeCallbacks(fade); strip.animate().cancel(); strip.alpha = 1f
        if (!asking && dot.mood != Mood.WORKING && dot.mood != Mood.THINKING) ui.postDelayed(fade, 4000)
    }

    private val display = s.getSystemService(android.hardware.display.DisplayManager::class.java).getDisplay(0)
    private fun sideways() = display.rotation % 2 == 1

    /** The phone was turned. The navigation buttons are at the side then, and the dot goes with them. */
    fun turned() { ui.post {
        val bar = wm.maximumWindowMetrics.windowInsets.getInsetsIgnoringVisibility(android.view.WindowInsets.Type.navigationBars())
        val b = wm.currentWindowMetrics.bounds; val side = maxOf(bar.left, bar.right)
        runCatching { wm.updateViewLayout(dot, (dot.layoutParams as LayoutParams).apply {
            if (sideways() && side > 0) {
                gravity = Gravity.TOP or (if (bar.right > 0) Gravity.RIGHT else Gravity.LEFT); width = side.coerceIn(px(24), px(48)); height = px(44)
                x = 0; y = (b.height() * .36f).toInt() - px(22)
            } else {
                gravity = Gravity.BOTTOM or Gravity.START; width = px(44); height = navBar().coerceIn(px(24), px(48))
                x = (b.width() * .36f).toInt() - px(22); y = 0
            }
        }) }
        keepClear()
    } }

    /** Over the keyboard, or over the very thing we point at, the text goes to the top instead. */
    private fun keepClear() {
        val top = low || sideways() || runCatching { s.windows.any { it.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD } }.getOrDefault(false)
        if (top == atTop) return
        atTop = top
        wm.updateViewLayout(strip, (strip.layoutParams as LayoutParams).apply {
            gravity = (if (top) Gravity.TOP else Gravity.BOTTOM) or Gravity.CENTER_HORIZONTAL
            y = if (sideways()) px(4) else if (top) statusBar() + px(6) else navBar() + px(6)
        })
    }

    /** Blocks the caller until the pointer has landed. Short on purpose: it is there to be seen, not to be waited for. */
    fun fly(x: Int, y: Int, press: Boolean) = Thread.sleep(canvas.flyTo(x.toFloat(), y.toFloat(), press))
    fun trail(p: Path, ms: Long) = canvas.trail(Path(p), ms)
    fun circle(r: Rect) { canvas.circle(RectF(r)); ui.post { low = r.bottom > canvas.height - navBar() - px(64); keepClear() } }
    fun clear() { canvas.clear(); ui.post { low = false } }

    private fun statusBar() = wm.maximumWindowMetrics.windowInsets.getInsetsIgnoringVisibility(android.view.WindowInsets.Type.statusBars()).top
    private fun navBar() = wm.maximumWindowMetrics.windowInsets.getInsetsIgnoringVisibility(android.view.WindowInsets.Type.navigationBars()).bottom
    private fun px(v: Int) = (v * dp).toInt()
    private fun label(size: Float, c: Int) = TextView(s).apply { textSize = size; setTextColor(c); maxLines = 2; ellipsize = TextUtils.TruncateAt.END
        setShadowLayer(2f, 0f, 1f, 0xCC000000.toInt()) }
    private fun button(t: String, v: Boolean) = TextView(s).apply {
        text = t; textSize = 16f
        setTextColor(if (v) 0xFF0B0F14.toInt() else Color.WHITE)
        setPadding(px(18), px(10), px(18), px(10))
        background = GradientDrawable().apply { cornerRadius = 20 * dp; setColor(if (v) LIME else 0xFF334155.toInt()) }
        layoutParams = LinearLayout.LayoutParams(-2, -2).apply { marginStart = px(8) }
        setOnClickListener { onAnswer(v) }
    }

    private class Dot(c: Context) : View(c) {
        var mood = Mood.OFF
        private val p = Paint(Paint.ANTI_ALIAS_FLAG)
        override fun onDraw(canvas: Canvas) {
            val k = if (mood == Mood.OFF) 1.0 else .8 + .2 * sin(SystemClock.uptimeMillis() / 160.0)
            p.color = mood.color
            canvas.drawCircle(width / 2f, height / 2f, (7 * resources.displayMetrics.density * k).toFloat(), p)
            if (mood != Mood.OFF) postInvalidateOnAnimation()
        }
    }

    private class PointerView(c: Context) : View(c) {
        private val dp = resources.displayMetrics.density
        private var fx = -1f; private var fy = 0f; private var tx = 0f; private var ty = 0f
        private var start = 0L; private var dur = 1L; private var pressed = false
        private var line: Path? = null; private var lineStart = 0L; private var lineMs = 1L
        private var ring: RectF? = null; private var ringAt = 0L
        private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
        private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE; strokeCap = Paint.Cap.ROUND; strokeJoin = Paint.Join.ROUND }
        private val arrow = Path().apply { moveTo(0f, 0f); lineTo(0f, 25f); lineTo(6.5f, 19f); lineTo(11f, 28.5f); lineTo(15.5f, 26.5f); lineTo(11.2f, 17.4f); lineTo(19.5f, 17f); close() }

        @Synchronized fun flyTo(x: Float, y: Float, press: Boolean): Long {
            val now = SystemClock.uptimeMillis()
            if (fx < 0) { fx = width / 2f; fy = height * .8f } else { val (a, b) = at(now); fx = a; fy = b }
            tx = x; ty = y; start = now; pressed = press
            dur = (60 + hypot(tx - fx, ty - fy) / dp / 8).toLong().coerceIn(60, 130)
            postInvalidate()
            return dur
        }
        @Synchronized fun trail(p: Path, ms: Long) { line = p; lineStart = SystemClock.uptimeMillis(); lineMs = ms; postInvalidate() }
        @Synchronized fun circle(r: RectF) { r.inset(-10 * dp, -10 * dp); ring = r; ringAt = SystemClock.uptimeMillis(); postInvalidate() }
        @Synchronized fun clear() { ring = null; line = null; postInvalidate() }

        private fun at(now: Long): Pair<Float, Float> {
            val k = ((now - start).toFloat() / dur).coerceIn(0f, 1f)
            val e = 1 - (1 - k) * (1 - k) * (1 - k)
            return fx + (tx - fx) * e to fy + (ty - fy) * e
        }

        @Synchronized override fun onDraw(canvas: Canvas) {
            val now = SystemClock.uptimeMillis()
            var more = false
            line?.let { p ->
                val age = now - lineStart
                if (age < lineMs + 350) {
                    val m = PathMeasure(p, false); val part = Path()
                    m.getSegment(0f, m.length * (age.toFloat() / lineMs).coerceAtMost(1f), part, true)
                    val fade = 1f - (age - lineMs).coerceAtLeast(0) / 350f
                    stroke.color = CYAN
                    stroke.strokeWidth = 14 * dp; stroke.alpha = (60 * fade).toInt(); canvas.drawPath(part, stroke)
                    stroke.strokeWidth = 4 * dp; stroke.alpha = (255 * fade).toInt(); canvas.drawPath(part, stroke)
                    more = true
                } else line = null
            }
            ring?.let { r ->
                val age = now - ringAt
                if (age < 9000) {
                    val grow = (1 - (age / 260f).coerceAtMost(1f)) * 40 * dp
                    stroke.strokeWidth = 5 * dp; stroke.color = LIME
                    canvas.drawRoundRect(r.left - grow, r.top - grow, r.right + grow, r.bottom + grow, 18 * dp, 18 * dp, stroke)
                    more = true
                } else ring = null
            }
            if (fx >= 0 && now - start < 2500) {
                val (x, y) = at(now)
                val since = now - start - dur
                if (pressed && since in 0..380) {
                    val k = since / 380f
                    stroke.strokeWidth = 3 * dp; stroke.color = CYAN; stroke.alpha = ((1 - k) * 255).toInt()
                    canvas.drawCircle(x, y, (8 + 30 * k) * dp, stroke)
                }
                canvas.save(); canvas.translate(x, y); canvas.scale(dp * 1.25f, dp * 1.25f)
                fill.color = CYAN; fill.setShadowLayer(8f, 0f, 2f, 0xAA000000.toInt()); canvas.drawPath(arrow, fill); fill.clearShadowLayer()
                stroke.strokeWidth = 1.6f; stroke.color = Color.WHITE; canvas.drawPath(arrow, stroke)
                canvas.restore()
                more = true
            }
            if (more) postInvalidateOnAnimation()
        }
    }

    companion object {
        const val CYAN = 0xFF22D3EE.toInt()
        const val LIME = 0xFFA3E635.toInt()
    }
}
