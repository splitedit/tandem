package app.tandem.android

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.provider.Settings
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.*
import org.json.JSONObject

@SuppressLint("SetTextI18n")
class MainActivity : Activity() {
    private lateinit var config: Config
    private lateinit var account: Account
    /** The email a code was just sent to, while the code is being typed. */
    private var codeFor = ""
    private lateinit var page: LinearLayout
    private val dp get() = resources.displayMetrics.density

    override fun onCreate(b: Bundle?) {
        super.onCreate(b)
        // The sign-in code is typed on this screen, so keep it out of screenshots and recordings.
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        config = Config(this)
        account = Account.of(config)
        account.where()
        page = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(px(22), px(28), px(22), px(140)) }
        setContentView(ScrollView(this).apply { setBackgroundColor(BG); fitsSystemWindows = true; addView(page) })
    }

    override fun onResume() { super.onResume(); build() }
    override fun onRequestPermissionsResult(code: Int, p: Array<out String>, r: IntArray) = build()

    private fun build() {
        page.removeAllViews()
        add(label("Tandem", 34f, Color.WHITE, true))
        add(label("Talk to your phone and Remy does the tapping.", 16f, GREY))

        val mic = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        val service = AgentService.me != null
        head("Setup")
        row("Microphone", if (mic) "Ready" else "Allow", mic) { requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1) }
        row("Screen control", if (service) "Ready" else "Turn on", service) { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
        val inbox = Inbox.me != null
        row("Read notifications", if (inbox) "Ready" else "Turn on", inbox) { startActivity(Intent(Settings.ACTION_NOTIFICATION_LISTENER_SETTINGS)) }
        add(label("For \"who is it from\", \"read the message\" and \"reply\". The phone reads messages out by itself.", 14f, GREY))
        // Android 13 and later grey these two switches out for an app installed from a browser ("for security
        // reasons this setting is unavailable") until restricted settings are allowed on the app's own info page.
        if (android.os.Build.VERSION.SDK_INT >= 33 && (!service || !inbox)) {
            add(label("Greyed out, or \"for security reasons this setting is unavailable\"? Try to turn it on once, then open Tandem's app info, tap the three dots at the top right, choose Allow restricted settings, and come back here.", 14f, GREY))
            add(button("Open Tandem's app info") {
                startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, android.net.Uri.fromParts("package", packageName, null)))
            })
        }
        signIn()

        head("Try a command")
        val cmd = field("Open Chrome and find a pizza dough recipe", false)
        add(cmd)
        add(button("Run") {
            val s = AgentService.me
            if (s == null) Toast.makeText(this, "Turn on screen control first", Toast.LENGTH_SHORT).show()
            else if (!account.signedIn) Toast.makeText(this, "Sign in to Tandem first", Toast.LENGTH_SHORT).show()
            else if (cmd.text.isNotBlank()) { val t = cmd.text.toString(); moveTaskToBack(true); page.postDelayed({ s.typed(t) }, 500) }
        })

        head("From the lock screen")
        add(label("Phone settings, Advanced features, Side button, Double press, Open app: choose \"Talk to Tandem\". Two presses then wake the phone, skip the swipe and start listening. There is also a Tandem button for the quick settings.", 14f, GREY))
        toggle("Listen while the screen is off, for \"unlock the phone\" (uses more battery)", config.always) { config.always = it }

        head("Memory")
        val memory = AgentService.me?.memory
        if (memory == null || memory.all.isEmpty()) add(label("Nothing yet. Say \"remember this\" after something worked, or \"remember: my bank is the blue app\".", 14f, GREY))
        else { add(label("Tap a note to read or delete it.", 14f, GREY)); memory.all.reversed().forEach { n -> row(if (n.taught) n.steps else n.words, if (n.taught) "told" else "learned", false) {
            android.app.AlertDialog.Builder(this).setMessage(if (n.taught) n.steps else n.words + "\n\n" + n.steps.replace(" ;; ", "\n")).setPositiveButton("Delete") { _, _ -> memory.drop(n); build() }.setNegativeButton("Keep", null).show() } } }

        head("Games")
        add(label("Teach it left, right, up, down and stop in your voice, then say \"game mode\". The sound stays on this phone.", 14f, GREY))
        add(button("Learn my voice") { val s = AgentService.me; if (s != null) { moveTaskToBack(true); page.postDelayed(s::teach, 500) } })

        head("How it works")
        toggle("Talk back", config.speak) { config.speak = it }
        toggle("Show the stopwatch", config.showClock) { config.showClock = it }

        head("Last runs")
        val runs = Stopwatch(this).last(5).lines().mapNotNull { l ->
            runCatching { JSONObject(l) }.getOrNull()?.run { "${optString("words")}\nfirst action ${optLong("firstAction", -1)} ms, done ${optLong("done")} ms, ${optString("result")}" }
        }
        add(label(runs.joinToString("\n\n").ifEmpty { "Nothing yet" }, 14f, GREY))
    }

    /** The Tandem account: the same email sign-in as the desktop app. */
    private fun signIn() {
        if (account.signedIn) {
            row("Tandem account", config.email.ifEmpty { "Signed in" }, true) {}
            add(button("Sign out") { account.signOut(); codeFor = ""; build() })
            return
        }
        row("Tandem account", "Sign in", false) {}
        if (codeFor.isEmpty()) {
            add(label("Use the email of your Tandem account, or a new one. We'll send you a 6-digit code.", 14f, GREY))
            val email = field("Email", false).apply { inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_EMAIL_ADDRESS; setText(config.email) }
            add(email)
            add(button("Send code") {
                val e = email.text.toString().trim()
                if (e.isEmpty()) return@button
                busy("Sending the code") { account.sendCode(e); codeFor = e }
            })
        } else {
            add(label("Enter the code we sent to $codeFor.", 14f, GREY))
            val code = field("6-digit code", false).apply { inputType = InputType.TYPE_CLASS_NUMBER; importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO }
            add(code)
            add(button("Sign in") {
                val c = code.text.toString().trim()
                if (c.isEmpty()) return@button
                busy("Signing in") { account.verify(codeFor, c); codeFor = "" }
            })
            add(button("Use another email") { codeFor = ""; build() })
        }
    }

    /** Runs a call to Tandem's server off the main thread, then shows the page again (or what went wrong). */
    private fun busy(what: String, work: () -> Unit) {
        val t = Toast.makeText(this, "$what\u2026", Toast.LENGTH_SHORT); t.show()
        Thread {
            val err = runCatching(work).exceptionOrNull()
            runOnUiThread {
                t.cancel()
                if (err != null) Toast.makeText(this, err.message ?: "That didn't work. Try again.", Toast.LENGTH_LONG).show()
                build()
            }
        }.start()
    }

    private fun px(v: Int) = (v * dp).toInt()
    private fun add(v: View) = page.addView(v, LinearLayout.LayoutParams(-1, -2).apply { topMargin = px(8) })
    private fun head(t: String) = page.addView(label(t, 18f, Overlay.CYAN, true), LinearLayout.LayoutParams(-1, -2).apply { topMargin = px(28) })
    private fun label(t: String, size: Float, c: Int, bold: Boolean = false) = TextView(this).apply {
        text = t; textSize = size; setTextColor(c); if (bold) typeface = Typeface.DEFAULT_BOLD
    }
    private fun box(c: Int) = GradientDrawable().apply { cornerRadius = 14 * dp; setColor(c) }
    private fun field(hintText: String, secret: Boolean) = EditText(this).apply {
        hint = hintText; setHintTextColor(0xFF64748B.toInt()); setTextColor(Color.WHITE)
        background = box(CARD); setPadding(px(14), px(14), px(14), px(14))
        inputType = InputType.TYPE_CLASS_TEXT or if (secret) InputType.TYPE_TEXT_VARIATION_PASSWORD else InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
        if (secret) importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
    }
    private fun button(t: String, go: () -> Unit) = Button(this).apply {
        text = t; isAllCaps = false; textSize = 16f; setTextColor(BG); background = box(Overlay.CYAN); setOnClickListener { go() }
    }
    private fun row(t: String, state: String, ok: Boolean, go: () -> Unit) = add(LinearLayout(this).apply {
        background = box(CARD); setPadding(px(14), px(14), px(14), px(14))
        addView(label(t, 16f, Color.WHITE), LinearLayout.LayoutParams(0, -2, 1f))
        addView(label(state, 16f, if (ok) Overlay.LIME else 0xFFFACC15.toInt(), true), ViewGroup.LayoutParams(-2, -2))
        if (!ok) setOnClickListener { go() }
    })
    private fun toggle(t: String, v: Boolean, set: (Boolean) -> Unit) = add(Switch(this).apply {
        text = t; textSize = 16f; setTextColor(Color.WHITE); isChecked = v; minHeight = px(48); setOnCheckedChangeListener { _, c -> set(c) }
    })

    private companion object { const val BG = 0xFF0B0F14.toInt(); const val CARD = 0xFF151C25.toInt(); const val GREY = 0xFF94A3B8.toInt() }
}
