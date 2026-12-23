package app.tandem.android.core

sealed interface Heard {
    /** Handled on the phone, without asking Claude. */
    data class Quick(val act: Act, val words: String) : Heard
    data class GameMode(val on: Boolean) : Heard
    data object Stop : Heard
    data class Answer(val yes: Boolean) : Heard
    /** Probably finished. Time to think ahead, but not to act yet. */
    data class Maybe(val words: String) : Heard
    /** "Open Google Flights and...": they are still talking, but this part is clear already and does no harm. */
    data class Early(val act: Act) : Heard
    /** Word for word the text of a message. */
    data class Dictated(val text: String) : Heard
    /** Start learning the four game words in the speaker's voice. */
    data object Teach : Heard
    /** A full sentence for Claude. */
    data class Task(val words: String) : Heard
}

/**
 * Decides when somebody has finished saying something, from the half-finished text the recognizer keeps sending.
 * All times are passed in, so this can be tested without a phone.
 */
class Ears(private val sentencePause: Long = 550, private val quickPause: Long = 200, private val settle: Long = 300) {
    var gameMode = false
    var waitingForAnswer = false
    /** The next sentence is the text of a message. */
    var dictating = false
    var knowsApp: (String) -> Boolean = { false }
    private var maybe = ""
    private var early: Act? = null
    /** The four game words are recognized by [Words] first. The text is only the backup for the ones it missed. */
    var ownWords = false
    private val byEar = ArrayList<Pair<Dir, Long>>()
    private val byText = ArrayList<Pair<Dir, Long>>()

    /** [Words] heard a move. False if the text already brought the same one. */
    fun ownMove(d: Dir, now: Long) = fresh(d, now, byText, byEar, trust = true)

    /**
     * Two listeners hear the same word, so each move arrives twice. The first one counts. When the text disagrees with the quick ear,
     * the text is right, and its move is made as well.
     */
    private fun fresh(d: Dir, now: Long, other: ArrayList<Pair<Dir, Long>>, mine: ArrayList<Pair<Dir, Long>>, trust: Boolean): Boolean {
        other.removeAll { now - it.second > TWIN }; mine.removeAll { now - it.second > TWIN }
        val twin = other.firstOrNull { it.first == d } ?: other.firstOrNull()
        if (twin == null) { mine += d to now; return true }
        other.remove(twin)
        return !trust && twin.first != d
    }
    private var words = emptyList<String>()
    private var used = 0
    private var changedAt = 0L
    /** When the speaker went quiet: the start of the stopwatch. */
    var lastWordAt = 0L; private set
    private var withdrawn = false
    private var task = ""
    private var taskAt = 0L
    /** The last thing said, a short command included: they may go on with it after a pause. */
    private var said = ""
    private var saidAt = 0L
    private var spokeSince = true
    /** After "stop" or "yes", the rest of that breath ("stop it", "yes please") is not a new command. */
    private var skip = false
    /** Something is being done right now, so "cancel" is about that. */
    var busy: () -> Boolean = { false }

    fun reset() { words = emptyList(); used = 0; withdrawn = false }
    /** The start of a sentence that broke off ("I want to see something about..."). It waits here for the rest. */
    private var held = ""
    val tail: String get() = (if (held.isEmpty()) words.drop(used) else listOf(held) + words.drop(used)).joinToString(" ")
    private fun brokenOff(t: String) = Screen.norm(t).substringAfterLast(' ') in HARD_ENDS

    /**
     * New text for the phrase being spoken, drafts included. The recognizer starts over with an empty text after every pause,
     * and [phraseOver] marks the last version of a phrase.
     */
    fun hear(text: String, now: Long, phraseOver: Boolean = false): List<Heard> {
        val w = text.trim().split(Regex("\\s+")).filter { it.isNotEmpty() }
        // A draft is sometimes taken back: for a moment in the middle of a sentence, or for good. The words were still said, so keep
        // them. If nothing better comes, [poll] uses them when the speaker is quiet.
        if (w.isEmpty() && words.size > used && !gameMode) {
            if (phraseOver) { val out = commit(now); reset(); return out }
            withdrawn = true; return emptyList()
        }
        withdrawn = false
        if (w != words) {
            val done = words.take(used).map(Screen::norm)
            // Words we already acted on may come back spelled differently ("2048" for "twenty forty eight"). That is not a new command.
            if (used > 0 && w.isNotEmpty() && w.take(used).map(Screen::norm) != done && !gameMode) used = w.size
            words = w
            // "at 7" that turns into "at 7 :00" is the same sentence, written more neatly.
            while (used in 1 until w.size && w[used].startsWith(":")) used++
            if (skip) { while (used < w.size && Screen.norm(w[used]) in REST) used++; if (used < w.size) { skip = false; if (used > 0 && Screen.norm(w[used - 1])  in STOP) used-- } }
            if (w.size > used) { changedAt = now; lastWordAt = now }
        }
        // The recognizer closes a phrase after a second. Somebody who stops at "about" is still thinking.
        if (phraseOver && !dictating && !gameMode && !waitingForAnswer && words.size > used && brokenOff(tail)) { held = tail; reset(); return emptyList() }
        val soon = if (gameMode || dictating || waitingForAnswer || used > 0 || busy()) null else Commands.opening(tail, knowsApp)?.takeIf { it != early }
        val out = now(phraseOver, now)
        if (phraseOver && !dictating) reset()
        if (soon != null && out.isEmpty()) { early = soon; return listOf(Heard.Early(soon)) }
        if (out.isNotEmpty()) early = null
        return out
    }

    /**
     * Called every few milliseconds while listening. [silentFor] comes from the microphone itself. The text arrives late and in bursts,
     * so a gap between two words on the screen doesn't mean that the speaker has finished.
     */
    fun poll(now: Long, silentFor: Long = now - changedAt): List<Heard> {
        if (now - silentFor > taskAt) spokeSince = true
        if (skip && silentFor > SKIP) skip = false
        val t = tail
        if (t.isEmpty()) return emptyList()
        val quiet = now - changedAt
        if (dictating) {
            if (silentFor < DICTATION || quiet < settle) return emptyList()
            used = words.size; lastWordAt = minOf(changedAt, now - silentFor)
            if (withdrawn) reset()
            return listOf(if (Screen.norm(t) in STOP + QUIT) Heard.Stop else Heard.Dictated(t))
        }
        val q = if (gameMode) null else quick(t)
        val pause = if ((q == null || free) && unfinished(t)) (if (brokenOff(t)) 2500L else UNFINISHED) else if (q == null || free) sentencePause else if (longer) 420L else quickPause
        val done = silentFor >= pause && quiet >= if (q != null && !longer) quickPause else if (q != null) 250 else if (silentFor > 700) 180 else settle
        if (!done && q == null && !gameMode && !waitingForAnswer && silentFor >= 220 && quiet >= (if (silentFor > 400) 30 else 80) && maybe != t && used == 0 && words.size >= 2 && !brokenOff(t)) {
            maybe = t; return listOf(Heard.Maybe(t))
        }
        // In a noisy room it is never silent.
        if (!done && quiet < maxOf(NOISY, pause + 300)) return emptyList()
        lastWordAt = minOf(changedAt, now - silentFor)
        maybe = ""; early = null
        val out = if (q != null) { used = words.size; held = ""; said = t; saidAt = now; if (longer) { task = t; taskAt = now; spokeSince = false } else task = ""; listOf(q) } else commit(now)
        if (withdrawn) reset()
        return out
    }

    private fun now(final: Boolean, now: Long): List<Heard> {
        val out = ArrayList<Heard>()
        if (gameMode) {
            for (i in used until words.size) {
                val d = move(words[i]) ?: continue
                used = i + 1
                if (!ownWords || fresh(d, now, byEar, byText, trust = false)) out += Heard.Quick(Act.Swipe(d), words[i])
            }
        }
        val t = Screen.norm(words.drop(used).joinToString(" "))
        // "stop" works at once while something runs. Otherwise it may be the start of "stop recording", so wait for the pause.
        if (t in STOP && busy()) { used = words.size; held = ""; skip = true; out += Heard.Stop; return out }
        if (waitingForAnswer) answer(t)?.let { used = words.size; skip = true; out += Heard.Answer(it); return out }
        if (final && t.isNotEmpty() && !dictating) out += commit(now)
        return out
    }

    private fun commit(now: Long): List<Heard> {
        val t = tail
        used = words.size; held = ""
        if (t.isEmpty()) return emptyList()
        if (gameMode) {
            // In a game, stray words are noise unless they are about leaving the game.
            return if (Screen.norm(t) in GAME_OFF) { gameMode = false; listOf(Heard.GameMode(false)) } else emptyList()
        }
        quick(t)?.let { return listOf(it) }
        // Nobody has spoken since the last command, so these are its last words arriving late. Send the whole sentence again.
        // The same if they only stopped to think: "What's the weather like... in Lisbon".
        val goesOn = said.isNotEmpty() && now - saidAt < THINKING && (unfinished(said) || Screen.norm(t).substringBefore(' ') in GOES_ON)
        // "What's the weather" was enough to act on, and "like" came in late.
        if (said.isNotEmpty() && now - saidAt < LATE && Screen.norm(t) in LEFTOVERS) { said = "$said $t"; return emptyList() }
        val all = if (goesOn) "$said $t" else if (task.isNotEmpty() && !spokeSince && now - taskAt < LATE) "$task $t" else t
        said = all; saidAt = now
        task = all; taskAt = now; spokeSince = false
        // "Flashlight", and the "on" came late: together they are a fixed command too.
        return listOf((if (all != t) quick(all) else null) ?: Heard.Task(all))
    }

    private var longer = false
    private var free = false
    private var last: Pair<String, Heard?>? = null
    private fun quick(t: String): Heard? {
        last?.let { if (it.first == t && it.second is Heard.Quick) return it.second }
        longer = false; free = false
        return known(t).also { last = t to it }
    }

    /** "Open Chrome and..." : somebody who stops there is still thinking. */
    private fun unfinished(t: String) = Screen.norm(t).substringAfterLast(' ') in OPEN_ENDS

    private fun known(t: String): Heard? {
        val n = Screen.norm(t).removePrefix("ok ").removePrefix("okay ").removeSuffix(" please")
        if (n in STOP || n in QUIT && busy()) return Heard.Stop
        if (n in TEACH) return Heard.Teach
        if (n in GAME_ON) { gameMode = true; return Heard.GameMode(true) }
        val act = when (n) {
            "back", "go back" -> Act.Global("BACK")
            "home", "go home", "home screen" -> Act.Global("HOME")
            "recent apps", "show recent apps" -> Act.Global("RECENTS")
            "scroll down", "down", "keep scrolling", "more" -> Act.Scroll(Dir.DOWN)
            "scroll up", "up" -> Act.Scroll(Dir.UP)
            "left", "swipe left", "next page" -> Act.Swipe(Dir.LEFT)
            "right", "swipe right", "previous page" -> Act.Swipe(Dir.RIGHT)
            else -> null
        }
        if (act != null) return Heard.Quick(act, t)
        val hit = Commands.parse(t, knowsApp) ?: return null
        longer = hit.open; free = hit.free
        return Heard.Quick(hit.act, t)
    }

    private fun move(w: String): Dir? = when (Screen.norm(w)) {
        "left", "lift" -> Dir.LEFT
        "right", "write", "rite" -> Dir.RIGHT
        "up", "app", "jump" -> Dir.UP
        "down", "town", "duck", "roll", "slide" -> Dir.DOWN
        else -> null
    }

    private fun answer(t: String): Boolean? = when (t) {
        "yes", "yeah", "yep", "yes please", "go", "go ahead", "send", "send it", "do it", "sure", "ok", "okay" -> true
        "no", "nope", "don t", "cancel", "no thanks" -> false
        else -> null
    }

    private companion object {
        val REST = setOf("it", "that", "please", "thanks", "now", "ahead", "send", "stop", "yes", "no")
        const val NOISY = 1500L; const val LATE = 2500L; const val SKIP = 900L
        const val DICTATION = 1100L; const val UNFINISHED = 1500L
        val OPEN_ENDS = "and or but the a an to of in on at for with from my your then so because that is are um uh like maybe saying called about into if i it s".split(' ').toSet() - setOf("it", "s", "that", "on", "in", "is", "are")
        val LEFTOVERS = setOf("like", "please", "now", "today", "again", "for me", "thanks", "phone")
        const val THINKING = 5000L
        /** Nobody ends a sentence with these. */
        val HARD_ENDS = "and or but the a an to of at for with from my your because um uh about into if i".split(" ").toSet()
        /** Nobody starts a new request with these. */
        val GOES_ON = "in at for from with about near by of to on this next during around under without".split(" ").toSet()
        val STOP = setOf("stop", "stop it", "stop stop")
        val QUIT = setOf("cancel", "cancel it", "cancel that", "never mind", "nevermind", "forget it")
        /** The quick ear and the text are never further apart than this. */
        const val TWIN = 1200L
        val TEACH = setOf("learn my voice", "learn my words", "teach game words")
        val GAME_ON = setOf("game mode", "start game mode", "game mode on")
        val GAME_OFF = setOf("game over", "exit", "exit game mode", "game mode off", "stop game mode", "leave game mode", "done")
    }
}
