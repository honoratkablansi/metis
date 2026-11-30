package network.midnight.metis

import android.app.NotificationManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import network.midnight.metis.reminders.ReminderScheduler
import network.midnight.metis.reminders.stamp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.metis_ffi.QuickAddRequest
import java.time.LocalDateTime

/** A due reminder becomes a notification with Done / Snooze, once. */
@RunWith(AndroidJUnit4::class)
class ReminderTest {
    @get:Rule
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)

    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun dueReminderIsNotifiedOnce() {
        val core = Core.get(context)
        val title = "Reminder test ${System.currentTimeMillis() % 100000}"
        val id = core.quickAdd(
            QuickAddRequest(
                text = title, description = "", projectId = null, sectionId = null, parentId = null,
                view = null, labelId = null, priority = null, due = null, dueTime = null, deadline = null,
                pinned = false, labelIds = emptyList(), reminderAt = LocalDateTime.now().minusMinutes(1).stamp(),
            ),
        )
        val nm = context.getSystemService(NotificationManager::class.java)
        try {
            ReminderScheduler.fireDue(context)
            val posted = nm.activeNotifications.filter { it.id == id.toInt() }
            assertEquals(1, posted.size)
            val n = posted.single().notification
            assertEquals(title, n.extras.getString(android.app.Notification.EXTRA_TITLE))
            assertEquals(listOf("Done", "Snooze 1h"), n.actions.map { it.title.toString() })
            assertTrue("marked as shown", core.task(id)!!.reminders.all { it.fired })
            // A second check doesn't notify again.
            nm.cancel(id.toInt())
            ReminderScheduler.fireDue(context)
            assertTrue(nm.activeNotifications.none { it.id == id.toInt() })
        } finally {
            nm.cancel(id.toInt())
            core.deleteTask(id)
        }
    }
}
