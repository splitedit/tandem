package app.tandem.android

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Settings, and the Tandem sign-in. The sign-in is a refresh token from Tandem's server, stored encrypted with a key
 * that can't leave the phone. The phone holds no AI key: the server does the thinking (see Brain.kt).
 */
class Config(ctx: Context) {
    private val p = ctx.getSharedPreferences("tandem", Context.MODE_PRIVATE)

    /** The old way, for comparison: one screenshot, wait for the whole answer, one action, repeat. */
    var oldWay: Boolean
        get() = p.getBoolean("oldWay", false)
        set(v) = p.edit().putBoolean("oldWay", v).apply()
    var showClock: Boolean
        get() = p.getBoolean("clock", false)
        set(v) = p.edit().putBoolean("clock", v).apply()
    var speak: Boolean
        get() = p.getBoolean("speak", true)
        set(v) = p.edit().putBoolean("speak", v).apply()

    /** Keep listening with the screen off, so "unlock the phone" works. */
    var always: Boolean
        get() = p.getBoolean("always", false)
        set(v) = p.edit().putBoolean("always", v).apply()

    /** What the server calls this model, for the run log only. */
    val model get() = "tandem"

    /** Signed in to a Tandem account on this phone. */
    val hasKey get() = p.contains("refresh")

    /** The account's email, shown in the app. */
    var email: String
        get() = p.getString("email", "")!!
        set(v) = p.edit().putString("email", v).apply()

    /** Tandem's website. A move to a new domain is followed (Account.where). */
    var server: String
        get() = p.getString("server", BuildConfig.TANDEM_API)!!.ifBlank { BuildConfig.TANDEM_API }
        set(v) = p.edit().putString("server", v).apply()

    var refresh: String
        get() = runCatching {
            val raw = Base64.decode(p.getString("refresh", "")!!, Base64.NO_WRAP)
            val c = Cipher.getInstance("AES/GCM/NoPadding")
            c.init(Cipher.DECRYPT_MODE, secret(), GCMParameterSpec(128, raw, 0, 12))
            String(c.doFinal(raw, 12, raw.size - 12))
        }.getOrDefault("")
        set(v) {
            if (v.isBlank()) { p.edit().remove("refresh").remove("email").apply(); return }
            val c = Cipher.getInstance("AES/GCM/NoPadding")
            c.init(Cipher.ENCRYPT_MODE, secret())
            p.edit().putString("refresh", Base64.encodeToString(c.iv + c.doFinal(v.trim().toByteArray()), Base64.NO_WRAP)).apply()
        }

    private fun secret(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey("tandem", null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder("tandem", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).build())
        }.generateKey()
    }
}
