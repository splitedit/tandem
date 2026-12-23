package app.tandem.android

import app.tandem.android.core.*
import org.junit.Assert.*
import org.junit.Test

class CoreTest {
    private fun btn(id: Int, text: String, y: Int, x: Int = 500, vid: String = "", role: String = "button", click: Boolean = true) =
        El(id, role, text, vid, x - 50, y - 40, x + 50, y + 40, clickable = click)

    @Test fun parsesEveryAction() {
        assertEquals(Act.Tap(On.Id(12)), Protocol.parse("TAP 12"))
        assertEquals(Act.Tap(On.Label("New chat")), Protocol.parse("TAP \"New chat\""))
        assertEquals(Act.Tap(On.Point(300, 812)), Protocol.parse(" TAP 300,812 "))
        assertEquals(Act.Type(On.Id(4), "hi | there\nbye"), Protocol.parse("TYPE 4 | hi | there\\nbye"))
        assertEquals(Act.Type(null, "pizza dough"), Protocol.parse("TYPE pizza dough"))
        assertEquals(Act.Type(null, "pizza"), Protocol.parse("TYPE | pizza"))
        assertEquals(Act.Scroll(Dir.DOWN, 7), Protocol.parse("SCROLL down in 7"))
        assertEquals(Act.Draw(listOf(1 to 2, 3 to 4, 5 to 6)), Protocol.parse("DRAW 1,2 3,4 5,6"))
        assertEquals(Act.Show(On.Id(3), "It is here"), Protocol.parse("SHOW 3 | It is here"))
        assertEquals(Act.Done(""), Protocol.parse("DONE"))
    }

    @Test fun refusesJunk() {
        for (s in listOf("", "Sure, I'll do that.", "TAP", "TAP the button", "URL file:///sdcard/x", "URL intent://a", "SWIPE sideways", "DRAW 1,2", "TYPE banana | x"))
            assertNull(s, Protocol.parse(s))
    }

    @Test fun firstLineLeavesBeforeTheRestArrives() {
        val got = ArrayList<String>()
        val b = LineBuffer { got += it }
        b.add("TA"); b.add("P 3\nTY"); assertEquals(listOf("TAP 3"), got)
        b.add("PE | a\n\nDONE ok"); b.end()
        assertEquals(listOf("TAP 3", "TYPE | a", "", "DONE ok"), got)
    }

    @Test fun findsTheSameButtonAfterTheScreenMoved() {
        val old = btn(3, "Reply", 900)
        val now = Screen("a", 1080, 2340, listOf(btn(3, "Delete", 900), btn(4, "Reply", 1100), btn(5, "Reply", 2000)))
        assertEquals(4, now.resolve(old)!!.id)
        assertNull(Screen("a", 1080, 2340, listOf(btn(3, "Delete", 900))).resolve(old))
    }

    @Test fun labelPrefersButtonsAndExactText() {
        val s = Screen("a", 1080, 2340, listOf(btn(1, "Send feedback", 100), btn(2, "Send", 200, click = false, role = "text"), btn(3, "Send", 300)))
        assertEquals(3, s.byLabel("send")!!.id)
        assertNull(s.byLabel("end"))
    }

    @Test fun imageFitsTheLimitsAndCoordinatesComeBack() {
        val s = Screen("a", 1080, 2340, emptyList())
        val (w, h) = s.img
        assertTrue(Math.ceil(w / 28.0) * Math.ceil(h / 28.0) <= 1100 && h <= 1344)
        val (x, y) = s.toReal(w / 2, h / 2)
        assertTrue(Math.abs(x - 540) <= 3 && Math.abs(y - 1170) <= 3)
        assertEquals(1078 to 2338, s.toReal(9999, 9999))
    }

    @Test fun passwordsNeverLeaveThePhone() {
        val s = Screen("a", 1080, 2340, listOf(El(1, "field", "hunter2", "pw", 0, 0, 10, 10, editable = true, password = true)))
        assertFalse(s.describe().contains("hunter2"))
        assertNull(s.byLabel("hunter2"))
    }

    @Test fun riskyButtonsAreCaught() {
        assertEquals(Risk.Kind.SEND, Risk.of(btn(1, "Send", 1)))
        assertEquals(Risk.Kind.PAY, Risk.of(btn(1, "Buy now", 1)))
        assertEquals(Risk.Kind.DELETE, Risk.of(btn(1, "Uninstall", 1)))
        assertEquals(Risk.Kind.SHARE, Risk.of(btn(1, "Share contacts", 1)))
        assertEquals(Risk.Kind.SEND, Risk.of(btn(1, "", 1, vid = "btn_send")))
        assertNull(Risk.of(btn(1, "Search", 1)))
        assertNull(Risk.of(btn(1, "Send help, my cat learned to open doors", 1)))
        assertTrue(Risk.alreadyApproved(Risk.Kind.SEND, "Okay, send it."))
        assertFalse(Risk.alreadyApproved(Risk.Kind.SEND, "Write hello and send it to Anna"))
        assertFalse(Risk.alreadyApproved(Risk.Kind.PAY, "send it"))
    }

    @Test fun gameWordsFireOneByOneAndOnlyOnce() {
        val e = Ears(); e.gameMode = true
        assertEquals(listOf(Heard.Quick(Act.Swipe(Dir.LEFT), "left")), e.hear("left", 0))
        assertEquals(emptyList<Heard>(), e.hear("left", 50))
        assertEquals(2, e.hear("left town app", 300).size)
        assertEquals(emptyList<Heard>(), e.hear("left down up", 900, true))
        e.reset()
        assertEquals(1, e.hear("down", 1000).size)
    }

    @Test fun aSentenceWaitsForThePause() {
        val e = Ears()
        assertEquals(emptyList<Heard>(), e.hear("open Chrome", 0))
        assertEquals(emptyList<Heard>(), e.poll(400).acts())
        e.hear("open Chrome and find pizza", 450)
        assertEquals(emptyList<Heard>(), e.poll(900).acts())
        assertEquals(listOf(Heard.Task("open Chrome and find pizza")), e.poll(1001))
        assertEquals(emptyList<Heard>(), e.poll(3000))
    }

    @Test fun quickCommandsAreQuickButNotHasty() {
        val e = Ears()
        e.hear("scroll down", 0)
        assertEquals(emptyList<Heard>(), e.poll(100))
        e.hear("scroll down to the reviews", 150)
        assertEquals(emptyList<Heard>(), e.poll(400).acts())
        assertEquals(listOf(Heard.Task("scroll down to the reviews")), e.poll(701))
        e.reset()
        e.hear("go back", 1000)
        assertEquals(listOf(Heard.Quick(Act.Global("BACK"), "go back")), e.poll(1200))
    }

    @Test fun stopIsImmediateAndYesOnlyCountsWhenAsked() {
        assertEquals(listOf(Heard.Stop), Ears().apply { busy = { true } }.hear("stop", 0))
        val e = Ears()
        assertEquals(emptyList<Heard>(), e.hear("yes", 10))
        e.reset(); e.waitingForAnswer = true
        assertEquals(listOf(Heard.Answer(true)), e.hear("yes", 20))
    }

    @Test fun gameModeTurnsOnAndOff() {
        val e = Ears()
        e.hear("game mode", 0)
        assertEquals(listOf(Heard.GameMode(true)), e.poll(250)); assertTrue(e.gameMode)
        e.reset(); e.hear("game over", 1000)
        assertEquals(listOf(Heard.GameMode(false)), e.poll(1600)); assertFalse(e.gameMode)
    }

    /** The real sequence from the A55: draft, then the confirmed text, then a fresh start after each pause. */
    @Test fun movesFromTheRealRecognizerFireOnceEach() {
        val e = Ears(); e.gameMode = true
        val got = ArrayList<Pair<Long, Act>>()
        fun h(t: Long, s: String, over: Boolean = false) = e.hear(s, t, over).forEach { got += t to (it as Heard.Quick).act }
        h(1804, "left"); h(2047, "left", true); h(2768, " down"); h(3382, " down", true)
        h(3893, " left"); h(4532, " left"); h(4659, " left", true); h(5165, " up"); h(5749, " up", true)
        assertEquals(listOf(1804L to Act.Swipe(Dir.LEFT), 2768L to Act.Swipe(Dir.DOWN), 3893L to Act.Swipe(Dir.LEFT), 5165L to Act.Swipe(Dir.UP)), got)
    }

    @Test fun strayWordsDontBlockTheGame() {
        val e = Ears(); e.gameMode = true
        assertEquals(1, e.hear("uh left", 0).size)
        assertEquals(1, e.hear("uh left no down", 100).size)
    }

    @Test fun aRewrittenPhraseIsNotANewCommand() {
        val e = Ears()
        e.hear("open twenty forty eight", 0)
        assertEquals(1, e.poll(600).size)
        assertEquals(emptyList<Heard>(), e.hear("open 2048", 800, true))
        e.hear("open Chrome", 2000); assertEquals(1, e.poll(2600).size)
        e.hear("open Chrome and find pizza", 2900)
        assertEquals(listOf(Heard.Task("and find pizza")), e.poll(3500))
    }

    @Test fun aFieldIsFoundByItsHintEvenWhenFilled() {
        val f = El(1, "field", "see you at 7", "", 0, 0, 100, 50, editable = true, hint = "Message")
        val sc = Screen("x", 1080, 2340, listOf(El(2, "text", "Message", "", 0, 60, 100, 90), f))
        assertEquals(f, sc.byLabel("Message"))
        assertEquals(f.copy(text = "see you at 8"), Screen("x", 1080, 2340, listOf(f.copy(text = "see you at 8"))).resolve(f))
    }

    @Test fun questionsAndLooseLabels() {
        assertTrue(Protocol.wantsAnswer("open the first one and tell me how much flour I need"))
        assertFalse(Protocol.wantsAnswer("set a timer for ten minutes"))
        assertFalse(Protocol.wantsAnswer("show me the photos"))
        assertEquals(Act.Show(On.Label("Font size"), ""), Protocol.parse("SHOW \"Font size\" in the settings"))
    }

    @Test fun scrollAndFind() {
        assertEquals(Act.Scroll(Dir.DOWN, null, 3), Protocol.parse("SCROLL down 3"))
        assertEquals(Act.Scroll(Dir.DOWN, 7), Protocol.parse("SCROLL down in 7"))
        assertEquals(Act.Find("flour"), Protocol.parse("FIND flour"))
    }

    /** Learns from one recording and must understand another one. The recordings aren't in the repository. */
    @Test fun knowsTheFourWordsInAnotherRecording() {
        val dir = java.io.File("../../voice_commands"); org.junit.Assume.assumeTrue(java.io.File(dir, "t_b.times").exists())
        fun times(n: String) = java.io.File(dir, "$n.times").readLines().map { it.split(" ") }.map { Triple(it[0].toDouble(), it[1].toDouble(), it[2]) }
        for ((learn, test) in listOf("t_moves2" to "t_b", "t_b" to "t_moves2")) {
            var at = 0.0; val heard = ArrayList<Pair<Double, String>>(); val count = HashMap<String, Int>()
            val w = Words({ heard += at to it }, { d, _ -> count[d] = (count[d] ?: 0) + 1 })
            fun play(n: String, each: () -> Unit) { val b = java.io.File(dir, "$n.pcm").readBytes(); at = 0.0; for (k in 0..b.size - 640 step 640) { at = k / 32000.0 + .02; each(); w.feed(b.copyOfRange(k, k + 640)) } }
            val lt = times(learn)
            play(learn) { val d = lt.firstOrNull { at > it.first && at < it.second + .25 }?.third; w.teaching = d?.takeIf { (count[it] ?: 0) < 3 } }
            w.teaching = null; w.on = true; 
            play(test) {}
            val right = times(test).count { (a, b, d) -> heard.any { it.second == d && it.first > a && it.first < b + .25 } }
            val lag = times(test).mapNotNull { (_, b, d) -> heard.firstOrNull { it.second == d && it.first > b - .4 && it.first < b + .25 }?.let { it.first - b } }.sorted()
            println("WORDS learned $learn, heard $test: $right of 24, total heard ${heard.size}, ms after the end of the word file ${(lag[lag.size / 2] * 1000).toInt()}")
            assertTrue("$right", right >= 22); assertTrue(heard.size <= 26)
        }
    }

    @Test fun lateTextDoesNotCutASentence() {
        val e = Ears()
        e.hear("use the calculator to", 1000)
        assertEquals(emptyList<Heard>(), e.poll(1700, silentFor = 0)) // still speaking, the text is just late
        e.hear("use the calculator to work out 15%", 2000)
        assertEquals(listOf(Heard.Task("use the calculator to work out 15%")), e.poll(2400, silentFor = 600))
        // The last words arrive after we had given up waiting, and nobody has spoken since.
        e.hear("use the calculator to work out 15% of 84", 2900)
        assertEquals(listOf(Heard.Task("use the calculator to work out 15% of 84")), e.poll(3300, silentFor = 1500))
        // This is somebody speaking again: a new command.
        e.hear("use the calculator to work out 15% of 84 now close it", 4600)
        assertEquals(listOf(Heard.Task("now close it")), e.poll(5000, silentFor = 560))
    }

    @Test fun cancelIsOnlyAStopWhileSomethingRuns() {
        val e = Ears()
        e.hear("cancel", 0); e.hear("cancel it", 200)
        assertEquals(listOf(Heard.Task("cancel it")), e.poll(900, silentFor = 700))
        e.reset(); e.busy = { true }
        e.hear("cancel it", 3000)
        assertEquals(listOf(Heard.Stop), e.poll(3400, silentFor = 400))
        e.reset()
        assertEquals(listOf(Heard.Stop), e.hear("stop", 5000))
        e.hear("stop it", 5200); assertEquals(emptyList<Heard>(), e.poll(6000, silentFor = 800))
    }

    @Test fun stopRecordingIsNotJustStop() {
        val e = Ears()
        assertEquals(emptyList<Heard>(), e.hear("stop", 0)); e.hear("stop recording", 250)
        assertEquals(listOf(Heard.Task("stop recording")), e.poll(1000, silentFor = 700))
        e.reset(); e.hear("stop", 5000); assertEquals(listOf(Heard.Stop), e.poll(5300, silentFor = 300))
        e.reset(); e.busy = { true }
        assertEquals(listOf(Heard.Stop), e.hear("stop", 9000)); e.hear("stop recording", 9250)
        assertEquals(listOf(Heard.Task("stop recording")), e.poll(10000, silentFor = 700))
    }

    @Test fun aWithdrawnDraftWasStillSaid() {
        val e = Ears()
        e.hear("game", 0); e.hear("game mode", 100)
        assertEquals(emptyList<Heard>(), e.hear("", 250))
        assertEquals(listOf(Heard.GameMode(true)), e.poll(400, silentFor = 300)); assertTrue(e.gameMode)
        val g = Ears(); g.hear("open the camera and", 0); g.hear("", 100); assertEquals(emptyList<Heard>(), g.poll(150, silentFor = 0))
        g.hear("open the camera and take a photo", 200)
        assertEquals(listOf(Heard.Task("open the camera and take a photo")), g.poll(900, silentFor = 700))
        val h = Ears(); h.hear("go back", 0); h.hear("", 100); assertEquals(1, h.poll(400, silentFor = 300).size)
        h.hear("scroll down", 2000); assertEquals(1, h.poll(2400, silentFor = 300).size)
        val f = Ears(); f.hear("go back", 0); assertEquals(1, f.poll(300).size); assertEquals(emptyList<Heard>(), f.hear("", 500))
    }

    /** Without the moments where it only thinks ahead. */
    private fun List<Heard>.acts() = filter { it !is Heard.Maybe }
    private fun cmd(t: String) = Commands.parse(t) { Apps.find(it, APPS) >= 0 }?.act
    private val APPS = listOf("chrome", "settings", "youtube", "yt music", "gmail", "camera", "clock", "calculator", "samsung notes", "telegram", "whatsapp", "messenger", "messages", "google maps", "maps", "calendar", "gallery", "phone")
    private val wrong = ArrayList<String>()
    private fun phone(what: String, arg: String, vararg said: String) = said.forEach { if (cmd(it) != Act.Phone(what, arg)) wrong += "$it -> ${cmd(it)}" }

    @Test fun fixedCommands() {
        phone("INBOX", "", "Check the notification", "check my notifications", "Any new messages?", "do I have any new messages")
        phone("WHO", "", "Who is the message from?", "who is it from", "Who's this from", "who texted me", "Who wrote me?")
        phone("READ", "", "Read the message", "read it", "Please read it to me", "read my messages", "what does it say")
        phone("UNLOCK", "", "Unlock the phone", "unlock my phone"); phone("LOCK", "", "Lock the phone", "turn the screen off")
        phone("REPLY", "", "Let's reply to the message", "reply", "Reply to this message", "Answer her", "I want to reply")
        phone("REPLY", "I'll be there at seven", "Reply saying I'll be there at seven", "reply to him that I'll be there at seven.")
        phone("MUTE", "", "Mute the phone", "mute", "silent mode", "Turn the sound off"); phone("UNMUTE", "", "unmute the phone", "turn the sound back on")
        phone("MAILBOX", "", "Check my email", "check my Gmail", "open my inbox", "any new emails")
        phone("MAIL", "", "Write an email", "compose a new email")
        phone("VOLUME", "up", "Volume up", "turn it up", "louder", "turn the volume up a bit"); phone("VOLUME", "down", "volume down", "quieter", "turn down the volume")
        phone("VOLUME", "40", "set the volume to 40 percent", "volume 40")
        phone("FLASHLIGHT", "on", "Flashlight on", "turn on the flashlight", "turn the torch on"); phone("FLASHLIGHT", "off", "flashlight off", "switch off the light")
        phone("SCREENSHOT", "", "Take a screenshot", "Can you take a screenshot please", "make a screenshot of this page", "screenshot")
        phone("TIMER", "600", "set a timer for 10 minutes", "Set a 10 minute timer", "timer for ten minutes")
        phone("ALARM", "07:30", "set an alarm for 7:30", "wake me up at 7:30 am"); phone("ALARM", "19:00", "set an alarm for 7 pm")
        phone("YOUTUBE", "lofi music", "find lofi music on YouTube"); phone("MAPS", "the airport", "take me to the airport", "navigate to the airport")
        phone("REMEMBER", "", "remember this", "Remember how you did that"); phone("REMEMBER", "my bank is the blue app", "Remember that my bank is the blue app", "remember: my bank is the blue app")
        phone("MISSING", "Spotify", "open Spotify")
        if (cmd("unlock the") != null) wrong += "unlock the"
        if (cmd("remember to buy milk tomorrow") != null) wrong += "milk"
        assertEquals("", wrong.joinToString("\n"))
    }
    @Test fun opensAppsByTheNamesPeopleUse() {
        mapOf("Open Chrome" to "chrome", "open the calculator" to "calculator", "open what's up" to "whatsapp", "Open YouTube Music" to "yt music", "open the browser" to "chrome", "launch Telegram" to "telegram",
            "open notes" to "samsung notes", "go to settings" to "settings", "open Google Maps" to "google maps", "open the door" to null, "close it" to null, "open Samsung Notes" to "samsung notes", "open Samsung calendar" to "calendar")
            .forEach { (said, app) -> val a = cmd(said); val got = (a as? Act.Open)?.let { APPS[Apps.find(it.app, APPS)] }; if (got != app) wrong += "$said -> $a" }
        assertEquals("", wrong.joinToString("\n"))
    }
    /** Anything that needs looking or thinking goes to Claude. */
    @Test fun richerSentencesAreNotFixedCommands() {
        listOf("open Chrome and find a pizza recipe", "write an email to Anna that I am late", "read the second paragraph", "turn on the light in the kitchen scene in SmartThings", "what is the best phone", "mute this video and go to the next one",
            "can you hear me", "take a screenshot and send it to Mark", "open the first result").forEach { if (cmd(it) != null) wrong += "$it -> ${cmd(it)}" }
        assertEquals("", wrong.joinToString("\n"))
    }
    @Test fun waitsLongerWhenTheSentenceIsNotFinished() {
        val e = Ears(); e.hear("Open Chrome and", 1000); assertEquals(emptyList<Heard>(), e.poll(1900, 900).filter { it !is Heard.Maybe })
        e.hear("Open Chrome and find a pizza recipe", 2100); assertEquals(listOf(Heard.Maybe("Open Chrome and find a pizza recipe")), e.poll(2400, 300)); assertEquals(emptyList<Heard>(), e.poll(2450, 350))
        assertEquals(listOf(Heard.Task("Open Chrome and find a pizza recipe")), e.poll(2700, 600))
    }
    @Test fun shortFixedCommandsStayFastAndOpenOnesWaitABit() {
        val e = Ears(); e.hear("Mute the phone", 1000); assertEquals(listOf(Heard.Quick(Act.Phone("MUTE"), "Mute the phone")), e.poll(1210, 210)); e.reset()
        e.knowsApp = { it == "chrome" }; e.hear("Open Chrome", 2000); assertEquals(emptyList<Heard>(), e.poll(2260, 260).filter { it !is Heard.Maybe }); assertEquals(listOf(Heard.Quick(Act.Open("chrome"), "Open Chrome")), e.poll(2430, 430))
    }
    @Test fun dictationIsTakenWordForWord() {
        val e = Ears(); e.dictating = true; e.hear("Yes mute the phone", 1000); assertEquals(emptyList<Heard>(), e.poll(1800, 800)); e.hear("Yes mute the phone, see you at 7", 2000)
        assertEquals(listOf(Heard.Dictated("Yes mute the phone, see you at 7")), e.poll(3200, 1200))
        e.reset(); e.hear("stop", 5000); assertEquals(listOf(Heard.Stop), e.poll(6200, 1200))
    }
    @Test fun notesFitSimilarRequestsOnly() {
        val how = Note("turn on dark mode", "OPEN Settings ;; TAP \"Display\" ;; TAP \"Dark\"", false, 1); val told = Note("my bank is the blue app", "my bank is the blue app", true); val all = listOf(how, told)
        assertEquals(how, Note.of(how.line())); assertEquals(listOf(how), Notes.fitting("please turn on the dark mode", all)); assertEquals(listOf(told), Notes.fitting("open my bank", all)); assertEquals(emptyList<Note>(), Notes.fitting("turn on the radio", all)); assertEquals(emptyList<Note>(), Notes.fitting("open Chrome and find a pizza recipe", all))
        assertEquals("OPEN Settings ;; TAP \"Display\" ;; TYPE | <text>", Notes.clean("OPEN Settings\nTAP 12\nTAP \"Display\"\nTYPE | my secret plan\nDONE ok"))
    }

    /** "at seven thirty" arrives as "at 7" first. */
    @Test fun numbersAreWaitedFor() {
        val e = Ears(); e.hear("Wake me up at 7", 1000); assertEquals(emptyList<Heard>(), e.poll(1450, 450).filter { it !is Heard.Maybe }); e.hear("Wake me up at 7:30", 1480)
        assertEquals(listOf(Heard.Quick(Act.Phone("ALARM", "07:30"), "Wake me up at 7:30")), e.poll(1800, 800))
    }

    @Test fun textFillsInForTheQuickEar() {
        val e = Ears().apply { gameMode = true; ownWords = true }
        fun List<Heard>.dirs() = mapNotNull { ((it as? Heard.Quick)?.act as? Act.Swipe)?.dir }
        // Heard by both: one move.
        assertTrue(e.ownMove(Dir.LEFT, 1000)); assertEquals(emptyList<Dir>(), e.hear("left", 1250).dirs())
        // Missed by the quick ear: the text makes the move.
        assertEquals(listOf(Dir.UP), e.hear("left up", 2300).dirs())
        // The text came first.
        assertFalse(e.ownMove(Dir.UP, 2350))
        // The same word twice in a row is two moves.
        assertTrue(e.ownMove(Dir.DOWN, 4000)); assertTrue(e.ownMove(Dir.DOWN, 4500)); assertEquals(emptyList<Dir>(), e.hear("left up down down", 4700).dirs())
        // The quick ear was wrong: the right move follows.
        assertTrue(e.ownMove(Dir.UP, 7000)); assertEquals(listOf(Dir.RIGHT), e.hear("left up down down right", 7250).dirs())
    }

    @Test fun brightnessAndNews() {
        fun c(t: String) = (Commands.parse(t) { false }?.act as? Act.Phone)?.let { "${it.what} ${it.arg}".trim() }
        for (t in listOf("brighter", "make the screen brighter", "Can you make the screen a bit brighter?", "turn up the brightness")) assertEquals(t, "BRIGHTNESS up", c(t))
        for (t in listOf("dim the screen", "make the screen darker")) assertEquals(t, "BRIGHTNESS down", c(t))
        assertEquals("BRIGHTNESS 40", c("set the brightness to 40 percent")); assertEquals("BRIGHTNESS 40", c("brightness 40%"))
        for (t in listOf("is there anything new for me", "Did anyone write to me?")) assertEquals(t, "INBOX", c(t))
        assertEquals(null, c("make the picture brighter"))
    }

    @Test fun pausesToThink() {
        fun talk(vararg parts: String): List<String> {
            val e = Ears().apply { knowsApp = { it.lowercase() in setOf("calculator", "settings") } }; var now = 1000L; val out = ArrayList<String>(); var all = ""
            for (p in parts) {
                all = "$all $p".trim(); e.hear(all, now)
                var silent = 0L
                while (silent < 1300) { now += 50; silent += 50; e.poll(now, silent).forEach { h -> (h as? Heard.Task)?.let { out += it.words }; (h as? Heard.Quick)?.let { out += "quick " + it.words } } }
            }
            var silent = 1300L
            while (silent < 3500) { now += 50; silent += 50; e.poll(now, silent).forEach { h -> (h as? Heard.Task)?.let { out += it.words }; (h as? Heard.Quick)?.let { out += "quick " + it.words } } }
            return out
        }
        assertEquals("what's the weather like in Lisbon this weekend", talk("what's the weather like", "in Lisbon this weekend").last())
        assertEquals(listOf("I want to see something about Saturn's rings"), talk("I want to see something about", "Saturn's rings"))
        assertEquals("quick no wait open the calculator", talk("open the settings", "no wait open the calculator").last())
        assertEquals(listOf("quick hey so I need to open the calculator"), talk("hey so I need to", "open the calculator"))
        // A new request stays a new one.
        assertEquals("who won the game yesterday", talk("how tall is the Eiffel Tower", "who won the game yesterday").last())
    }

    /** The recognizer closes a phrase after a second, whether the sentence is complete or not. */
    @Test fun brokenSentencesWait() {
        fun go(a: String, b: String): List<String> {
            val e = Ears().apply { knowsApp = { it == "calculator" } }; val out = ArrayList<String>()
            fun keep(l: List<Heard>) { for (h in l) { (h as? Heard.Task)?.let { out += it.words }; (h as? Heard.Quick)?.let { out += "quick " + it.words } } }
            keep(e.hear(a, 1000)); keep(e.hear(a, 2000, phraseOver = true)); keep(e.hear("", 2050)); for (t in 2050L..2400L step 50) keep(e.poll(t, t - 1000))
            if (b.isNotEmpty()) keep(e.hear(b, 2500)); for (t in 2500L..6000L step 50) keep(e.poll(t, if (b.isEmpty()) t - 1000 else t - 2500))
            return out
        }
        assertEquals(listOf("I want to see something about the weather"), go("I want to see something about", "the weather"))
        assertEquals(listOf("quick hey so I need to open the calculator"), go("hey so I need to", "open the calculator"))
        assertEquals(listOf("I want to see something about"), go("I want to see something about", ""))
        assertEquals(listOf("how tall the Eiffel Tower is"), go("how tall the Eiffel Tower is", ""))
    }
    @Test fun lateLeftovers() {
        val e = Ears(); val out = ArrayList<Heard>()
        e.hear("what's the weather", 1000); for (t in 1000L..1500L step 50) out += e.poll(t, t - 1000)
        e.hear("what's the weather like", 1550); for (t in 1550L..2600L step 50) out += e.poll(t, t - 1000)
        assertEquals(1, out.count { it !is Heard.Maybe })
    }

    @Test fun simpleThingsAtTheStartAreDoneAtOnce() {
        fun h(s: String) = Commands.head(s).map { "${it.what} ${it.arg}".trim() }
        assertEquals(listOf("ALARM 07:00", "VOLUME up"), h("Wake me up at 7:00, turn the volume up and show me Tokyo at night"))
        assertEquals(listOf("ALARM 07:00", "VOLUME up"), h("wake me up at 7 turn the volume up and show me Tokyo at night"))
        assertEquals(listOf("TIMER 600"), h("set a timer for 10 minutes and find me a pancake recipe"))
        assertEquals(listOf("FLASHLIGHT on"), h("turn on the flashlight and open the camera"))
        for (s in listOf("turn the volume up on the TV", "turn the volume up", "show me Tokyo at night", "open Google flights and fill out the form", "find out how to turn the volume up and tell me", "set a timer for ten minutes and a half"))
            assertEquals(s, emptyList<String>(), h(s))
    }

    @Test fun opensWhileTheyStillTalk() {
        val e = Ears(); e.knowsApp = { it == "chrome" }
        assertEquals(emptyList<Heard>(), e.hear("Open Google flights", 1000))
        assertEquals(listOf(Heard.Early(Act.Url("https://www.google.com/travel/flights?hl=en&curr=EUR"))), e.hear("Open Google flights and", 1300))
        assertEquals(emptyList<Heard>(), e.hear("Open Google flights and fill out", 1600))
        assertEquals(listOf(Heard.Task("Open Google flights and fill out the form")), e.hear("Open Google flights and fill out the form", 1900, true))
        assertEquals(null, Commands.opening("open the door and leave") { false })
        assertEquals(Act.Open("chrome"), Commands.opening("Open Chrome and find pizza") { it == "chrome" })
    }

    @Test fun switchesWithoutAName() {
        assertEquals(Act.Tap(On.Under(2, "Stops")), Protocol.parse("TAP 2 under \"Stops\""))
        fun el(id: Int, text: String, y: Int, press: Boolean) = El(id, if (press) "switch" else "text", text, "", 0, y, 100, y + 20, clickable = press)
        val sc = Screen("x", 100, 1000, listOf(el(1, "", 10, true), el(2, "Stops", 50, false), el(3, "", 100, true), el(4, "", 150, true)))
        assertEquals(4, sc.by(On.Under(2, "Stops"))?.id)
    }
}
