package app.tandem.android

import android.content.Context
import android.os.SystemClock
import android.util.Log
import org.json.JSONObject
import java.io.File

/** Writes down when everything happened, in milliseconds after the last spoken word. One line of JSON per command, in the app's private folder. */
class Stopwatch(ctx: Context) {
    private val file = File(ctx.filesDir, "runs.jsonl")
    private var t0 = 0L
    private var row = JSONObject()
    private var open = false
    var firstActionMs = -1L; private set

    @Synchronized fun start(words: String, lastWordAt: Long, model: String, oldWay: Boolean) {
        if (open) finish("interrupted")
        t0 = lastWordAt; firstActionMs = -1; open = true
        row = JSONObject().put("at", System.currentTimeMillis()).put("words", words).put("model", model).put("oldWay", oldWay)
            .put("heard", since())
    }
    fun since() = SystemClock.uptimeMillis() - t0
    @Synchronized fun once(name: String) { if (open && !row.has(name)) row.put(name, since()) }
    @Synchronized fun count(name: String, by: Long = 1) { if (open) row.put(name, row.optLong(name) + by) }
    /** The moment the finger goes down, not the moment we decided to press. */
    @Synchronized fun action() {
        if (!open) return
        if (firstActionMs < 0) { firstActionMs = since(); row.put("firstAction", firstActionMs) }
        count("actions"); row.put("lastAction", since())
    }
    @Synchronized fun finish(result: String) {
        if (!open) return
        open = false
        row.put("done", since()).put("result", result)
        if (BuildConfig.TESTS) Log.i("Tandem", row.toString())
        runCatching { file.appendText(row.toString() + "\n") }
    }
    fun last(n: Int): String = runCatching { file.readLines().takeLast(n).joinToString("\n") }.getOrDefault("")
}
