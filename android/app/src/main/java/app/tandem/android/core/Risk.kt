package app.tandem.android.core

/**
 * Buttons the app never presses on Claude's word alone. This check runs on the phone, so a web page can't talk its way past it.
 * It goes by the button's label and knows English labels only: on a phone or in an app in another language it catches nothing.
 */
object Risk {
    enum class Kind(val question: String) {
        SEND("Send it?"), PAY("This one costs money. Go ahead?"), DELETE("This deletes something. Go ahead?"),
        CALL("Make the call?"), SHARE("This gives access to something. Go ahead?")
    }

    private val words = listOf(
        Kind.PAY to "buy|pay|purchase|order now|place order|checkout|subscribe|donate",
        Kind.DELETE to "delete|remove|erase|uninstall|reset|clear all|format",
        Kind.CALL to "call|video call|voice call",
        Kind.SHARE to "share|allow|grant|install|authorize|accept|upload",
        Kind.SEND to "send|send message|reply|post|publish|tweet|submit",
    ).map { (k, w) -> k to Regex("^(?:$w)(?: .*)?$") }

    fun of(e: El?): Kind? {
        if (e == null || e.editable) return null
        val t = Screen.norm(e.text)
        if (t.isEmpty()) return if (Regex("(^|_)send($|_)").containsMatchIn(e.viewId.lowercase())) Kind.SEND else null
        // Long text is content (a headline, a chat line), not a button label.
        if (t.split(' ').size > 5) return null
        return words.firstOrNull { it.second.matches(t) }?.first
    }

    /** "Send it" said by the person is already the yes for a send button. Money and deleting always get asked again. */
    fun alreadyApproved(kind: Kind, lastWords: String): Boolean {
        val t = Screen.norm(lastWords)
        return kind == Kind.SEND && Regex("^(ok |okay |yes |now )*(send|reply|post)( it| this| that| now| the message)*( please)?$").matches(t)
    }
}
