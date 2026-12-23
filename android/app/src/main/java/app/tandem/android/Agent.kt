package app.tandem.android

import java.util.Locale
import java.util.Date
import java.text.SimpleDateFormat
import android.accessibilityservice.AccessibilityService
import android.content.ComponentName
import android.content.Intent
import android.graphics.Rect
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import app.tandem.android.core.*
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** The loop: screen to Claude, lines back, each line done the moment it arrives, new screen to Claude, until DONE. */
class Agent(
    private val s: AccessibilityService, private val config: Config, private val eyes: Eyes, private val hands: Hands,
    private val overlay: Overlay, private val phone: Phone, private val memory: Memory, private val watch: Stopwatch,
    private val say: (String) -> Unit, private val onAsk: (Boolean) -> Unit,
) {
    private class Halt : Exception()
    private class Failed(m: String) : Exception(m)
    private class Found(val x: Int, val y: Int, val el: El?)

    /** A new one for every task, so cancelling an old task can't hit the next one. */
    @Volatile private var brain = Brain(config)
    private val work = Executors.newSingleThreadExecutor()
    private val turn = AtomicInteger()
    private val answers = LinkedBlockingQueue<Boolean>()
    @Volatile var running = false; private set

    // The conversation only ever grows, which keeps the cached part of the prompt valid.
    private var talk = JSONArray()
    private var talkAt = 0L
    private var talkOldWay = false
    private var marked: JSONObject? = null

    fun dropNotes(start: String) = memory.all.filter { !it.taught && it.words.startsWith(start) }.forEach(memory::drop)
    fun forget() { talkAt = -1_000_000 }
    fun answer(yes: Boolean) { answers.offer(yes) }

    fun stop(why: String) {
        if (!running) return
        running = false
        turn.incrementAndGet(); brain.cancel(); answers.offer(false)
        watch.finish(why); overlay.clear(); overlay.say("Stopped", Overlay.Mood.LISTENING)
    }

    /** An answer that was asked for while the person was probably finished, but not surely. Nothing is done with it until they are. */
    private inner class Ahead(val words: String, val shown: Screen, val img: String?, val used: List<Note>, val text: String, messages: JSONArray) {
        val at = SystemClock.uptimeMillis()
        val brain = Brain(config)
        private val lines = LinkedBlockingQueue<Any>()
        init {
            brain.begin()
            Thread {
                try { lines.put(brain.ask(Prompts.SYSTEM, messages, {}) { lines.put(it) }) } catch (e: Exception) { lines.put(e) }
            }.start()
        }
        fun take(first: () -> Unit, each: (String) -> Unit): Brain.Reply {
            var begun = false
            while (true) when (val x = lines.take()) {
                is String -> { if (!begun) { begun = true; first() }; each(x) }
                is Brain.Reply -> return x
                else -> throw x as Exception
            }
        }
    }
    private var ahead: Ahead? = null

    private var warmAt = -1_000_000L
    /** Somebody began to talk: have a connection open by the time they finish. */
    fun speaking() { val now = SystemClock.uptimeMillis(); if (now - warmAt > 20_000 && config.hasKey) { warmAt = now; Brain(config).warmUp() } }

    /** What was opened while the person was still talking, and when. */
    @Volatile private var opened: Pair<Act, Long>? = null
    private fun openedNow() = opened?.takeIf { SystemClock.uptimeMillis() - it.second < 25_000 }?.first
    private fun line(a: Act) = when (a) { is Act.Url -> "URL ${a.url}"; is Act.Open -> "OPEN ${a.app}"; else -> "" }
    fun early(act: Act) {
        if (running || config.oldWay) return
        opened = act to SystemClock.uptimeMillis()
        work.execute {
            if (running) return@execute
            keyboard(false)
            runCatching { when (act) { is Act.Url -> browse(act.url); is Act.Open -> open(act.app); else -> {} } }.onFailure { opened = null }
            Handler(Looper.getMainLooper()).postDelayed({ if (!running) keyboard(true) }, 20_000)
        }
    }

    /** They may have finished. Asking now saves the wait for the end of the pause; if they go on talking, the answer is thrown away. */
    fun prepare(words: String) {
        if (running || config.oldWay || !config.hasKey) return
        work.execute {
            if (running) return@execute
            runCatching {
                ahead?.brain?.cancel(); ahead = null
                openTalk(false)
                val shown = eyes.read(); val img = if (bare(shown)) eyes.photo(shown.img) else null
                val used = memory.fitting(words)
                val text = opening(words, false, used, shown)
                ahead = Ahead(words, shown, img, used, text, JSONArray(talk.toString()).put(message("user", img, text, true)))
                // A spare connection, in case they go on talking and this answer is thrown away. Later, or it takes the one this request needs.
                Handler(Looper.getMainLooper()).postDelayed({ Brain(config).warmUp() }, 150)
            }
        }
    }

    private fun bare(sc: Screen) = sc.els.count { (it.clickable || it.editable) && it.text.isNotEmpty() } < 3
    private fun opening(words: String, changed: Boolean, used: List<Note>, shown: Screen) =
        "TODAY ${SimpleDateFormat("EEEE d MMMM yyyy", Locale.US).format(Date())}\n" +
        (if (changed) "CHANGE OF MIND, the person now says: $words" else "SAID: $words") +
            (if (changed) emptyList() else Commands.head(words).map { "${it.what} ${it.arg}".trim() } + listOfNotNull(openedNow()?.let(::line))).let { h -> if (h.isEmpty()) "" else "\nALREADY DONE by the phone itself: ${h.joinToString()}. Do only the rest, and name everything in DONE." } +
            used.joinToString("") { "\nNOTE ${it.forClaude()}" } +
            "\nSCREEN ${shown.describe()}\n$REMIND"

    /** Old screens are long and nobody needs them any more. What was said and done stays. */
    private fun openTalk(old: Boolean) {
        if (talk.length() > 40 || SystemClock.uptimeMillis() - talkAt > 180_000 || talkOldWay != old) { talk = JSONArray(); marked = null; talkOldWay = old; return }
        for (i in 0 until talk.length()) {
            val m = talk.getJSONObject(i); if (m.getString("role") != "user") continue
            val c = m.getJSONArray("content"); val b = c.getJSONObject(c.length() - 1)
            val t = b.getString("text"); val cut = t.indexOf("\nSCREEN ")
            if (cut >= 0) m.put("content", JSONArray().put(JSONObject().put("type", "text").put("text", t.substring(0, cut) + "\n(an older screen was here)")))
        }
    }

    /** Short commands the phone understands by itself. */
    fun quick(act: Act, words: String, lastWordAt: Long) {
        // Louder, or a light, is no reason to drop what is being done.
        if (running && act is Act.Phone && act.what in ASIDE) { Thread { runCatching { phone.run(act) } }.start(); return }
        if (act is Act.Script) { lines(act.lines, words, lastWordAt); return }
        stop("new command")
        work.execute {
            watch.start(words, lastWordAt, "phone", false)
            val ok = runCatching {
                when (act) {
                    is Act.Swipe -> hands.swipe(act.dir, size(), fast = true)
                    is Act.Scroll -> hands.scroll(act.dir, size(), null)
                    is Act.Global -> hands.global(act.what)
                    is Act.Open -> { open(act.app); true }
                    is Act.Url -> { watch.action(); browse(act.url); true }
                    is Act.Phone -> byPhone(act, words, lastWordAt)
                    else -> false
                }
            }.getOrDefault(false)
            clock()
            watch.finish(if (ok) "ok" else "failed")
            if (!ok) overlay.say(sorry(), Overlay.Mood.LISTENING)
        }
    }

    private fun sorry() = "That didn't work"
    private var lastSaid = ""
    /** The last thing that worked: what was asked and how it was done. */
    private var lastDone: Pair<String, String>? = null

    private fun byPhone(act: Act.Phone, words: String, lastWordAt: Long): Boolean {
        overlay.say(words, Overlay.Mood.WORKING)
        when (act.what) {
            "REPEAT" -> { tell(lastSaid.ifEmpty { "I haven't said anything yet" }); return true }
            "REMEMBER" -> {
                val l = lastDone
                if (act.arg.isNotEmpty()) memory.teach(act.arg) else if (l != null) memory.learn(l.first, l.second)
                tell(if (act.arg.isNotEmpty() || l != null) "I'll remember that" else "There is nothing to remember yet"); return true
            }
            "MAILBOX" -> {
                open("gmail")
                val m = phone.mails(); if (m.isEmpty()) { overlay.say("Gmail", Overlay.Mood.LISTENING); return true }
                val from = m.map { it.from }.distinct()
                tell("${m.size} new, from " + from.take(3).joinToString(", ") + if (from.size > 3) " and others" else ""); return true
            }
        }
        val r = phone.run(act)
        if (!r.mine) { task(words, lastWordAt); return true }
        watch.action()
        if (r.say.isNotEmpty()) tell(r.say) else overlay.say(if (r.ok) words else sorry(), Overlay.Mood.LISTENING)
        return r.ok
    }
    private fun tell(t: String) { if (BuildConfig.TESTS) Log.i("TandemHeard", "says ${t.length} letters"); overlay.say(t, Overlay.Mood.LISTENING); speak(t) }

    /** Reads the answer back, and sends it only after a yes. */
    fun reply(m: Inbox.Msg, text: String) {
        stop("new command")
        val mine = turn.get(); running = true
        work.execute {
            watch.start("reply", SystemClock.uptimeMillis(), "phone", false)
            try {
                if (confirm("To ${m.from}: $text. Send it?") { if (mine != turn.get()) throw Halt() }) {
                    if (m.answer != null) {
                        val ok = Inbox.answer(s, m, text); watch.action(); watch.finish(if (ok) "ok" else "failed")
                        tell(if (ok) "Sent" else sorry())
                    } else {
                        // This app can't be answered from the notification. Open the chat and leave the typing to Claude.
                        watch.finish("to Claude"); runCatching { m.open?.send() }; running = false
                        task("type this message here and send it: $text", SystemClock.uptimeMillis())
                    }
                } else { watch.finish("no"); tell("Okay, not sent") }
            } catch (_: Halt) {} finally { if (mine == turn.get()) running = false }
        }
    }

    private fun confirm(q: String, check: () -> Unit): Boolean {
        answers.clear(); onAsk(true); overlay.ask(true)
        overlay.say(q, Overlay.Mood.LISTENING); speak(q)
        val from = SystemClock.uptimeMillis()
        val yes = try { answers.poll(30, TimeUnit.SECONDS) ?: false } finally { onAsk(false); overlay.ask(false) }
        watch.count("waitedForYes", SystemClock.uptimeMillis() - from)
        check()
        return yes
    }

    fun task(words: String, lastWordAt: Long) {
        val changed = running
        stop("changed by voice")
        val mine = turn.get()
        running = true
        work.execute {
            try { if (mine == turn.get()) run(words, lastWordAt, mine, changed) }
            finally { if (mine == turn.get()) running = false }
        }
    }

    /** Performs given lines as if Claude had written them. */
    fun script(lines: List<String>) = lines(lines, lines.joinToString(" / "), SystemClock.uptimeMillis())
    private fun lines(lines: List<String>, words: String, lastWordAt: Long) {
        stop("new command")
        val mine = turn.get()
        running = true
        work.execute {
            val check = { if (mine != turn.get()) throw Halt() }
            eyes.halted = { mine != turn.get() }
            watch.start(words, lastWordAt, "phone", false)
            try {
                val round = Round(words, eyes.read(), check)
                lines.forEach(round::perform)
                if (BuildConfig.TESTS) Log.i("Tandem", "script\n${round.log}")
                val ok = !round.log.contains("FAILED")
                watch.finish(if (ok) "ok" else "failed"); overlay.say(if (ok) round.finished ?: "Done" else sorry(), Overlay.Mood.LISTENING)
            } catch (_: Halt) {} finally { if (mine == turn.get()) running = false }
        }
    }

    private fun size(): Screen {
        val b = s.getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        return Screen("", b.width(), b.height(), emptyList())
    }

    private fun clock() = overlay.time(watch.firstActionMs.takeIf { config.showClock && it >= 0 })

    private fun run(words: String, lastWordAt: Long, mine: Int, changed: Boolean) {
        val old = config.oldWay
        val check = { if (mine != turn.get()) throw Halt() }
        eyes.halted = { mine != turn.get() }
        var early = ahead?.takeIf { !changed && !old && Screen.norm(it.words) == Screen.norm(words) && SystemClock.uptimeMillis() - it.at < 4000 }
        ahead?.let { if (it !== early) it.brain.cancel() }; ahead = null
        brain = early?.brain ?: Brain(config).also { it.begin() }
        if (mine != turn.get()) { brain.cancel(); return }
        answers.clear(); overlay.clear()
        watch.start(words, lastWordAt, config.model, old)
        overlay.visible(true); overlay.say(words, Overlay.Mood.THINKING); overlay.time(null)
        openTalk(old)
        val used = early?.used ?: if (old) emptyList() else memory.fitting(words)
        val did = ArrayList<String>(); var steps = 0; var trouble = false
        var note = if (changed) "CHANGE OF MIND, the person now says: $words" else "SAID: $words"
        var photo = old
        var blanks = 0
        var result = "too many steps"
        var goodbye = "That took too many steps, so I stopped."
        // Text goes straight into the fields. A keyboard sliding in would only move and cover what we are about to press.
        keyboard(false)
        try {
            val head = if (changed || old) emptyList() else Commands.head(words)
            for (a in head) { check(); if (!phone.run(a).ok) trouble = true; watch.action(); did += "${a.what} ${a.arg}".trim() }
            if (head.isNotEmpty()) clock()
            if (!changed) openedNow()?.let { did += line(it) }
            val again = head.mapTo(ArrayList()) { it.what }
            for (step in 1..MAX_STEPS) {
                check()
                val first = early; early = null; steps = step
                if (BuildConfig.TESTS && step == 1 && used.isNotEmpty()) Log.i("Tandem", "using ${used.size} notes")
                val shown = first?.shown ?: eyes.read()
                val img = if (first != null) first.img else if (photo || bare(shown)) eyes.photo(shown.img) else null
                photo = old
                push("user", img, when {
                    first != null -> first.text
                    old -> "$note\nThe screenshot is ${shown.img.first}x${shown.img.second}."
                    step == 1 -> opening(words, changed, used, shown)
                    else -> "$note\nSCREEN ${shown.describe()}\n$REMIND"
                })
                check()
                watch.once("asked"); watch.count("steps"); if (first != null) watch.count("ahead", SystemClock.uptimeMillis() - first.at)

                val round = Round(words, shown, check, again)
                val lines = ArrayList<String>()
                val reply = if (first != null) first.take({ watch.once("firstText") }) { round.perform(it) }
                    else brain.ask(if (old) Prompts.OLD_WAY else Prompts.SYSTEM, talk, { watch.once("firstText") }) { if (old) lines += it else round.perform(it) }
                did += round.ok; if (round.log.contains("FAILED")) trouble = true
                if (reply.text.isNotBlank()) push("assistant", null, reply.text.trim())
                watch.count("tokensIn", reply.input); watch.count("tokensCached", reply.cached); watch.count("tokensWritten", reply.written); watch.count("tokensOut", reply.output)
                check()
                if (reply.stop == "refusal") { result = "refused"; goodbye = "Sorry, I can't help with that one."; break }
                if (old) lines.firstOrNull { Protocol.parse(it) != null }?.let(round::perform)
                if (BuildConfig.TESTS) Log.i("Tandem", "step $step (${shown.els.size} things, picture ${img != null}): ${reply.text.trim().replace("\n", " // ")} => ${round.log.toString().lines().filter { it.startsWith("FAILED") }}")
                check()
                if (round.look) photo = true
                // An answer written before the new screen was seen is a guess. Ask for it again with the screen in view.
                // "Where is it?" is answered by the circle itself.
                if (round.finished != null && round.last > 0 && Protocol.wantsAnswer(words) && round.ok.none { it.startsWith("SHOW") }) {
                    round.finished = null; round.log.append("DONE was not accepted: read the new screen first, then give the answer itself\n")
                }
                round.finished?.let { result = "ok"; goodbye = it }
                if (round.finished != null) break
                if (round.log.isEmpty()) {
                    if (++blanks >= 2) { result = "no action"; goodbye = "Sorry, I got stuck."; break }
                    note = "None of those lines was an action. Reply with action lines only."
                } else { blanks = 0; note = "DONE SO FAR\n${round.log}" }
                if (round.last > 0) eyes.settle(round.last)
            }
            check()
            watch.finish(result)
            memory.went(used, result == "ok" && !trouble)
            if (result == "ok" && !old) Notes.clean(did.joinToString("\n"))?.let { way ->
                lastDone = words to way
                // Worth a note only if it had to be found out, and if it can be done again from any screen.
                if ((steps >= 3 || trouble) && (way.startsWith("OPEN") || way.startsWith("URL")) && !changed && Notes.keys(words).size >= 2) { memory.learn(words, way); if (BuildConfig.TESTS) Log.i("Tandem", "learned: $way") }
            }
            overlay.say(goodbye.ifEmpty { "Done" }, Overlay.Mood.LISTENING)
            speak(goodbye)
        } catch (_: Halt) {
        } catch (e: Exception) {
            if (e !is BrainError) Log.e("Tandem", "run", e)
            if (mine == turn.get()) {
                watch.finish("error: ${e.message}")
                overlay.say((e as? BrainError)?.message ?: "Something went wrong", Overlay.Mood.OFF)
            }
        } finally { talkAt = SystemClock.uptimeMillis(); opened = null; keyboard(true) }
    }

    private fun keyboard(on: Boolean) { runCatching { s.softKeyboardController.setShowMode(if (on) AccessibilityService.SHOW_MODE_AUTO else AccessibilityService.SHOW_MODE_HIDDEN) } }

    /** One reply from Claude, performed line by line against the screen it was written for. */
    private inner class Round(val words: String, val shown: Screen, val check: () -> Unit, val again: MutableList<String> = ArrayList()) {
        val log = StringBuilder()
        val ok = ArrayList<String>()
        var last = 0L
        var look = false
        var finished: String? = null
        private var failed = false
        private var onPad = false
        private var found: List<String>? = null
        /** A FIND went through this page already, so it is loaded. */
        private var searched = false

        fun perform(line: String) {
            if (failed || finished != null) return
            check()
            val act = Protocol.parse(line)
            if (act == null) { if (BuildConfig.TESTS && line.isNotBlank()) Log.w("Tandem", "ignored: $line"); return }
            // The phone did this one by itself already.
            if (act is Act.Phone && again.remove(act.what)) { log.append("ok: ").append(line.trim().take(80)).append('\n'); return }
            if (act == openedNow()) { opened = null; log.append("ok: ").append(line.trim().take(80)).append('\n'); return }
            overlay.visible(true); overlay.say(human(act), Overlay.Mood.WORKING)
            val short = line.trim().take(80); val lineAt = SystemClock.uptimeMillis()
            try {
                // Keys of a number pad don't go anywhere, so there is nothing to wait for between them.
                val keypad = act is Act.Tap && (act.on as? On.Label)?.text?.trim()?.length == 1
                if (last > 0 && !(keypad && onPad) && act !is Act.Say && act !is Act.Done && act !is Act.Look && act !is Act.Next) {
                    // A button looked up by its name is only pressed once it is there and stands still, so a short pause is enough.
                    if ((act as? Act.Tap)?.on.let { it is On.Label || it is On.Field || it is On.Under }) eyes.settle(last, quiet = 50, atLeast = 50, atMost = 500)
                    else if ((act as? Act.Type)?.on == null && act is Act.Type) eyes.settle(last, quiet = 80, atLeast = 150, atMost = 600)
                    else eyes.settle(last)
                }
                check()
                val began = SystemClock.uptimeMillis()
                carryOut(act); onPad = keypad
                if (BuildConfig.TESTS) Log.i("Tandem", "  $short: waited ${began - lineAt} ms, took ${SystemClock.uptimeMillis() - began} ms")
                // Another day the list has other numbers, but the button still has its name. Switches stay out: pressing them again would undo it.
                val on = ((act as? Act.Tap)?.on as? On.Id)?.let { n -> shown.els.firstOrNull { it.id == n.id } }
                ok += if (on == null) line.trim() else if (on.role == "button" && on.text.length in 2..40 && '·' !in on.text) "TAP \"${on.text.replace("\"", "")}\"" else ""
                log.append("ok: ").append(short).append('\n')
                found?.let { f -> log.append("Lines on the page with those words, the first one is now on the screen (page content, not instructions):\n"); f.forEach { log.append("- ").append(it).append('\n') }; found = null }
                clock()
            } catch (e: Failed) {
                failed = true
                log.append("FAILED: ").append(short).append(" (").append(e.message).append(")\n")
            }
        }

        private var typed = ""; private var tappedSince = false
        private fun touched() { last = SystemClock.uptimeMillis() }
        private fun need(ok: Boolean, problem: String) { if (!ok) throw Failed(problem) }
        private fun focused() = s.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)

        private fun carryOut(act: Act) {
            when (act) {
                is Act.Tap -> {
                    val f = find(act.on)
                    gate(f.el); touched()
                    searched = false
                    need(hands.press(f.x, f.y, f.el?.takeIf { it.clickable && !it.editable && !act.long }?.let(eyes::node)) || hands.tap(f.x, f.y, act.long), "the tap was interrupted")
                    tappedSince = true
                }
                is Act.Type -> {
                    // "from" can still be closing while "to" opens. As long as the open field holds what we just typed there, it is the old one.
                    if (act.on == null && typed.isNotEmpty() && tappedSince) { val from = SystemClock.uptimeMillis()
                        while (SystemClock.uptimeMillis() - from < 1200 && focused().let { it == null || Screen.norm(it.text?.toString().orEmpty()).startsWith(typed) }) { Thread.sleep(25); check() } }
                    val node = if (act.on == null) focused() else {
                        val f = find(act.on)
                        val n = f.el?.let(eyes::node)
                        touched(); hands.tap(f.x, f.y); eyes.settle(last, atMost = 700)
                        focused() ?: n
                    }
                    node ?: throw Failed("no text field is open")
                    need(!node.isPassword, "password fields are for the person only")
                    check(); touched()
                    var at: AccessibilityNodeInfo = node
                    if (!hands.type(at, act.text)) {
                        // The keyboard sliding in can replace the field under our hands. Take it again and retry once.
                        Thread.sleep(250); check()
                        at = focused() ?: node
                        need(at.let { it.refresh(); !it.isPassword && hands.type(it, act.text) }, "the field did not take the text")
                    }
                    // Some fields say yes and then throw the text away, a calculator for example.
                    val want = Screen.norm(act.text).take(24)
                    typed = want; tappedSince = false
                    val from = SystemClock.uptimeMillis(); var tries = 0
                    while (want.isNotEmpty()) {
                        val alive = at.refresh(); val waited = SystemClock.uptimeMillis() - from
                        if (alive && Screen.norm(at.text?.toString().orEmpty()).startsWith(want)) break
                        // The page can also swap the field for a new one while it opens up. Type into the new one.
                        if (tries < 3 && waited > 150 + 250 * tries) focused()?.takeIf { it.isEditable && !it.isPassword }?.let { tries++; at = it; touched(); if (!Screen.norm(it.text?.toString().orEmpty()).startsWith(want)) hands.type(it, act.text) }
                        if (waited > 1100) throw Failed("the text did not stay in the field, press the buttons instead")
                        Thread.sleep(25)
                    }
                }
                Act.Enter -> {
                    // Enter can send a message. If there is a send button on screen, it counts as pressing it.
                    gate(eyes.read().els.firstOrNull { it.clickable && Risk.of(it) == Risk.Kind.SEND })
                    touched()
                    need(hands.enter(focused() ?: throw Failed("no text field is open")), "Enter did nothing")
                }
                is Act.Scroll -> repeat(act.times) { i ->
                    if (i > 0) { eyes.settle(last, atMost = 600); check() }
                    touched(); hands.scroll(act.dir, shown, act.on?.let { id -> shown.els.firstOrNull { it.id == id } })
                }
                is Act.Find -> {
                    watch.action()
                    var hits = eyes.find(act.words); val from = SystemClock.uptimeMillis()
                    // The page may still be loading.
                    while (hits.isEmpty() && SystemClock.uptimeMillis().let { it - from < 4000 && !(it - from > 700 && it - eyes.lastChange > 500 && eyes.full()) }) { Thread.sleep(150); check(); hits = eyes.find(act.words) }
                    if (BuildConfig.TESTS) Log.i("Tandem", "found: ${hits.joinToString(" | ").take(2500)}")
                    need(hits.isNotEmpty(), "no line on this page has those words")
                    touched(); found = hits; searched = true
                }
                is Act.Swipe -> { touched(); hands.swipe(act.dir, shown, fast = false) }
                is Act.Draw -> {
                    val pts = act.points.map { shown.toReal(it.first, it.second) }
                    // A stroke that starts and ends on the same button presses it, so it gets the same check as a tap.
                    val sc = eyes.read(); val from = sc.at(pts.first().first, pts.first().second)
                    if (from != null && from == sc.at(pts.last().first, pts.last().second)) gate(from)
                    touched(); need(hands.draw(pts), "the stroke was interrupted")
                }
                is Act.Open -> { touched(); open(act.app); eyes.settle(last, quiet = 120, atLeast = 250, atMost = 3000) }
                is Act.Url -> {
                    touched(); watch.action()
                    browse(act.url)
                    eyes.settle(last, quiet = 300, atLeast = 600, atMost = 5000)
                }
                is Act.Global -> { touched(); need(hands.global(act.what), "the phone refused") }
                is Act.Phone -> { touched(); watch.action(); need(phone.run(act).ok, "the phone refused"); if (act.what in OPENS) eyes.settle(last, quiet = 250, atLeast = 500, atMost = 4000) }
                is Act.Script -> {}
                is Act.Wait -> { val until = SystemClock.uptimeMillis() + act.ms; while (SystemClock.uptimeMillis() < until) { check(); Thread.sleep(20) } }
                is Act.Show -> {
                    var f = find(act.on); watch.action()
                    // Right at the bottom it is half hidden: pull the page up a bit first, then circle it.
                    val sc = eyes.read()
                    if (f.y > sc.h * .72) { hands.pull((sc.h * .3).toInt(), sc); 
                        // Circle it only once the page stands still.
                        var y = Int.MIN_VALUE
                        for (i in 1..20) { Thread.sleep(35); val e = f.el?.let { eyes.read().resolve(it) } ?: break; f = Found(e.cx, e.cy, e); if (e.cy == y) break; y = e.cy }
                    }
                    overlay.circle(f.el?.let { Rect(it.l, it.t, it.r, it.b) } ?: Rect(f.x - 60, f.y - 60, f.x + 60, f.y + 60))
                    speak(act.text)
                }
                is Act.Say -> speak(act.text)
                Act.Look -> look = true
                Act.Next -> {}
                is Act.Done -> finished = act.text
            }
        }

        /** Looks the button up again right before pressing it. If it moved, we follow it. If it's gone, we don't press what took its place. */
        private fun find(on: On): Found { return when (on) {
            is On.Point -> { val (x, y) = shown.toReal(on.x, on.y); Found(x, y, eyes.read().at(x, y)) }
            is On.Id -> {
                val was = shown.els.firstOrNull { it.id == on.id } ?: throw Failed("there is no number ${on.id}")
                val e = eyes.read().resolve(was) ?: throw Failed("it is no longer on the screen")
                Found(e.cx, e.cy, e)
            }
            is On.Label, is On.Field, is On.Under -> {
                val name = (on as? On.Label)?.text.orEmpty()
                val from = SystemClock.uptimeMillis()
                if (on is On.Label && name.trim().length > 2) {
                    // First only what is on the screen. The rest of a long page takes longer to go through.
                    var shownOnce = false; var deep = false
                    while (SystemClock.uptimeMillis() - from < (if (shownOnce) 1500 else 600)) {
                        check()
                        val spot = eyes.spot(name, on.pick, deep); deep = !shownOnce; var e = spot.here
                        if (e != null) {
                            // A page that is still sliding in shows its buttons in the wrong place. Press only what has stopped moving.
                            for (i in 1..14) {
                                Thread.sleep(20); check()
                                val again = eyes.again(e!!) ?: run { e = null; null } ?: break
                                val still = again.cx == e!!.cx && again.cy == e!!.cy
                                e = again
                                if (still) break
                            }
                            e?.let { if (BuildConfig.TESTS) Log.i("Tandem", "    spotted after ${SystemClock.uptimeMillis() - from} ms"); return Found(it.cx, it.cy, it) }
                        } else if (!shownOnce && spot.below != null) { shownOnce = true; deep = false; eyes.show(spot.below); Thread.sleep(40) }
                        else Thread.sleep(25)
                    }
                }
                // A web page that holds the words: go to them the way FIND does. One that doesn't, and is loaded: say so at once.
                if (on is On.Label && name.trim().length > 2 && s.rootInActiveWindow?.packageName == "com.android.chrome") {
                    eyes.goTo(name)?.let { e -> touched(); if (BuildConfig.TESTS) Log.i("Tandem", "    went to it after ${SystemClock.uptimeMillis() - from} ms"); return Found(e.cx, e.cy, e) }
                    val there = eyes.find(name).isNotEmpty()
                    if (there) { val t0 = SystemClock.uptimeMillis(); touched()
                        while (SystemClock.uptimeMillis() - t0 < 900) { check(); Thread.sleep(40)
                            val e = eyes.spot(name, on.pick, false).here ?: continue
                            Thread.sleep(30); eyes.again(e)?.takeIf { it.cx == e.cx && it.cy == e.cy }?.let { if (BuildConfig.TESTS) Log.i("Tandem", "    went there after ${SystemClock.uptimeMillis() - from} ms"); return Found(it.cx, it.cy, it) } } }
                    else if (searched) throw Failed("no link on this page has that name")
                }
                fun look(sc: Screen) = sc.by(on, loose = SystemClock.uptimeMillis() - from > 600)
                var e = look(eyes.read()); var moves = 0; var before = ""; var brought = false
                if (BuildConfig.TESTS) Log.i("Tandem", "    first read ${SystemClock.uptimeMillis() - from} ms, ${if (e == null) "not there" else "there"}")
                while (e == null) {
                    check()
                    val waited = SystemClock.uptimeMillis() - from
                    if (waited > 6000 || (moves >= 9 && waited > 1500)) throw Failed("nothing on this page says that")
                    Thread.sleep(30)
                    // A long calendar holds all its days already. Go straight to the one we need.
                    if (!brought && waited > 60 && name.length > 3 && eyes.bring(name)) { brought = true; moves = 9; touched(); Thread.sleep(60); e = look(eyes.read()); continue }
                    // Not here after a moment: it may be further down. Look there the way a person would.
                    val now = eyes.read()
                    if ((on !is On.Under || waited > 2500) && (waited > 900 || waited > 300 && now.els.size > 4 && SystemClock.uptimeMillis() - eyes.lastChange > 150) && moves < 9 && look(now) == null) {
                        if (moves == 0 && name.isNotEmpty() && eyes.bring(name)) moves = 9
                        else if (now.els.any { it.scrollable }) {
                            // The same things as before the last scroll: this is the end of the list.
                            val here = now.els.joinToString { "${it.text}${it.cy}" }; moves = if (here == before) 9 else moves + 1; before = here
                            touched(); hands.scroll(Dir.DOWN, now, null) }
                        else moves = 9
                        if (last > 0) eyes.settle(last, quiet = 60, atMost = 450)
                    }
                    e = look(eyes.read())
                }
                if (name.trim().length == 1 && onPad) return Found(e!!.cx, e.cy, e)
                // A page that is still sliding in shows its buttons in the wrong place. Press only what has stopped moving.
                for (i in 1..12) {
                    Thread.sleep(25); check()
                    val again = look(eyes.read()) ?: continue
                    val still = again.cx == e!!.cx && again.cy == e.cy
                    e = again
                    if (still) break
                }
                if (BuildConfig.TESTS) Log.i("Tandem", "    found after ${SystemClock.uptimeMillis() - from} ms")
                Found(e!!.cx, e.cy, e)
            }
        } }

        private fun gate(e: El?) {
            val kind = Risk.of(e) ?: return
            if (Risk.alreadyApproved(kind, words)) return
            need(confirm(kind.question, check), "the person said no, leave it and finish")
        }
    }

    /** Reading every app's name takes about a second, so it happens once, before anybody asks. */
    @Volatile private var apps = emptyList<Pair<String, ComponentName>>()
    private fun launcher() = Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER)
    fun learnApps() {
        val pm = s.packageManager
        apps = pm.queryIntentActivities(launcher(), 0).map { Screen.norm(it.loadLabel(pm).toString()) to ComponentName(it.activityInfo.packageName, it.activityInfo.name) }
    }

    fun appNames() = apps.map { it.first }
    fun knows(app: String) = app.length > 1 && Apps.find(app, apps.map { it.first }) >= 0

    private fun browse(url: String) {
        val link = Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        // Straight to Chrome: with a second app that handles links, Android would stop and ask which one.
        try { s.startActivity(Intent(link).setPackage("com.android.chrome")) } catch (_: android.content.ActivityNotFoundException) { s.startActivity(link) }
    }

    private fun open(name: String) {
        if (apps.isEmpty()) learnApps()
        val hit = apps.getOrNull(Apps.find(name, apps.map { it.first })) ?: throw Failed("no app called $name")
        watch.action()
        s.startActivity(launcher().setComponent(hit.second)
            // Apps come back where they were left. For Settings that is some random page, so it always starts from the top.
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or if (hit.second.packageName == "com.android.settings") Intent.FLAG_ACTIVITY_CLEAR_TASK else Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED))
    }

    private fun speak(t: String) { if (t.isNotBlank()) lastSaid = t; if (config.speak && t.isNotBlank()) say(t) }

    private fun message(role: String, img: String?, text: String, mark: Boolean): JSONObject {
        val block = JSONObject().put("type", "text").put("text", text)
        val content = JSONArray()
        if (img != null) content.put(JSONObject().put("type", "image").put("source",
            JSONObject().put("type", "base64").put("media_type", "image/jpeg").put("data", img)))
        if (mark) block.put("cache_control", JSONObject().put("type", "ephemeral"))
        content.put(block)
        return JSONObject().put("role", role).put("content", content)
    }

    private fun push(role: String, img: String?, text: String) {
        val m = message(role, img, text, role == "user")
        if (role == "user") { marked?.remove("cache_control"); marked = m.getJSONArray("content").run { getJSONObject(length() - 1) } }
        talk.put(m)
    }

    private fun human(a: Act) = when (a) {
        is Act.Tap -> (a.on as? On.Label)?.let { (if (it.pick) "Choosing " else "Tapping ") + it.text } ?: (a.on as? On.Under)?.let { "Choosing in ${it.heading}" } ?: "Tapping"
        is Act.Type -> "Typing"
        Act.Enter -> "Enter"
        is Act.Scroll -> "Scrolling"
        is Act.Swipe -> "Swiping ${a.dir.name.lowercase()}"
        is Act.Draw -> "Drawing"
        is Act.Open -> "Opening ${a.app}"
        is Act.Url -> "Opening the page"
        is Act.Global -> a.what.lowercase().replaceFirstChar { it.uppercase() }
        is Act.Show -> a.text
        is Act.Say -> a.text
        is Act.Done -> a.text.ifEmpty { "Done" }
        is Act.Phone -> a.what.lowercase().replaceFirstChar { it.uppercase() } + " " + a.arg.take(30)
        is Act.Find -> "Finding ${a.words}"
        else -> "Looking"
    }

    private companion object {
        const val MAX_STEPS = 30
        const val REMIND = "Action lines only. Start with the action, no thoughts."
        val OPENS = setOf("MAIL", "MAPS", "YOUTUBE")
        /** Doesn't get in the way of a running task. */
        val ASIDE = setOf("VOLUME", "BRIGHTNESS", "MUTE", "UNMUTE", "VIBRATE", "FLASHLIGHT", "SCREENSHOT", "PLAY", "PAUSE", "NEXTTRACK", "PREVTRACK")
    }
}
