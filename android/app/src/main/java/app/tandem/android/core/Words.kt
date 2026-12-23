package app.tandem.android.core

import kotlin.math.*

/**
 * Knows only five words, the four game moves and "stop", learned from a few examples in the player's own voice, and compares the sound itself.
 * A speech recognizer is made for sentences: it loses very short words and answers when it likes. This one answers 60 ms after the word.
 * Fed with 16 kHz sound as it arrives. No Android in here, so it can be tested on recordings.
 */
class Words(private val onWord: (String) -> Unit, private val onTaught: (String, ShortArray) -> Unit = { _, _ -> }) {
    private val known = HashMap<String, ArrayList<Array<FloatArray>>>()
    /** Set while learning: the next word heard becomes an example of this. */
    @Volatile var teaching: String? = null
    @Volatile var on = false
    /** Milliseconds since the microphone last heard somebody. */
    @Volatile var silentFor = 0L; private set
    val ready get() = synchronized(known) { ALL.all { (known[it]?.size ?: 0) >= 2 } }

    private val ring = ShortArray(RATE * 2); private var total = 0L
    private val level = FloatArray(200); private var frame = 0
    private var noise = 0f; private val first = ArrayList<Float>()
    private var start = -1; private var last = 0; private var quiet = 0; private var peak = 0f
    private var lastEnd = -999; private var lastPeak = 0f

    fun forget(d: String) { synchronized(known) { known.remove(d) } }
    fun learn(d: String, sound: ShortArray) { val f = features(sound); synchronized(known) { known.getOrPut(d) { ArrayList() } += f } }

    fun feed(b: ByteArray) {
        for (i in 0 until b.size / 2) {
            ring[(total % ring.size).toInt()] = ((b[2 * i + 1].toInt() shl 8) or (b[2 * i].toInt() and 255)).toShort()
            if (++total % HOP == 0L) step()
        }
    }

    /** One more 10 ms of sound: is this the loud middle of a word, and has it just ended? */
    private fun step() {
        var sum = 0.0
        for (k in 1..HOP) { val v = ring[((total - k) % ring.size).toInt()].toDouble(); sum += v * v }
        val v = (10 * log10(sum / HOP + 1)).toFloat()
        val i = frame++
        level[i % level.size] = v
        if (first.size < 30) { first += v; noise = first.sorted()[first.size / 3]; return }
        silentFor = if (v > noise + 14) 0 else silentFor + 10
        if (start < 0) {
            // What is left of a word after its loud part ("lef-t") is much quieter than the word.
            if (v > max(noise + 16, if (i - lastEnd < 45) lastPeak - 17 else 0f)) { start = i; peak = v; quiet = 0; last = i }
            else if (v < noise + 8) noise = .97f * noise + .03f * v else noise += .02f
            return
        }
        peak = max(peak, v)
        if (v > peak - DROP && v > noise + 10) { last = i; quiet = 0 } else quiet++
        if (quiet < HANG) return
        var a = start; start = -1
        if (i - a > 150) { lastEnd = last; lastPeak = peak; return }
        while (level[a % level.size] < peak - DROP) a++
        val long = last - a
        if (long < 6 || a - lastEnd < 25 && long <= 18) return
        lastEnd = last; lastPeak = peak
        if (long > 60 || !on && teaching == null) return
        val from = max(0, a - BEFORE) * HOP.toLong(); val to = min(total, (last + HANG) * HOP + 240L)
        if (total - from > ring.size) return
        val sound = ShortArray((to - from).toInt()) { ring[((from + it) % ring.size).toInt()] }
        val t = teaching
        if (t != null) { learn(t, sound); onTaught(t, sound) } else guess(sound)?.let(onWord)
    }

    fun guess(sound: ShortArray): String? {
        val f = features(sound)
        val best = synchronized(known) { known.entries.map { (d, l) -> d to l.map { distance(f, it) }.sorted().let { (it[(it.size - 1) / 2] + it[it.size / 2]) / 2 } } }.minByOrNull { it.second } ?: return null
        return best.first.takeIf { best.second < LIMIT }
    }

    companion object {
        const val RATE = 16000
        val ALL = listOf("left", "right", "up", "down", "stop")
        const val HANG = 6
        private const val HOP = 160; private const val WIN = 400; private const val FFT = 512
        private const val DROP = 19f; private const val BEFORE = 8; private const val LIMIT = 5f
        private const val BANDS = 24; private const val CEPS = 12
        private val hamming = DoubleArray(WIN) { .54 - .46 * cos(2 * PI * it / (WIN - 1)) }
        private val dct = Array(CEPS) { k -> DoubleArray(BANDS) { cos(PI * (k + 1) * (it + .5) / BANDS) / sqrt(12.0) } }
        private val mel = run {
            fun up(h: Double) = 2595 * log10(1 + h / 700)
            fun down(m: Double) = 700 * (10.0.pow(m / 2595) - 1)
            val p = IntArray(BANDS + 2) { ((FFT + 1) * down(up(150.0) + (up(7000.0) - up(150.0)) * it / (BANDS + 1)) / RATE).toInt() }
            Array(BANDS) { i -> DoubleArray(FFT / 2 + 1) { k ->
                when { k in p[i] until p[i + 1] -> (k - p[i]).toDouble() / max(1, p[i + 1] - p[i]); k in p[i + 1] until p[i + 2] -> (p[i + 2] - k).toDouble() / max(1, p[i + 2] - p[i + 1]); else -> 0.0 }
            } }
        }

        /** The shape of the sound every 10 ms, without its loudness or the colour of the room. */
        fun features(x: ShortArray): Array<FloatArray> {
            val n = 1 + (x.size - WIN) / HOP
            if (n < 4) return emptyArray()
            val c = Array(n) { DoubleArray(CEPS + 1) }
            val re = DoubleArray(FFT); val im = DoubleArray(FFT); val band = DoubleArray(BANDS)
            for (i in 0 until n) {
                re.fill(0.0); im.fill(0.0)
                for (j in 0 until WIN) { val k = i * HOP + j; re[j] = (if (k == 0) x[0].toDouble() else x[k] - .97 * x[k - 1]) * hamming[j] }
                fft(re, im)
                for (b in 0 until BANDS) { var s = 100.0; for (k in 0..FFT / 2) if (mel[b][k] > 0) s += (re[k] * re[k] + im[k] * im[k]) * mel[b][k]; band[b] = ln(s) }
                for (k in 0 until CEPS) c[i][k] = (0 until BANDS).sumOf { band[it] * dct[k][it] }
                c[i][CEPS] = band.average()
            }
            val top = c.maxOf { it[CEPS] }
            for (f in c) f[CEPS] = (f[CEPS] - top) * .6
            for (k in 0 until CEPS) { val m = c.sumOf { it[k] } / n * .8; for (f in c) f[k] -= m }
            return Array(n) { i -> FloatArray(2 * (CEPS + 1)) { k ->
                if (k <= CEPS) c[i][k].toFloat() else { val q = k - CEPS - 1
                    ((when { i + 2 < n -> c[i + 2][q] - c[i][q]; i + 1 < n -> c[i + 1][q] - c[i][q]; else -> 0.0 }) * .7).toFloat() }
            } }
        }

        /** How different two sounds are, allowing one to be spoken slower than the other. */
        fun distance(a: Array<FloatArray>, b: Array<FloatArray>): Float {
            if (a.isEmpty() || b.isEmpty()) return 1e9f
            var up = FloatArray(b.size + 1) { 1e9f }; up[0] = 0f
            for (x in a) {
                val row = FloatArray(b.size + 1) { 1e9f }
                for (j in 1..b.size) {
                    var s = 0f; val y = b[j - 1]; for (k in x.indices) { val d = x[k] - y[k]; s += d * d }
                    val d = sqrt(s)
                    row[j] = min(up[j - 1] + 1.4f * d, min(up[j], row[j - 1]) + d)
                }
                up = row
            }
            return up[b.size] / (a.size + b.size)
        }

        private fun fft(re: DoubleArray, im: DoubleArray) {
            val n = re.size; var j = 0
            for (i in 1 until n) { var bit = n shr 1; while (j and bit != 0) { j = j xor bit; bit = bit shr 1 }; j = j xor bit; if (i < j) { val t = re[i]; re[i] = re[j]; re[j] = t } }
            var len = 2
            while (len <= n) {
                val w = -2 * PI / len
                for (i in 0 until n step len) for (k in 0 until len / 2) {
                    val c = cos(w * k); val s = sin(w * k); val p = i + k; val q = p + len / 2
                    val r = re[q] * c - im[q] * s; val m = re[q] * s + im[q] * c
                    re[q] = re[p] - r; im[q] = im[p] - m; re[p] += r; im[p] += m
                }
                len *= 2
            }
        }
    }
}
