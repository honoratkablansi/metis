package network.midnight.metis

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.GroupHeader
import network.midnight.metis.ui.PropertyTile
import network.midnight.metis.ui.TaskCheckbox
import network.midnight.metis.ui.TaskRow
import network.midnight.metis.ui.theme.Appearance
import network.midnight.metis.ui.theme.Metis
import network.midnight.metis.ui.theme.MetisTheme
import network.midnight.metis.ui.theme.StyleSet
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import uniffi.metis_ffi.TaskRecord
import java.time.LocalDate

/**
 * Golden screenshots of the shared components in every style set, light
 * and dark. They're compared with app/src/test/snapshots by
 * `verifyRoborazziDebug`; re-record with `recordRoborazziDebug` after an
 * intended change, and look at the new images before committing them.
 */
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
// A plain Application: MetisApp schedules WorkManager jobs, which a JVM test has no use for.
@Config(qualifiers = "w400dp-h900dp-xhdpi", application = android.app.Application::class)
class GoldenTest {
    @get:Rule
    val rule = createComposeRule()

    private val today = LocalDate.now()

    private fun task(id: Long, content: String, priority: Int, due: LocalDate?, time: String? = null, labels: List<String> = emptyList(), checked: Boolean = false, subtasks: Int = 0, done: Int = 0, pinned: Boolean = false) = TaskRecord(
        id = id, projectId = 1, projectName = "Meet Metis", projectColor = "blue", projectEmoji = "",
        sectionId = null, parentId = null, content = content, description = if (id % 2 == 0L) "notes" else "",
        priority = priority, due = due?.toString(), dueTime = time, deadline = null, pinned = pinned, checked = checked,
        completedAt = null, addedAt = "2026-11-30", labelIds = emptyList(), labelNames = labels,
        subtaskCount = subtasks, subtaskDone = done, hasReminder = id == 3L, overdue = due != null && due < today && !checked,
    )

    private fun shoot(set: StyleSet, appearance: Appearance) {
        rule.setContent {
            MetisTheme(set, appearance, followSystem = false, accent = "Blue") {
                val c = Metis.colors
                Column(Modifier.background(c.background).fillMaxWidth()) {
                    GroupHeader("Overdue", 1)
                    TaskRow(task(1, "Add labels to your tasks!", 1, today.minusDays(1), labels = listOf("home", "work")), "H24", {}, {})
                    GroupHeader("Today", 3)
                    TaskRow(task(2, "Tap this task", 2, today, "09:30"), "H24", {}, {})
                    TaskRow(task(3, "Review the week", 3, today, subtasks = 3, done = 1, pinned = true), "H24", {}, {})
                    TaskRow(task(4, "Done already", 4, today, checked = true), "H24", {}, {})
                    Row(Modifier.padding(16.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        PropertyTile("calendar", "Date", "Today, 14:00", {}, Modifier.weight(1f))
                        PropertyTile("flag", "Priority", "Priority 1", {}, Modifier.weight(1f))
                    }
                    Row(Modifier.padding(horizontal = 12.dp)) {
                        (1..4).forEach { TaskCheckbox(false, it, {}) }
                        (1..4).forEach { TaskCheckbox(true, it, {}) }
                    }
                    EmptyState("star", "Nothing due today", "Enjoy the free time, or add a task with +.")
                }
            }
        }
        rule.onRoot().captureRoboImage("src/test/snapshots/components-${set.id.lowercase()}-${appearance.id.lowercase()}.png")
    }

    @Test fun monoLight() = shoot(StyleSet.Mono, Appearance.Light)
    @Test fun monoDark() = shoot(StyleSet.Mono, Appearance.Dark)
    @Test fun electricLight() = shoot(StyleSet.Electric, Appearance.Light)
    @Test fun electricDark() = shoot(StyleSet.Electric, Appearance.Dark)
    @Test fun duskLight() = shoot(StyleSet.Dusk, Appearance.Light)
    @Test fun duskDark() = shoot(StyleSet.Dusk, Appearance.Dark)
    @Test fun classicLight() = shoot(StyleSet.Classic, Appearance.Light)
    @Test fun classicDarkBlue() = shoot(StyleSet.Classic, Appearance.DarkBlue)
}
