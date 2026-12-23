package app.tandem.android

import android.content.Context
import android.content.Intent
import android.media.AudioFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.speech.tts.TextToSpeech
import android.speech.tts.UtteranceProgressListener
import android.util.Log
import app.tandem.android.core.Ears
import app.tandem.android.core.Heard
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger

/** The phone's own microphone and speech recognizer. Everything here runs on the main thread. */
class Listener(
    private val ctx: Context, private val ears: Ears, private val onText: (String) -> Unit,
    private val onHeard: (Heard, Long) -> Unit, private val silentFor: () -> Long, private val onTrouble: (String) -> Unit,
) {
    private val ui = Handler(Looper.getMainLooper())
    private var rec: SpeechRecognizer? = null
    private var onPhone = Build.VERSION.SDK_INT >= 31 && SpeechRecognizer.isOnDeviceRecognitionAvailable(ctx)
    private var failures = 0
    private var muted = false
    private var session = 0
    private var began = 0L
    private var textAt = 0L
    private var leaving = false
    private var open = false
    private var notBefore = 0L
    private var voiceAt = 0L
    private var spokenAt = 0L
    private var tries = 0
    val mic = Mic()
    private var sound: ParcelFileDescriptor? = null
    var on = false; private set

    private val tick = object : Runnable {
        override fun run() {
            if (!on) return
            if (!muted) {
                val now = SystemClock.uptimeMillis()
                deliver(ears.poll(now, silentFor()))
                // The recognizer goes deaf when nobody speaks for 5 seconds, and it falls further behind the longer it listens.
                // So it only runs while somebody talks. The sound just before that is kept, so nothing is cut off.
                if (!on) return
                val quiet = silentFor()
                if (quiet < 80) { if (now - voiceAt > 1000) { spokenAt = now; tries = 0 }; voiceAt = now }
                if (!open && quiet < 80 && now >= notBefore) listen()
                // Now and then a session hears nothing at all. Then a new one gets the same sound again.
                else if (open && !leaving && tries < 3 && textAt == began && now - spokenAt > DEAF && now - began > DEAF - 300 && now - voiceAt < 3000) {
                    hearAgain()
                }
                else if (open && !leaving && silentFor() > 2000 && now - textAt > 1200 && now - began > 2500 && ears.tail.isEmpty()) leave()
            }
            if (on) ui.postDelayed(this, 20)
        }
    }

    fun start() {
        if (on) return
        if (!mic.start()) { onTrouble("Can't open the microphone"); return }
        on = true; failures = 0; ears.reset(); listen(); ui.post(tick)
    }
    fun stop() { on = false; session++; ui.removeCallbacks(tick); mic.stop(); rec?.destroy(); rec = null; ears.reset(); open = false; leaving = false }

    /** Deaf while the app itself is talking, so it doesn't obey its own voice. */
    fun mute(m: Boolean) {
        ui.post {
            if (muted == m) return@post
            muted = m; mic.deaf = m
            if (on) { if (m) { session++; open = false; mic.close(); rec?.cancel() } else restart() }
        }
    }

    /** Closes this session. The next one opens as soon as there is a voice. */
    private fun restart(delay: Long = 0) {
        ears.reset(); mic.pause(); session++; open = false; leaving = false
        sound?.let { runCatching { it.close() } }; sound = null
        rec?.destroy(); rec = null
        notBefore = SystemClock.uptimeMillis() + delay
    }

    /** A new session, with the last thing that was said once more. The service drops a session that starts right after another one ended. */
    private fun hearAgain() {
        if (BuildConfig.TESTS) Log.d("TandemMic", "nothing heard, again")
        tries++; restart(GAP * 2)
        val mine = session
        ui.postDelayed({ if (on && !muted && !open && mine == session) { mic.rewind(SystemClock.uptimeMillis() - spokenAt + 400); listen() } }, GAP)
    }

    /** Ends the session the polite way: the sound stops, the recognizer finishes by itself and [restart] follows. A hard cancel costs it the next words. */
    private fun leave() {
        leaving = true; mic.pause()
        val mine = session
        ui.postDelayed({ if (on && !muted && mine == session) restart() }, 1500)
    }

    private fun listen() {
        // A used recognizer sometimes hears nothing in its next session. A new one costs nothing noticeable.
        rec?.destroy()
        val r = (if (onPhone && Build.VERSION.SDK_INT >= 31) SpeechRecognizer.createOnDeviceSpeechRecognizer(ctx) else SpeechRecognizer.createSpeechRecognizer(ctx)).also { rec = it }
        val mine = ++session
        began = SystemClock.uptimeMillis(); textAt = began; leaving = false; open = true
        r.setRecognitionListener(object : RecognitionListener {
            private fun ok() = on && !muted && mine == session
            override fun onPartialResults(b: Bundle?) {
                if (BuildConfig.TESTS) Log.d("TandemMic", "text ok=${ok()} on=$on muted=$muted mine=$mine session=$session [${b?.let { text(it, SpeechRecognizer.RESULTS_RECOGNITION) + "|" + text(it, DRAFT) }}]")
                if (!ok() || b == null) return
                // The draft shows up about half a second before the confirmed text. That difference is most of our speed.
                val t = text(b, SpeechRecognizer.RESULTS_RECOGNITION) + text(b, DRAFT)
                if (t.isNotBlank()) { failures = 0; textAt = SystemClock.uptimeMillis(); onText(t.trim()) }
                deliver(ears.hear(t, SystemClock.uptimeMillis(), b.getBoolean("final_result")))
            }
            override fun onResults(b: Bundle?) {
                if (!ok()) return
                failures = 0
                val t = b?.let { text(it, SpeechRecognizer.RESULTS_RECOGNITION) }.orEmpty()
                if (t.isNotBlank() && !leaving) deliver(ears.hear(t, SystemClock.uptimeMillis(), true))
                if (ok()) restart()
            }
            override fun onError(e: Int) {
                if (BuildConfig.TESTS) Log.d("TandemMic", "error $e ok=${ok()} onPhone=$onPhone muted=$muted")
                if (!ok()) return
                val fatal = e == SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS || e == SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED || e == SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE
                val now = SystemClock.uptimeMillis()
                if (!fatal && !leaving && textAt == began && now - voiceAt < 4000 && tries < 3) { hearAgain(); return }
                when (e) {
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> { stop(); onTrouble("Allow the microphone in the app first") }
                    SpeechRecognizer.ERROR_LANGUAGE_NOT_SUPPORTED, SpeechRecognizer.ERROR_LANGUAGE_UNAVAILABLE ->
                        if (onPhone) { onPhone = false; rec?.destroy(); rec = null; restart(50) }
                        else { stop(); onTrouble("English speech isn't installed") }
                    SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> restart(20)
                    else ->
                        if (++failures > 8) { stop(); onTrouble("Speech recognizer error $e") }
                        else { rec?.destroy(); rec = null; restart(150L * failures) }
                }
            }
            override fun onReadyForSpeech(p: Bundle?) { if (ok()) mic.go(); if (BuildConfig.TESTS) Log.d("TandemMic", "ready after ${SystemClock.uptimeMillis() - began} ms") }
            override fun onBeginningOfSpeech() {}
            override fun onRmsChanged(v: Float) {}
            override fun onBufferReceived(b: ByteArray?) {}
            override fun onEndOfSpeech() {}
            override fun onEvent(t: Int, b: Bundle?) {}
        })
        sound?.let { runCatching { it.close() } }
        val sound = mic.open().also { sound = it }
        r.startListening(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            .putExtra(RecognizerIntent.EXTRA_LANGUAGE, "en-US")
            .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
            // Very short words are easily thrown away as noise, so tell the recognizer to expect them.
            .putStringArrayListExtra("android.speech.extra.BIASING_STRINGS", arrayListOf("unlock the phone", "flashlight", "screenshot", "read the message", "reply", "louder", "quieter", "up", "down", "left", "right", "stop", "yes", "no", "send it", "game mode", "game over"))
            .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE, sound)
            .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_CHANNEL_COUNT, 1)
            .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_ENCODING, AudioFormat.ENCODING_PCM_16BIT)
            .putExtra(RecognizerIntent.EXTRA_AUDIO_SOURCE_SAMPLING_RATE, Mic.RATE))
    }

    private fun text(b: Bundle, key: String) = b.getStringArrayList(key)?.firstOrNull().orEmpty()

    private fun deliver(hs: List<Heard>) {
        val at = minOf(ears.lastWordAt, SystemClock.uptimeMillis() - silentFor())
        hs.forEach { onHeard(it, at) }
    }

    private companion object { const val DRAFT = "android.speech.extra.UNSTABLE_TEXT"; const val DEAF = 1500L; const val GAP = 120L }
}

class Mouth(ctx: Context, private val onTalking: (Boolean) -> Unit) {
    private val queued = AtomicInteger()
    @Volatile private var ready = false
    private lateinit var tts: TextToSpeech
    val talking get() = queued.get() > 0

    init {
        tts = TextToSpeech(ctx) { status ->
            if (status == TextToSpeech.SUCCESS) {
                tts.language = Locale.US
                tts.setSpeechRate(1.12f)
                tts.setOnUtteranceProgressListener(object : UtteranceProgressListener() {
                    override fun onStart(id: String?) {}
                    override fun onDone(id: String?) = ended()
                    @Deprecated("Deprecated in Java") override fun onError(id: String?) = ended()
                    override fun onStop(id: String?, interrupted: Boolean) = ended()
                })
                ready = true
            }
        }
    }

    private fun ended() { if (queued.updateAndGet { (it - 1).coerceAtLeast(0) } == 0) onTalking(false) }
    fun say(t: String) {
        if (!ready || t.isBlank()) return
        queued.incrementAndGet(); onTalking(true)
        if (tts.speak(t, TextToSpeech.QUEUE_ADD, null, "n${SystemClock.uptimeMillis()}") != TextToSpeech.SUCCESS) ended()
    }
    fun stop() { if (ready) tts.stop(); queued.set(0); onTalking(false) }
    fun close() = tts.shutdown()
}
