package app.tandem.android

import android.accessibilityservice.AccessibilityService
import android.app.NotificationManager
import android.content.Context
import android.content.Intent
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraManager
import android.media.AudioManager
import android.net.Uri
import android.os.BatteryManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.AlarmClock
import android.view.KeyEvent
import android.view.accessibility.AccessibilityNodeInfo
import app.tandem.android.core.Act
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** What the phone can do at once, without a screen to look at and without Claude. */
class Phone(private val s: AccessibilityService, private val overlay: Overlay) {
    /** [say] is the spoken answer. [mine] = false: this one needs Claude after all. */
    class Result(val ok: Boolean, val say: String = "", val mine: Boolean = true)

    private val audio = s.getSystemService(AudioManager::class.java)
    private val cameras = s.getSystemService(CameraManager::class.java)
    private val ui = Handler(Looper.getMainLooper())
    @Volatile private var light = false
    private var at = 0
    private var readAt = -1_000_000L

    init {
        runCatching { cameras.registerTorchCallback(object : CameraManager.TorchCallback() { override fun onTorchModeChanged(id: String, on: Boolean) { light = on } }, ui) }
    }

    private fun start(i: Intent) = runCatching { s.startActivity(i.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }.isSuccess

    /** Moves the slider in the quick panel, like a finger would, so it needs no extra permission. */
    private val closePanel = Runnable { s.performGlobalAction(AccessibilityService.GLOBAL_ACTION_DISMISS_NOTIFICATION_SHADE); closedAt = SystemClock.uptimeMillis() }
    @Volatile private var closedAt = 0L
    private fun bright(to: String): Result {
        ui.removeCallbacks(closePanel)
        // The panel can't open while it is still closing.
        (closedAt + 500 - SystemClock.uptimeMillis()).takeIf { it > 0 }?.let { Thread.sleep(it) }
        s.performGlobalAction(AccessibilityService.GLOBAL_ACTION_QUICK_SETTINGS)
        val until = SystemClock.uptimeMillis() + 2500
        var bar: AccessibilityNodeInfo? = null
        while (bar == null && SystemClock.uptimeMillis() < until) { Thread.sleep(40); bar = s.windows.firstNotNullOfOrNull { w -> w.root?.let(::slider) } }
        val r = bar?.rangeInfo
        val ok = r != null && run {
            val span = r.max - r.min
            val v = when (to) { "up" -> r.current + span * .25f; "down" -> r.current - span * .25f; else -> r.min + span * (to.filter { it.isDigit() }.toIntOrNull() ?: 50) / 100 }
            bar!!.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SET_PROGRESS.id, Bundle().apply { putFloat(AccessibilityNodeInfo.ACTION_ARGUMENT_PROGRESS_VALUE, v.coerceIn(r.min, r.max)) })
        }
        ui.postDelayed(closePanel, 700)
        return Result(ok, if (ok) "" else "I could not reach the brightness")
    }
    private fun slider(n: AccessibilityNodeInfo): AccessibilityNodeInfo? {
        if (n.rangeInfo != null && n.isVisibleToUser && Regex("bright", RegexOption.IGNORE_CASE).containsMatchIn("${n.contentDescription} ${n.viewIdResourceName} ${n.stateDescription}")) return n
        for (i in 0 until n.childCount) n.getChild(i)?.let(::slider)?.let { return it }
        return null
    }

    fun run(a: Act.Phone): Result = when (a.what) {
        "VOLUME" -> {
            val max = audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC); val now = audio.getStreamVolume(AudioManager.STREAM_MUSIC)
            val step = maxOf(1, max / 7)
            val to = when (a.arg.lowercase()) { "up" -> now + step; "down" -> now - step; else -> (a.arg.filter { it.isDigit() }.toIntOrNull() ?: 50) * max / 100 }
            audio.setStreamVolume(AudioManager.STREAM_MUSIC, to.coerceIn(0, max), AudioManager.FLAG_SHOW_UI); Result(true)
        }
        "BRIGHTNESS" -> bright(a.arg.lowercase())
        "MUTE" -> {
            audio.setStreamVolume(AudioManager.STREAM_MUSIC, 0, AudioManager.FLAG_SHOW_UI)
            if (runCatching { audio.ringerMode = AudioManager.RINGER_MODE_SILENT }.isFailure) runCatching { audio.ringerMode = AudioManager.RINGER_MODE_VIBRATE }
            Result(audio.ringerMode != AudioManager.RINGER_MODE_NORMAL)
        }
        "VIBRATE" -> { runCatching { audio.ringerMode = AudioManager.RINGER_MODE_VIBRATE }; Result(audio.ringerMode == AudioManager.RINGER_MODE_VIBRATE) }
        "UNMUTE" -> {
            runCatching { audio.ringerMode = AudioManager.RINGER_MODE_NORMAL }
            if (audio.getStreamVolume(AudioManager.STREAM_MUSIC) == 0) audio.setStreamVolume(AudioManager.STREAM_MUSIC, audio.getStreamMaxVolume(AudioManager.STREAM_MUSIC) / 3, AudioManager.FLAG_SHOW_UI)
            Result(audio.ringerMode == AudioManager.RINGER_MODE_NORMAL, "Sound is on")
        }
        "FLASHLIGHT" -> {
            val on = when (a.arg.lowercase()) { "on" -> true; "off" -> false; else -> !light }
            val id = cameras.cameraIdList.firstOrNull { cameras.getCameraCharacteristics(it).get(CameraCharacteristics.FLASH_INFO_AVAILABLE) == true }
            if (id != null && runCatching { cameras.setTorchMode(id, on) }.isSuccess) Result(true) else Result(false, "The camera is using the light")
        }
        "SCREENSHOT" -> {
            overlay.visible(false); Thread.sleep(120)
            val ok = s.performGlobalAction(AccessibilityService.GLOBAL_ACTION_TAKE_SCREENSHOT)
            ui.postDelayed({ overlay.visible(true) }, 900)
            Result(ok)
        }
        "LOCK" -> Result(s.performGlobalAction(AccessibilityService.GLOBAL_ACTION_LOCK_SCREEN))
        "UNLOCK" -> Result(start(Intent(s, TalkActivity::class.java).putExtra("unlock", true)))
        "QUICKSETTINGS" -> Result(s.performGlobalAction(AccessibilityService.GLOBAL_ACTION_QUICK_SETTINGS))
        "INBOX" -> inbox()
        "WHO" -> current { m -> "From ${m.from}, ${m.app}, ${ago(m.at)}" }
        "READ" -> if (SystemClock.uptimeMillis() - readAt > 180_000 && messages().isEmpty()) Result(true, mine = false)
            else current { m -> m.from + ". " + m.lines.joinToString(". ").take(600) }
        "NEXT" -> { at++; if (at >= messages().size) { at = 0; Result(true, "That was the last one") } else current { m -> m.from + ". " + m.lines.joinToString(". ").take(600) } }
        "MAIL" -> {
            val p = a.arg.split('|').map { it.trim() }
            val i = Intent(Intent.ACTION_SENDTO, Uri.parse("mailto:" + Uri.encode(p[0].takeIf { '@' in it }.orEmpty(), "@")))
                .putExtra(Intent.EXTRA_SUBJECT, p.getOrElse(1) { "" }).putExtra(Intent.EXTRA_TEXT, p.getOrElse(2) { "" }.replace("\\n", "\n"))
            Result(start(Intent(i).setPackage("com.google.android.gm")) || start(i))
        }
        "TIME" -> Result(true, "It's " + SimpleDateFormat("H:mm", Locale.US).format(Date()))
        "DATE" -> Result(true, SimpleDateFormat("EEEE, MMMM d", Locale.US).format(Date()))
        "BATTERY" -> s.getSystemService(BatteryManager::class.java).run {
            val p = getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY)
            Result(true, "$p percent" + if (isCharging) ", charging" else "")
        }
        "TIMER" -> {
            val sec = seconds(a.arg)
            val ok = sec > 0 && start(Intent(AlarmClock.ACTION_SET_TIMER).putExtra(AlarmClock.EXTRA_LENGTH, sec).putExtra(AlarmClock.EXTRA_SKIP_UI, true))
            Result(ok, if (ok) "Timer started" else "")
        }
        "ALARM" -> {
            val (h, m) = Regex("(\\d{1,2})\\D+(\\d{2})").find(a.arg)?.destructured?.let { (x, y) -> x.toInt() to y.toInt() } ?: (-1 to 0)
            val ok = h in 0..23 && start(Intent(AlarmClock.ACTION_SET_ALARM).putExtra(AlarmClock.EXTRA_HOUR, h).putExtra(AlarmClock.EXTRA_MINUTES, m).putExtra(AlarmClock.EXTRA_SKIP_UI, true))
            Result(ok, if (ok) "Alarm set for %d:%02d".format(h, m) else "")
        }
        "PLAY" -> key(KeyEvent.KEYCODE_MEDIA_PLAY)
        "PAUSE" -> key(KeyEvent.KEYCODE_MEDIA_PAUSE)
        "NEXTTRACK" -> key(KeyEvent.KEYCODE_MEDIA_NEXT)
        "PREVTRACK" -> key(KeyEvent.KEYCODE_MEDIA_PREVIOUS)
        "YOUTUBE" -> Intent(Intent.ACTION_VIEW, Uri.parse("https://www.youtube.com/results?search_query=" + Uri.encode(a.arg))).let { Result(start(Intent(it).setPackage("com.google.android.youtube")) || start(it)) }
        "MAPS" -> Intent(Intent.ACTION_VIEW, Uri.parse("https://www.google.com/maps/dir/?api=1&destination=" + Uri.encode(a.arg))).let { Result(start(Intent(it).setPackage("com.google.android.apps.maps")) || start(it)) }
        "MISSING" -> Result(true, "${a.arg} isn't installed on this phone")
        "HELP" -> Result(true, "Just say what you want. I can open apps, read and answer messages, change the sound, take a screenshot, or do things in any app for you.")
        else -> Result(false, mine = false)
    }

    private fun key(code: Int): Result {
        val t = SystemClock.uptimeMillis()
        audio.dispatchMediaKeyEvent(KeyEvent(t, t, KeyEvent.ACTION_DOWN, code, 0)); audio.dispatchMediaKeyEvent(KeyEvent(t, t, KeyEvent.ACTION_UP, code, 0))
        return Result(true)
    }
    private fun seconds(v: String): Int { v.trim().toIntOrNull()?.let { return it }
        return Regex("(\\d+)\\s*([hms]?)").findAll(v.lowercase()).sumOf { it.groupValues[1].toInt() * when (it.groupValues[2]) { "h" -> 3600; "s" -> 1; else -> 60 } } }

    // Messages

    private fun messages() = Inbox.me?.all().orEmpty().filter { it.chat }
    private val closed get() = Result(false, "Turn on notifications for Tandem in the app first")
    fun newest(): Inbox.Msg? = messages().getOrNull(at)
    fun mails() = Inbox.me?.all().orEmpty().filter { it.mail }

    private fun inbox(): Result {
        Inbox.me ?: return closed
        val all = Inbox.me!!.all(); val chats = all.filter { it.chat }; val rest = all.filter { !it.chat }
        at = 0; readAt = SystemClock.uptimeMillis()
        s.performGlobalAction(AccessibilityService.GLOBAL_ACTION_NOTIFICATIONS)
        if (all.isEmpty()) return Result(true, "Nothing new")
        val people = chats.map { it.from }.distinct()
        val said = ArrayList<String>()
        if (chats.isNotEmpty()) said += "${chats.size} ${if (chats.size == 1) "message" else "messages"}, from " + people.take(3).joinToString(", ") + if (people.size > 3) " and others" else ""
        if (rest.isNotEmpty()) said += (if (chats.isEmpty()) "No messages. " else "") + "Also " + rest.map { it.app }.filter { it.isNotBlank() }.distinct().take(4).joinToString(", ")
        return Result(true, said.joinToString(". "))
    }

    private fun current(tell: (Inbox.Msg) -> String): Result {
        Inbox.me ?: return closed
        readAt = SystemClock.uptimeMillis()
        val m = newest() ?: return Result(true, "No new messages")
        return Result(true, tell(m))
    }

    private fun ago(at: Long): String {
        val m = ((System.currentTimeMillis() - at) / 60_000).toInt()
        return when { m < 1 -> "just now"; m < 60 -> "$m ${if (m == 1) "minute" else "minutes"} ago"; m < 1440 -> "${m / 60} ${if (m < 120) "hour" else "hours"} ago"; else -> "${m / 1440} days ago" }
    }
}
