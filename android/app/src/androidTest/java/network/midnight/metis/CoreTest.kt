package network.midnight.metis

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.metis_ffi.QuickAddRequest
import uniffi.metis_ffi.metisVersion
import uniffi.metis_ffi.parseQuickAdd

/** The Rust core, loaded through JNA on a real device or emulator. */
@RunWith(AndroidJUnit4::class)
class CoreTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun loadsTheNativeLibrary() {
        assertTrue(metisVersion().isNotEmpty())
        val p = parseQuickAdd("Pay rent tomorrow 9am p1 #Home @bills", true)
        assertEquals("Pay rent", p.content)
        assertEquals(1, p.priority)
        assertEquals("09:00", p.dueTime)
        assertEquals("Home", p.project)
        assertEquals(listOf("bills"), p.labels)
    }

    @Test
    fun opensTheDatabaseInAppStorageAndAddsATask() {
        val core = Core.get(context)
        val id = core.quickAdd(
            QuickAddRequest(
                text = "Instrumented task @android", description = "", projectId = null, sectionId = null,
                parentId = null, view = "today", labelId = null, priority = null, due = null, dueTime = null,
                deadline = null, pinned = false, labelIds = emptyList(), reminderAt = null,
            ),
        )
        val task = core.task(id)!!.task
        assertEquals("Instrumented task", task.content)
        assertEquals(core.today(), task.due)
        assertEquals(listOf("android"), task.labelNames)
        assertTrue(java.io.File(context.filesDir, "data/metis.db").exists())
        assertTrue(core.view("today").any { g -> g.tasks.any { it.id == id } })
        core.deleteTask(id)
    }
}
