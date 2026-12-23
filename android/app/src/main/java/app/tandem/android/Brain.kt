package app.tandem.android

import app.tandem.android.core.LineBuffer
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

class BrainError(message: String) : Exception(message)

/**
 * Talks to Tandem's server (route /api/phone), which holds the AI key and the instructions and streams the AI's
 * answer back as it is written. Plain HTTP on purpose: no extra libraries to load at start, and a line can be acted
 * on the moment it arrives.
 *
 * What comes back is one event per line: `t "text"` (a piece of the answer, as a JSON string), `e {...}` (the end:
 * why it stopped and the token counts) or `x "message"` (an error).
 */
class Brain(private val config: Config) {
    private val account = Account.of(config)
    @Volatile private var live: HttpURLConnection? = null
    @Volatile var cancelled = false; private set

    class Reply(val text: String, val stop: String, val cached: Long, val input: Long, val output: Long, val written: Long = 0)

    fun begin() { cancelled = false }
    fun cancel() {
        cancelled = true
        val c = live
        Thread { runCatching { c?.disconnect() } }.start()
    }

    /** Wakes the server function and opens the connection while the person is still talking. */
    fun warmUp() = Thread {
        runCatching {
            (URL(config.server + "/api/phone").openConnection() as HttpURLConnection).run {
                requestMethod = "POST"; doOutput = true; connectTimeout = 3000; readTimeout = 4000
                setRequestProperty("x-warm", "1"); setRequestProperty("content-type", "application/json")
                outputStream.use { it.write("{}".toByteArray()) }
                responseCode
                (errorStream ?: inputStream)?.use { it.readBytes() }
            }
        }
    }.start()

    private class Silent(e: Exception) : Exception(e)

    /** An answer normally starts within a second or two. If nothing at all comes back, the connection is stuck, so ask once more on a new one. */
    fun ask(prompt: String, messages: JSONArray, onFirstText: () -> Unit, onLine: (String) -> Unit): Reply =
        try { once(prompt, messages, onFirstText, onLine, 15000, true) } catch (_: Silent) {
            try { once(prompt, messages, onFirstText, onLine, 25000, false) } catch (e: Silent) { throw BrainError("No connection to Tandem (${e.cause?.javaClass?.simpleName}).") }
        }

    private fun once(prompt: String, messages: JSONArray, onFirstText: () -> Unit, onLine: (String) -> Unit, patience: Int, again: Boolean): Reply {
        var answered = false
        val token = try { account.token() } catch (e: Account.Problem) { throw BrainError(e.message ?: "Sign in to Tandem in the app first.") }
        val body = JSONObject().put("prompt", prompt).put("messages", messages)
        val c = URL(config.server + "/api/phone").openConnection() as HttpURLConnection
        live = c
        try {
            if (cancelled) throw BrainError("cancelled")
            c.requestMethod = "POST"; c.doOutput = true
            c.connectTimeout = 6000; c.readTimeout = patience
            c.setRequestProperty("content-type", "application/json")
            c.setRequestProperty("authorization", "Bearer $token")
            val bytes = body.toString().toByteArray()
            c.setFixedLengthStreamingMode(bytes.size)
            c.outputStream.use { it.write(bytes) }
            val code = c.responseCode; answered = true
            if (code != 200) {
                val e = c.errorStream?.bufferedReader()?.use { it.readText() }.orEmpty()
                val j = runCatching { JSONObject(e) }.getOrNull()
                val msg = j?.optString("error").orEmpty().ifEmpty { "Tandem's server said $code" }
                if (code == 401) {
                    account.lapsed()
                    // The access token ran out between the check and the call: one more try with a fresh one.
                    if (again && j?.optString("reason") != "signed_out") return once(prompt, messages, onFirstText, onLine, patience, false)
                    if (j?.optString("reason") == "signed_out") { runCatching { account.token() } }
                }
                throw BrainError(msg.take(200))
            }
            val all = StringBuilder()
            var stop = ""; var first = true; var cached = 0L; var written = 0L; var input = 0L; var output = 0L
            val lines = LineBuffer { if (!cancelled) onLine(it) }
            c.inputStream.bufferedReader().use { r ->
                while (!cancelled) {
                    val s = r.readLine() ?: break
                    if (s.length < 2) continue
                    val rest = s.substring(2)
                    when (s[0]) {
                        't' -> {
                            val t = runCatching { JSONArray("[$rest]").getString(0) }.getOrNull() ?: continue
                            if (first) { first = false; onFirstText() }
                            all.append(t); lines.add(t)
                        }
                        'e' -> {
                            val d = runCatching { JSONObject(rest) }.getOrNull() ?: JSONObject()
                            stop = d.optString("stop"); cached = d.optLong("cached"); written = d.optLong("written")
                            input = d.optLong("input"); output = d.optLong("output")
                            break
                        }
                        'x' -> throw BrainError(runCatching { JSONArray("[$rest]").getString(0) }.getOrDefault("The AI had a problem. Try again."))
                    }
                }
            }
            // A half-written last line after the length limit could be a wrong action, so it is dropped.
            if (stop != "max_tokens" && stop != "length" && stop != "refusal") lines.end()
            return Reply(all.toString(), if (cancelled) "cancelled" else stop, cached, input, output, written)
        } catch (e: java.io.IOException) {
            if (cancelled) return Reply("", "cancelled", 0, 0, 0)
            if (!answered) throw Silent(e)
            throw BrainError("No connection to Tandem (${e.javaClass.simpleName}).")
        } finally { live = null }
    }
}
