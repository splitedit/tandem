package app.tandem.android

import android.Manifest
import android.accessibilityservice.AccessibilityService
import android.app.KeyguardManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.accessibility.AccessibilityEvent
import app.tandem.android.core.Act
import app.tandem.android.core.Dir
import app.tandem.android.core.Ears
import app.tandem.android.core.Heard
import app.tandem.android.core.Words
import java.io.File

class AgentService : AccessibilityService() {
    private val ui = Handler(Looper.getMainLooper())
    private val ears = Ears()
    lateinit var config: Config; private set
    private lateinit var watch: Stopwatch
    lateinit var eyes: Eyes; private set
    private lateinit var hands: Hands
    private lateinit var overlay: Overlay
    private lateinit var phone: Phone
    lateinit var memory: Memory; private set
    private var answering: Inbox.Msg? = null
    private val awake by lazy { getSystemService(android.os.PowerManager::class.java).newWakeLock(android.os.PowerManager.PARTIAL_WAKE_LOCK, "tandem:listen") }
    lateinit var listener: Listener; private set
    private lateinit var mouth: Mouth
    private lateinit var words: Words
    private var lessons = ArrayDeque<String>()
    lateinit var agent: Agent; private set

    private var appsChanged: BroadcastReceiver? = null
    private var screenChanged: BroadcastReceiver? = null

    override fun onConfigurationChanged(c: android.content.res.Configuration) { super.onConfigurationChanged(c); if (::overlay.isInitialized) overlay.turned() }

    override fun onServiceConnected() {
        config = Config(this); watch = Stopwatch(this); eyes = Eyes(this)
        overlay = Overlay(this, onPill = { if (mouth.talking) mouth.stop() else togglePill() }, onAnswer = { agent.answer(it) }, onOutsideTouch = {
            // A real finger on the screen always wins.
            if (agent.running && SystemClock.uptimeMillis() > hands.busyUntil) { agent.stop("touched the screen"); mouth.stop() }
            // Long answers can be cut off with a touch.
            else if (!agent.running && mouth.talking) mouth.stop()
        })
        hands = Hands(this, overlay, watch)
        words = Words({ d -> val at = SystemClock.uptimeMillis() - Words.HANG * 10; ui.postAtFrontOfQueue {
            if (d == "stop") { if (agent.running) { overlay.say("Stopped", Overlay.Mood.LISTENING); heard(Heard.Stop, at) } }
            else if (ears.gameMode && ears.ownMove(Dir.valueOf(d.uppercase()), at)) heard(Heard.Quick(Act.Swipe(Dir.valueOf(d.uppercase())), d), at)
        } }, ::taught)
        Words.ALL.forEach { d -> examples(d).forEach { f -> runCatching { words.learn(d, f.readShorts()) } } }
        listener = Listener(this, ears, { if (!ears.gameMode) agent.speaking(); if (lessons.isEmpty()) overlay.say(it, Overlay.Mood.LISTENING) }, ::heard, { words.silentFor }) { overlay.say(it, Overlay.Mood.OFF) }
        listener.mic.words = words::feed; listener.mic.silent = { words.silentFor > 500 }
        mouth = Mouth(this) { talking -> listener.mute(talking) }
        phone = Phone(this, overlay); memory = Memory(this)
        agent = Agent(this, config, eyes, hands, overlay, phone, memory, watch, { mouth.say(it) }, { ears.waitingForAnswer = it })
        ears.busy = { agent.running }; ears.knowsApp = agent::knows
        ownWords()
        overlay.show()
        Thread { agent.learnApps() }.start()
        // The list goes stale when an app is installed or removed.
        registerReceiver(object : BroadcastReceiver() { override fun onReceive(c: Context, i: Intent) { Thread { agent.learnApps() }.start() } }.also { appsChanged = it },
            IntentFilter(Intent.ACTION_PACKAGE_ADDED).apply { addAction(Intent.ACTION_PACKAGE_REMOVED); addDataScheme("package") })
        // Nobody wants a glowing bar on a sleeping phone.
        registerReceiver(object : BroadcastReceiver() { override fun onReceive(c: Context, i: Intent) { 
            if (i.action == Intent.ACTION_SCREEN_OFF) {
                // Coming back on can be faster than this message.
                if (!getSystemService(android.os.PowerManager::class.java).isInteractive) overlay.visible(false)
                if (listener.on) { if (config.always) { agent.stop("screen off"); quietAgain(); if (!awake.isHeld) awake.acquire(12 * 3600_000L) } else togglePill() }
            } else { overlay.visible(true); if (awake.isHeld) awake.release() }
        } }.also { screenChanged = it },
            IntentFilter(Intent.ACTION_SCREEN_OFF).apply { addAction(Intent.ACTION_USER_PRESENT); addAction(Intent.ACTION_SCREEN_ON) })
        me = this
    }

    /** The game words learned by voice are used as soon as there are enough examples of each. */
    private fun ownWords() { words.on = words.ready; ears.ownWords = words.ready }

    /** Not waiting for the text of a message any more. */
    private fun quietAgain() { ears.dictating = false; answering = null; ui.removeCallbacks(giveUp) }
    private val giveUp = Runnable { dropReply() }
    private fun dropReply() { if (ears.dictating) { quietAgain(); overlay.say("Okay, another time", Overlay.Mood.LISTENING) } }

    /** "Reply": the next sentence is the message, word for word. */
    private fun reply(text: String, words: String, at: Long) {
        // No message waiting? Then it is probably about the chat on the screen.
        val m = phone.newest() ?: return agent.task(words, at)
        if (text.isNotEmpty()) return agent.reply(m, text)
        agent.stop("new command"); answering = m; ears.dictating = true
        val q = "What should I say to ${m.from}?"
        overlay.say(q, Overlay.Mood.LISTENING); if (config.speak) mouth.say(q)
        ui.removeCallbacks(giveUp); ui.postDelayed(giveUp, 25_000)
    }

    /** From the side button or the quick settings. */
    fun startTalking() { if (!listener.on) togglePill() }

    fun togglePill() {
        if (listener.on) {
            listener.stop(); agent.stop("pill"); mouth.stop(); ears.gameMode = false; words.teaching = null; lessons.clear(); quietAgain(); if (awake.isHeld) awake.release()
            overlay.say("Tap the dot to talk", Overlay.Mood.OFF)
        } else if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            overlay.say("Allow the microphone in the app first", Overlay.Mood.OFF)
        } else if (!config.hasKey) {
            overlay.say("Sign in to Tandem in the app first", Overlay.Mood.OFF)
        } else {
            Brain(config).warmUp(); listener.start()
            overlay.say("Listening", Overlay.Mood.LISTENING)
        }
    }

    private fun examples(d: String) = (0 until EXAMPLES).map { File(filesDir, "word_${d}_$it") }.filter { it.exists() }
    private fun File.readShorts(): ShortArray { val b = readBytes(); return ShortArray(b.size / 2) { ((b[2 * it + 1].toInt() shl 8) or (b[2 * it].toInt() and 255)).toShort() } }

    /** Asks for each game word a few times. The sound stays on the phone. */
    fun teach() {
        if (!listener.on) togglePill()
        if (!listener.on) return
        agent.stop("learning"); ears.gameMode = false; words.on = false
        // Mixed order: words said three times in a row all sound the same.
        lessons = ArrayDeque((0 until EXAMPLES).flatMap { Words.ALL })
        Words.ALL.forEach { d -> words.forget(d); examples(d).forEach(File::delete) }
        ui.postDelayed(::nextLesson, 1200)
    }
    private fun nextLesson() {
        val d = lessons.firstOrNull(); words.teaching = d
        if (d != null) { overlay.say("Say: $d   (${lessons.size} left)", Overlay.Mood.LISTENING); return }
        ownWords(); ears.reset()
        overlay.say("Learned your voice. Say: game mode", Overlay.Mood.LISTENING)
    }
    private fun taught(d: String, sound: ShortArray) {
        words.teaching = null
        ui.post {
            if (lessons.removeFirstOrNull() == null) return@post
            val b = ByteArray(sound.size * 2) { (sound[it / 2].toInt() shr (if (it % 2 == 0) 0 else 8)).toByte() }
            File(filesDir, "word_${d}_${examples(d).size}").writeBytes(b)
            ui.postDelayed(::nextLesson, 250)
        }
    }

    /** A locked phone does only what anybody holding it could do anyway. */
    private val harmless = setOf("UNLOCK", "FLASHLIGHT", "VOLUME", "MUTE", "UNMUTE", "VIBRATE", "PLAY", "PAUSE", "NEXTTRACK", "PREVTRACK", "TIME", "DATE", "BATTERY")
    private fun locked() = getSystemService(KeyguardManager::class.java).isKeyguardLocked.also { if (it) overlay.say("Unlock the phone first", Overlay.Mood.OFF) }

    /** Test builds only: write down what was understood, but do nothing. */
    var dry = false
    private fun heard(h: Heard, lastWordAt: Long) {
        if (BuildConfig.TESTS && h !is Heard.Maybe) { android.util.Log.i("TandemHeard", "${SystemClock.uptimeMillis()} last word $lastWordAt: $h"); if (dry) return }
        if ((h is Heard.Maybe || h is Heard.Early) && (lessons.isNotEmpty() || getSystemService(KeyguardManager::class.java).isKeyguardLocked)) return
        if (h != Heard.Stop && !(h is Heard.Quick && h.act is Act.Phone && h.act.what in harmless) && locked()) return
        // "stop" is one of the words to learn. Only the dot ends the lesson early.
        if (lessons.isNotEmpty()) return
        when (h) {
            Heard.Teach -> teach()
            is Heard.Maybe -> agent.prepare(h.words)
            is Heard.Early -> agent.early(h.act)
            is Heard.Dictated -> answering?.let { m -> quietAgain(); agent.reply(m, h.text) }
            is Heard.Quick -> if (h.act is Act.Phone && h.act.what == "REPLY") reply(h.act.arg, h.words, lastWordAt) else agent.quick(h.act, h.words, lastWordAt)
            is Heard.GameMode -> {
                agent.stop("game mode")
                overlay.say(if (h.on) "Game mode: left, right, up, down" else "Game mode off", Overlay.Mood.LISTENING)
            }
            Heard.Stop -> { dropReply(); agent.stop("stop"); mouth.stop() }
            is Heard.Answer -> agent.answer(h.yes)
            is Heard.Task -> agent.task(h.words, lastWordAt)
        }
    }

    /** A typed command goes through the same path as a spoken one, without the wait for a pause. */
    fun typed(words: String) {
        ui.post {
            val e = Ears().apply { gameMode = ears.gameMode; knowsApp = agent::knows; waitingForAnswer = ears.waitingForAnswer }
            val now = SystemClock.uptimeMillis()
            if (ears.dictating) return@post heard(Heard.Dictated(words), now)
            e.hear(words, now, phraseOver = true).forEach { heard(it, now) }
            ears.gameMode = e.gameMode
        }
    }

    override fun onAccessibilityEvent(e: AccessibilityEvent?) {
        if (::eyes.isInitialized && e?.packageName != packageName) eyes.lastChange = SystemClock.uptimeMillis()
    }

    override fun onInterrupt() {}

    override fun onDestroy() {
        me = null
        listOfNotNull(appsChanged, screenChanged).forEach(::unregisterReceiver)
        if (::agent.isInitialized) { agent.stop("service off"); listener.stop(); mouth.close(); overlay.remove() }
        super.onDestroy()
    }

    companion object { private const val EXAMPLES = 3; @Volatile var me: AgentService? = null; private set }
}
