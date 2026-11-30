package network.midnight.metis

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import network.midnight.metis.reminders.ReminderScheduler
import uniffi.metis_ffi.MetisCore
import java.io.File

class MetisApp : Application() {
    override fun onCreate() {
        super.onCreate()
        createChannels(this)
        ReminderScheduler.ensurePeriodicCheck(this)
    }

    companion object {
        const val CHANNEL_REMINDERS = "reminders"

        private fun createChannels(context: Context) {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_REMINDERS, context.getString(R.string.channel_reminders), NotificationManager.IMPORTANCE_HIGH)
                    .apply { description = context.getString(R.string.channel_reminders_description) },
            )
        }
    }
}

/**
 * The Rust core, opened once per process. The database lives in the app's
 * private files (`files/data/metis.db`), settings in `files/config/`.
 */
object Core {
    @Volatile private var instance: MetisCore? = null

    fun get(context: Context): MetisCore {
        instance?.let { return it }
        synchronized(this) {
            instance?.let { return it }
            val files = context.applicationContext.filesDir
            val core = MetisCore.open(
                File(files, "data").absolutePath,
                File(files, "config").absolutePath,
                context.applicationContext.cacheDir.absolutePath,
            )
            instance = core
            return core
        }
    }

    /** Run [block] against the core off the main thread. */
    suspend fun <T> io(context: Context, block: (MetisCore) -> T): T =
        withContext(Dispatchers.IO) { block(get(context)) }
}
