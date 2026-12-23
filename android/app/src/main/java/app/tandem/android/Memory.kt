package app.tandem.android

import android.content.Context
import app.tandem.android.core.Note
import app.tandem.android.core.Notes
import app.tandem.android.core.Screen
import java.io.File

/** The notes, in a private file on the phone. A note goes to Claude only together with a request it fits. */
class Memory(ctx: Context) {
    private val file = File(ctx.filesDir, "notes.txt")
    @Volatile var all: List<Note> = runCatching { file.readLines().mapNotNull(Note::of) }.getOrDefault(emptyList()); private set

    @Synchronized private fun save(n: List<Note>) { all = n.takeLast(200); file.writeText(all.joinToString("\n") { it.line() }) }
    fun fitting(said: String) = Notes.fitting(said, all)
    fun teach(text: String) = save(all + Note(text, text, true))
    /** A newer way to do the same thing replaces the older one. */
    fun learn(words: String, steps: String) = save(all.filter { it.taught || Notes.keys(it.words) != Notes.keys(words) } + Note(Screen.norm(words), steps, false, good = 1))
    fun went(used: List<Note>, well: Boolean) {
        if (used.isEmpty()) return
        // Two failures more than successes: the app has probably changed, so the note goes.
        save(all.map { n -> if (n in used) (if (well) n.copy(good = n.good + 1) else n.copy(bad = n.bad + 1)) else n }.filter { it.taught || it.bad < it.good + 2 })
    }
    fun drop(n: Note) = save(all - n)
}
