package network.midnight.metis.reminders

import android.Manifest
import android.app.AlarmManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import androidx.work.CoroutineWorker
import androidx.work.ExistingPeriodicWorkPolicy
import androidx.work.PeriodicWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import network.midnight.metis.Core
import network.midnight.metis.MainActivity
import network.midnight.metis.MetisApp
import network.midnight.metis.R
import uniffi.metis_ffi.PendingReminder
import java.time.LocalDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.concurrent.TimeUnit

private const val TAG = "MetisReminders"
private val STAMP: DateTimeFormatter = DateTimeFormatter.ofPattern("yyyy-MM-dd'T'HH:mm")

fun nowStamp(): String = LocalDateTime.now().format(STAMP)
fun parseStamp(s: String): LocalDateTime = LocalDateTime.parse(s, STAMP)
fun LocalDateTime.stamp(): String = format(STAMP)

/**
 * Reminders, as on the desktop: explicit reminder rows plus "Automatic
 * reminders" from due times. One exact alarm is armed for the next reminder;
 * when it rings, every due reminder is shown and the next alarm armed. A
 * 15-minute WorkManager check catches anything an alarm missed (Doze, no
 * exact-alarm permission, reboot before BOOT_COMPLETED).
 */
object ReminderScheduler {
    private const val WORK = "metis-reminder-check"
    const val ACTION_FIRE = "network.midnight.metis.REMINDER_FIRE"

    fun ensurePeriodicCheck(context: Context) {
        val request = PeriodicWorkRequestBuilder<ReminderWorker>(15, TimeUnit.MINUTES).build()
        WorkManager.getInstance(context)
            .enqueueUniquePeriodicWork(WORK, ExistingPeriodicWorkPolicy.KEEP, request)
    }

    /** Arm the alarm for the next reminder (or cancel it if there is none). */
    fun reschedule(context: Context) {
        val am = context.getSystemService(AlarmManager::class.java)
        val pi = firePendingIntent(context)
        val next = runCatching { Core.get(context).nextReminderAt(nowStamp()) }
            .onFailure { Log.w(TAG, "next reminder: ${it.message}") }
            .getOrNull()
        if (next == null) {
            am.cancel(pi)
            return
        }
        val at = parseStamp(next).atZone(ZoneId.systemDefault()).toInstant().toEpochMilli()
        val exact = Build.VERSION.SDK_INT < Build.VERSION_CODES.S || am.canScheduleExactAlarms()
        if (exact) {
            am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        } else {
            am.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, pi)
        }
    }

    private fun firePendingIntent(context: Context): PendingIntent =
        PendingIntent.getBroadcast(
            context, 0,
            Intent(context, ReminderReceiver::class.java).setAction(ACTION_FIRE),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

    /** Show every reminder that is due now, mark them fired, arm the next. */
    fun fireDue(context: Context) {
        val core = Core.get(context)
        val due = runCatching { core.dueReminders(nowStamp()) }
            .onFailure { Log.w(TAG, "due reminders: ${it.message}") }
            .getOrDefault(emptyList())
        for (r in due) {
            notify(context, r)
            runCatching { core.markReminderFired(r) }.onFailure { Log.w(TAG, "mark fired: ${it.message}") }
        }
        reschedule(context)
    }

    private fun notify(context: Context, r: PendingReminder) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            return
        }
        val id = r.itemId.toInt()
        val open = PendingIntent.getActivity(
            context, id,
            Intent(context, MainActivity::class.java)
                .setAction(MainActivity.ACTION_OPEN_TASK)
                .putExtra(MainActivity.EXTRA_TASK_ID, r.itemId)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        fun action(action: String, code: Int) = PendingIntent.getBroadcast(
            context, id * 4 + code,
            Intent(context, ReminderActionReceiver::class.java)
                .setAction(action)
                .putExtra(MainActivity.EXTRA_TASK_ID, r.itemId),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val n = NotificationCompat.Builder(context, MetisApp.CHANNEL_REMINDERS)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentTitle(r.title)
            .setContentText(r.projectName)
            .setCategory(NotificationCompat.CATEGORY_REMINDER)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setContentIntent(open)
            .setAutoCancel(true)
            .addAction(0, context.getString(R.string.action_done), action(ReminderActionReceiver.ACTION_DONE, 1))
            .addAction(0, context.getString(R.string.action_snooze), action(ReminderActionReceiver.ACTION_SNOOZE, 2))
            .build()
        NotificationManagerCompat.from(context).notify(id, n)
    }
}

/** The reminder alarm. */
class ReminderReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                ReminderScheduler.fireDue(context)
            } finally {
                pending.finish()
            }
        }
    }
}

/** Re-arm after a reboot, an app update, or a clock/time-zone change. */
class BootReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                ReminderScheduler.fireDue(context)
            } finally {
                pending.finish()
            }
        }
    }
}

/** "Done" and "Snooze 1h" on a reminder notification. */
class ReminderActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val id = intent.getLongExtra(MainActivity.EXTRA_TASK_ID, -1)
        if (id < 0) return
        val pending = goAsync()
        CoroutineScope(Dispatchers.IO).launch {
            try {
                val core = Core.get(context)
                when (intent.action) {
                    ACTION_DONE -> core.setChecked(id, true)
                    ACTION_SNOOZE -> core.addReminder(id, LocalDateTime.now().plusHours(1).stamp())
                }
                NotificationManagerCompat.from(context).cancel(id.toInt())
                ReminderScheduler.reschedule(context)
                network.midnight.metis.widget.MetisWidgets.updateAll(context)
            } catch (e: Exception) {
                Log.w(TAG, "reminder action: ${e.message}")
            } finally {
                pending.finish()
            }
        }
    }

    companion object {
        const val ACTION_DONE = "network.midnight.metis.REMINDER_DONE"
        const val ACTION_SNOOZE = "network.midnight.metis.REMINDER_SNOOZE"
    }
}

/** The periodic safety net. */
class ReminderWorker(context: Context, params: WorkerParameters) : CoroutineWorker(context, params) {
    override suspend fun doWork(): Result {
        ReminderScheduler.fireDue(applicationContext)
        return Result.success()
    }
}
