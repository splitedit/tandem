package app.tandem.android

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.SystemClock
import java.io.File

/**
 * Test builds only: typed commands from a computer, so a test doesn't need a voice.
 * adb shell am broadcast -n app.tandem.android/.TestReceiver --es say "'go home'"
 */
class TestReceiver : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        val s = AgentService.me ?: run { resultData = "service is off"; return }
        if (i.hasExtra("oldWay")) s.config.oldWay = i.getBooleanExtra("oldWay", false)
        if (i.hasExtra("speak")) s.config.speak = i.getBooleanExtra("speak", true)
        if (i.hasExtra("teach")) s.teach()
        i.getStringExtra("drop")?.let { w -> s.agent.dropNotes(w); resultData = "dropped" }
        if (i.hasExtra("fresh")) s.agent.forget()
        if (i.hasExtra("apps")) { resultData = s.agent.appNames().joinToString(", "); return }
        // dry: write down what was understood, but do nothing.
        if (i.hasExtra("dry")) s.dry = i.getBooleanExtra("dry", false)
        i.getStringExtra("maybe")?.let { s.agent.prepare(it) }
        if (i.hasExtra("always")) s.config.always = i.getBooleanExtra("always", false)
        // A message of our own to read and answer: --es note "Test Anna|Are you coming?"
        i.getStringExtra("note")?.let { TestAnswer.show(c, it.substringBefore('|'), it.substringAfter('|')) }
        i.getStringExtra("say")?.let { s.typed(it) }
        i.getStringExtra("lines")?.let { s.agent.script(it.split(";;").map(String::trim)) }
        if (i.hasExtra("mic")) s.togglePill()
        // look: what the app reads off the screen right now, saved as screen.txt in the app's own files folder.
        if (i.hasExtra("look")) Thread {
            val t = SystemClock.uptimeMillis(); val sc = s.eyes.read(); val ms = SystemClock.uptimeMillis() - t
            File(c.getExternalFilesDir(null), "screen.txt").writeText("read in $ms ms, ${sc.els.size} things\n" + sc.describe())
        }.start()
        resultData = "ok"
    }
}
