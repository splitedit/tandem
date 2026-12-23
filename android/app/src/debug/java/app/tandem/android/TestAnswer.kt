package app.tandem.android

import android.app.*
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log

/** A pretend chat, so that reading and answering can be tested without touching anybody's real messages. */
class TestAnswer : BroadcastReceiver() {
    override fun onReceive(c: Context, i: Intent) {
        Log.i("Tandem", "TEST CHAT got: ${RemoteInput.getResultsFromIntent(i)?.getCharSequence("text")}")
        c.getSystemService(NotificationManager::class.java).cancel(77)
    }
    companion object {
        fun show(c: Context, from: String, text: String) {
            val nm = c.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(NotificationChannel("test", "Test chat", NotificationManager.IMPORTANCE_DEFAULT))
            val p = PendingIntent.getBroadcast(c, 7, Intent(c, TestAnswer::class.java), PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
            val reply = Notification.Action.Builder(null, "Reply", p).addRemoteInput(RemoteInput.Builder("text").setLabel("Reply").build()).build()
            val who = Person.Builder().setName(from).build()
            nm.notify(77, Notification.Builder(c, "test").setSmallIcon(R.drawable.ic_app).setCategory(Notification.CATEGORY_MESSAGE)
                .setStyle(Notification.MessagingStyle(Person.Builder().setName("Me").build()).addMessage(text, System.currentTimeMillis(), who)).addAction(reply).build())
        }
    }
}
