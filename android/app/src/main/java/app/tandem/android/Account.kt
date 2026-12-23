package app.tandem.android

import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * The Tandem account on this phone, the same accounts as the desktop app: a 6-digit code sent by email
 * (server route /api/otp), then a session from /api/session. The refresh token is kept encrypted (Config); the
 * short-lived access token stays in memory and goes with every request to the server as a Bearer token.
 */
class Account(private val config: Config) {
    class Problem(message: String, val signedOut: Boolean = false) : Exception(message)

    @Volatile private var access = ""
    @Volatile private var until = 0L
    private val lock = Any()

    val signedIn get() = config.hasKey

    /** Sends the 6-digit code to this email. */
    fun sendCode(email: String) {
        val (code, body) = post("/api/otp", JSONObject().put("email", email.trim()), null)
        if (code != 200) throw Problem(body.optString("error").ifEmpty { "Couldn't send the code. Try again." })
        config.email = email.trim()
    }

    /** Checks the code from the email and signs in with it. */
    fun verify(email: String, code: String) {
        val (status, body) = post("/api/otp", JSONObject().put("email", email.trim()).put("code", code.trim()), null)
        if (status != 200) throw Problem(body.optString("error").ifEmpty { "That code didn't work." })
        val t = body.optString("refresh_token")
        if (t.isEmpty()) throw Problem("That code didn't work. Send a new code.")
        refreshWith(t)
        config.email = email.trim()
    }

    fun signOut() { synchronized(lock) { access = ""; until = 0; config.refresh = "" } }

    /** A current access token, refreshed first when it is about to run out. */
    fun token(): String = synchronized(lock) {
        if (access.isNotEmpty() && System.currentTimeMillis() < until - 90_000) return access
        val r = config.refresh
        if (r.isEmpty()) throw Problem("Sign in to Tandem in the app first.", signedOut = true)
        refreshWith(r)
        access
    }

    /** The server said the sign-in is no longer good. */
    fun lapsed() { synchronized(lock) { access = ""; until = 0 } }

    private fun refreshWith(refresh: String) {
        val (code, body) = post("/api/session", JSONObject().put("refresh_token", refresh), null)
        if (code == 401) { config.refresh = ""; throw Problem("Your sign-in has expired. Sign in again in the Tandem app.", signedOut = true) }
        if (code != 200) throw Problem(body.optString("error").ifEmpty { "Can't reach Tandem right now. Try again." })
        val a = body.optString("access_token"); val n = body.optString("refresh_token")
        if (a.isEmpty() || n.isEmpty()) throw Problem("Tandem couldn't start your session. Try again.")
        access = a
        until = System.currentTimeMillis() + body.optLong("expires_in", 3600).coerceIn(60, 24 * 3600) * 1000
        config.refresh = n
        body.optString("email").takeIf { it.isNotEmpty() }?.let { config.email = it }
    }

    /** Asks the server where it lives now, so a move to a new domain reaches the phone without an update. */
    fun where() = Thread {
        runCatching {
            val c = URL(config.server + "/api/where").openConnection() as HttpURLConnection
            c.connectTimeout = 5000; c.readTimeout = 5000
            if (c.responseCode == 200) {
                val b = JSONObject(c.inputStream.bufferedReader().use { it.readText() }).optString("base").trimEnd('/')
                if (Regex("^https://[A-Za-z0-9.-]+\\.[A-Za-z]{2,}$").matches(b)) config.server = b
            }
        }
    }.start()

    /** Today's use on the account: (used, limit), or null when it can't be read. */
    fun usage(): Pair<Long, Long>? = runCatching {
        val (code, body) = post("/api/usage", JSONObject(), token())
        if (code == 200) body.optLong("used") to body.optLong("limit") else null
    }.getOrNull()

    private fun post(path: String, json: JSONObject, bearer: String?): Pair<Int, JSONObject> {
        val c = URL(config.server + path).openConnection() as HttpURLConnection
        try {
            c.requestMethod = "POST"; c.doOutput = true
            c.connectTimeout = 8000; c.readTimeout = 20000
            c.setRequestProperty("content-type", "application/json")
            if (bearer != null) c.setRequestProperty("authorization", "Bearer $bearer")
            val bytes = json.toString().toByteArray()
            c.setFixedLengthStreamingMode(bytes.size)
            c.outputStream.use { it.write(bytes) }
            val code = c.responseCode
            val text = (if (code in 200..299) c.inputStream else c.errorStream)?.bufferedReader()?.use { it.readText() }.orEmpty()
            return code to (runCatching { JSONObject(text) }.getOrNull() ?: JSONObject())
        } catch (e: java.io.IOException) {
            throw Problem("Can't reach Tandem. Check your internet connection.")
        } finally { c.disconnect() }
    }

    companion object {
        @Volatile private var one: Account? = null
        /** One account for the whole app, so the service and the screens share the same session. */
        fun of(config: Config): Account = one ?: synchronized(this) { one ?: Account(config).also { one = it } }
    }
}
