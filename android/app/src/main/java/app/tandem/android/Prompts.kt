package app.tandem.android

/**
 * Which instructions the AI works from. The instructions themselves live on Tandem's server (api/api/_phone.js),
 * next to the desktop app's, so they can be improved without a new app; the phone only names the one it wants.
 */
object Prompts {
    /** Several action lines per reply, the first done while the rest is still being written. */
    const val SYSTEM = "lines"
    /** For comparison: picture in, one action out. */
    const val OLD_WAY = "old"
}
