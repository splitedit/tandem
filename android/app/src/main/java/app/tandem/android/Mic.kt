package app.tandem.android

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.ParcelFileDescriptor
import android.os.Process
import java.io.OutputStream

/**
 * Records the microphone without a break and passes the sound on to whichever recognizer session is open.
 * When the recognizer opens the microphone itself it gives up after one short word ("left") and is deaf while it restarts.
 * This way it hears one long recording, and sound that arrives between two sessions waits for the next one.
 */
@Suppress("PLATFORM_CLASS_MAPPED_TO_KOTLIN")
class Mic {
    private val lock = Any()
    private var sink: OutputStream? = null
    private var next: OutputStream? = null
    private val waiting = ArrayDeque<ByteArray>()
    @Volatile private var on = false
    @Volatile var deaf = false
    /** Hears every block first, with no recognizer in between. */
    @Volatile var words: ((ByteArray) -> Unit)? = null
    @Volatile var silent: () -> Boolean = { false }
    private var worker: Thread? = null

    @SuppressLint("MissingPermission") // checked before listening starts
    fun start(): Boolean {
        if (on) return true
        val size = maxOf(AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT), RATE)
        val rec = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, size)
        if (rec.state != AudioRecord.STATE_INITIALIZED) { rec.release(); return false }
        on = true
        worker = Thread {
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            rec.startRecording()
            while (on) {
                val b = ByteArray(BLOCK)
                val n = rec.read(b, 0, BLOCK)
                if (n < 0) break
                if (n > 0 && !deaf) words?.invoke(if (n == BLOCK) b else b.copyOf(n))
                if (n > 0 && !deaf) pass(louder(b, n))
            }
            rec.stop(); rec.release()
        }.apply { start() }
        return true
    }

    fun stop() { on = false; close(); worker = null }

    /** The reading end for a new recognizer session. The caller closes it once the recognizer has its own copy. */
    fun open(): ParcelFileDescriptor {
        val (read, write) = ParcelFileDescriptor.createPipe()
        val out = ParcelFileDescriptor.AutoCloseOutputStream(write)
        next?.let { runCatching { it.close() } }; next = out
        return read
    }

    private val past = ArrayDeque<ByteArray>()
    private var again = false
    /** The next session gets the last [ms] of sound once more. */
    fun rewind(ms: Long) = synchronized(lock) { waiting.clear(); waiting.addAll(past.takeLast((ms / 20).toInt())); again = true }

    /** Called when the recognizer is ready. What it gets earlier than that is lost. */
    fun go() {
        val out = next ?: return; next = null
        synchronized(lock) { sink = out; again = false; (lock as Object).notifyAll() }
        feed(out)
    }

    fun close() = synchronized(lock) { sink = null; waiting.clear(); past.clear(); again = false; (lock as Object).notifyAll() }
    /** The session ended: keep the sound for the next one. */
    fun pause() = synchronized(lock) { sink = null; (lock as Object).notifyAll() }

    /** The recognizer throws away quiet words even when it understood them. */
    private fun louder(b: ByteArray, n: Int): ByteArray {
        val o = ByteArray(n)
        for (i in 0 until n / 2) {
            val v = ((((b[2 * i + 1].toInt() shl 8) or (b[2 * i].toInt() and 255)) * GAIN)).coerceIn(-32000, 32000)
            o[2 * i] = v.toByte(); o[2 * i + 1] = (v shr 8).toByte()
        }
        return o
    }

    private fun pass(b: ByteArray) = synchronized(lock) {
        waiting.addLast(b)
        past.addLast(b); if (past.size > KEEP) past.removeFirst()
        // Between sessions, only the moment before the voice is kept.
        val keep = if (sink == null && !again && silent()) BEFORE else KEEP
        while (waiting.size > keep) waiting.removeFirst()
        (lock as Object).notifyAll()
    }

    /** One of these per session. A recognizer that stops reading can block its own writer, but never the microphone. */
    private fun feed(out: OutputStream) = Thread {
        while (true) {
            val b = synchronized(lock) {
                while (sink === out && waiting.isEmpty()) (lock as Object).wait()
                if (sink === out) waiting.removeFirst() else null
            } ?: break
            try { out.write(b) } catch (_: java.io.IOException) { synchronized(lock) { if (sink === out) sink = null }; break }
        }
        runCatching { out.close() }
    }.start()

    companion object {
        const val RATE = 16000
        private const val GAIN = 4
        private const val BLOCK = 640 // 20 ms
        private const val KEEP = 400 // 8 s
        private const val BEFORE = 25 // 0.5 s
    }
}
