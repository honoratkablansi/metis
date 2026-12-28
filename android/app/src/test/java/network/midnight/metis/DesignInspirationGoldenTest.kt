package network.midnight.metis

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.github.takahirom.roborazzi.captureRoboImage
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.HabitDotMatrixCard
import network.midnight.metis.ui.HabitsSplitTimeline
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.QuickCaptureDock
import network.midnight.metis.ui.ScheduledSplitTimeline
import network.midnight.metis.ui.SegmentedModeToggle
import network.midnight.metis.ui.TaskCheckbox
import network.midnight.metis.ui.TodayAgendaContent
import network.midnight.metis.ui.theme.Appearance
import network.midnight.metis.ui.theme.Metis
import network.midnight.metis.ui.theme.MetisTheme
import network.midnight.metis.ui.theme.StyleSet
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import uniffi.metis_ffi.DayCount
import uniffi.metis_ffi.HabitRow
import uniffi.metis_ffi.HabitWeek
import uniffi.metis_ffi.TaskRecord
import java.time.LocalDate
import java.time.LocalTime

/**
 * Full-screen golden captures of the redesigned Metis Android screens
 * (`design-inspiration.md`: Woday + Flowline + Zahra + Taskk).
 */
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(qualifiers = "w400dp-h860dp-xhdpi", application = android.app.Application::class)
class DesignInspirationGoldenTest {
    @get:Rule
    val rule = createComposeRule()

    private val today = LocalDate.of(2026, 12, 28)

    private fun sampleTask(
        id: Long,
        content: String,
        priority: Int,
        due: LocalDate?,
        time: String? = null,
        project: String = "Website Launch",
        labels: List<String> = emptyList(),
        checked: Boolean = false,
        subtasks: Int = 0,
        done: Int = 0,
        pinned: Boolean = false,
        desc: String = "",
    ) = TaskRecord(
        id = id,
        projectId = 2,
        projectName = project,
        projectColor = "blue",
        projectEmoji = "",
        sectionId = null,
        parentId = null,
        content = content,
        description = desc,
        priority = priority,
        due = due?.toString(),
        dueTime = time,
        deadline = null,
        pinned = pinned,
        checked = checked,
        completedAt = null,
        addedAt = "2026-12-20",
        labelIds = emptyList(),
        labelNames = labels,
        subtaskCount = subtasks,
        subtaskDone = done,
        hasReminder = time != null,
        overdue = due != null && due < today && !checked,
    )

    @Composable
    private fun ScreenHeader(icon: String, title: String, subtitle: String? = null, trailing: @Composable () -> Unit = {}) {
        val colors = Metis.colors
        Row(
            Modifier
                .fillMaxWidth()
                .background(colors.background)
                .padding(horizontal = 16.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            MetisIcon(icon, null, size = 24.dp, tint = colors.accent)
            Spacer(Modifier.width(10.dp))
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.headlineSmall, color = colors.text)
                if (subtitle != null) {
                    Text(subtitle, style = MaterialTheme.typography.labelMedium, color = colors.textMuted)
                }
            }
            trailing()
        }
    }

    private fun shootToday(set: StyleSet, appearance: Appearance, filename: String) {
        val overdue = listOf(
            sampleTask(1, "Renew TLS certs for relay node", 1, today.minusDays(2), project = "Infra", labels = listOf("ops")),
        )
        val dayTasks = listOf(
            sampleTask(2, "Weekly architecture sync with Ada", 2, today, "09:30", project = "Website Launch"),
            sampleTask(3, "Review Midnight proof schema", 1, today, "13:00", project = "Protocol", subtasks = 4, done = 3),
            sampleTask(4, "Sign off v0.22 release notes", 2, today, "15:00", project = "Website Launch", pinned = true),
            sampleTask(5, "Audit offline backup restore flow", 3, today, null, project = "Quality", subtasks = 3, done = 1),
            sampleTask(6, "Draft Q1 habit accountability rules", 4, today, null, project = "Personal"),
        )
        val counts = mapOf(
            today.minusDays(1) to 2,
            today to 5,
            today.plusDays(1) to 3,
            today.plusDays(2) to 2,
            today.plusDays(4) to 1,
        )
        rule.setContent {
            MetisTheme(set, appearance, followSystem = false, accent = "Blue") {
                val c = Metis.colors
                Box(Modifier.fillMaxSize().background(c.background)) {
                    Column(Modifier.fillMaxSize()) {
                        ScreenHeader("star", "Today", "Monday, Dec 28 · 5 tasks")
                        TodayAgendaContent(
                            today = today,
                            selectedDate = today,
                            onSelectDate = {},
                            dayCounts = counts,
                            overdueTasks = overdue,
                            dayTasks = dayTasks,
                            nowTime = LocalTime.of(14, 14),
                            clock = "H24",
                            onToggle = {},
                            onOpen = {},
                        )
                    }
                    QuickCaptureDock(
                        placeholder = "Quick add task…",
                        onQuickAdd = {},
                        onSearch = {},
                        modifier = Modifier.align(Alignment.BottomCenter),
                    )
                }
            }
        }
        rule.onRoot().captureRoboImage("src/test/snapshots/$filename")
    }

    @Test fun todayElectricDark() = shootToday(StyleSet.Electric, Appearance.Dark, "today-electric-dark.png")
    @Test fun todayMonoDark() = shootToday(StyleSet.Mono, Appearance.Dark, "today-mono-dark.png")

    @Test
    fun scheduledSplitTimelineElectricDark() {
        val tasks = listOf(
            sampleTask(1, "Renew TLS certs", 1, today.minusDays(1), "10:00", project = "Infra"),
            sampleTask(2, "Review Midnight proof", 1, today, "13:00", project = "Protocol"),
            sampleTask(3, "Sign off release notes", 2, today, "15:00", project = "Launch"),
            sampleTask(4, "Publish Android beta", 2, today.plusDays(1), "11:00", project = "Mobile"),
            sampleTask(5, "Team policy v3 vote", 1, today.plusDays(2), null, project = "Governance"),
            sampleTask(6, "Seal Dec habit week", 3, today.plusDays(3), "18:00", project = "Habits"),
            sampleTask(7, "Verify archive checksums", 3, today.plusDays(4), null, project = "Infra"),
        )
        val counts = (-1L..5L).map { offset ->
            val d = today.plusDays(offset)
            DayCount(Dates.iso(d), tasks.count { it.due == Dates.iso(d) })
        }
        rule.setContent {
            MetisTheme(StyleSet.Electric, Appearance.Dark, followSystem = false, accent = "Blue") {
                val c = Metis.colors
                Column(Modifier.fillMaxSize().background(c.background)) {
                    ScreenHeader("calendar-days", "Scheduled", "5-day split timeline") {
                        SegmentedModeToggle(listOf("Timeline", "List"), 0, {})
                    }
                    ScheduledSplitTimeline(
                        today = today,
                        tasks = tasks,
                        dayCounts = counts,
                        onToggle = {},
                        onOpen = {},
                    )
                }
            }
        }
        rule.onRoot().captureRoboImage("src/test/snapshots/scheduled-timeline-electric-dark.png")
    }

    private fun sampleHabitWeek(): Pair<HabitWeek, Map<Long, List<List<Boolean>>>> {
        val weekStart = LocalDate.of(2026, 12, 28) // Monday
        val days = (0L..6L).map { Dates.iso(weekStart.plusDays(it)) }
        val habits = listOf(
            HabitRow(1, "Deep work 90m", "", "blue", 5, 2L, "Website Launch", listOf(true, true, true, false, false, false, false), 3, false, 6, 9),
            HabitRow(2, "Evening run 5k", "", "green", 4, null, null, listOf(true, false, true, true, true, false, false), 4, true, 4, 8),
            HabitRow(3, "Zero inbox review", "", "charcoal", 7, null, null, listOf(true, true, false, false, false, false, false), 2, false, 3, 5),
        )
        val week = HabitWeek(
            start = Dates.iso(weekStart),
            days = days,
            today = Dates.iso(today.plusDays(2)),
            habits = habits,
            onTrack = 1,
            total = 3,
        )
        val history = mapOf(
            1L to listOf(
                listOf(true, true, false, true, true, true, false),
                listOf(true, true, true, true, false, true, false),
                listOf(true, true, true, true, true, false, false),
                habits[0].checks,
            ),
            2L to listOf(
                listOf(true, false, true, false, true, true, false),
                listOf(false, true, true, true, false, true, false),
                listOf(true, true, false, true, true, false, false),
                habits[1].checks,
            ),
            3L to listOf(
                listOf(true, true, true, true, true, true, true),
                listOf(true, true, true, false, true, true, true),
                listOf(true, true, true, true, true, true, false),
                habits[2].checks,
            ),
        )
        return week to history
    }

    @Test
    fun habitsDotMatrixMonoDark() {
        val (week, history) = sampleHabitWeek()
        rule.setContent {
            MetisTheme(StyleSet.Mono, Appearance.Dark, followSystem = false, accent = "Blue") {
                val c = Metis.colors
                Column(Modifier.fillMaxSize().background(c.background)) {
                    ScreenHeader("target", "Habits", "Dec 28 – Jan 3 · 1/3 on track") {
                        SegmentedModeToggle(listOf("Cards", "Timeline"), 0, {})
                    }
                    HorizontalDivider(color = c.borderVariant)
                    Spacer(Modifier.height(8.dp))
                    week.habits.forEach { h ->
                        HabitDotMatrixCard(
                            week = week,
                            h = h,
                            historyWeeks = history[h.id].orEmpty(),
                            onToggleDay = {},
                        )
                    }
                }
            }
        }
        rule.onRoot().captureRoboImage("src/test/snapshots/habits-dotmatrix-mono-dark.png")
    }

    @Test
    fun habitsTimelineElectricDark() {
        val (week, _) = sampleHabitWeek()
        rule.setContent {
            MetisTheme(StyleSet.Electric, Appearance.Dark, followSystem = false, accent = "Blue") {
                val c = Metis.colors
                Column(Modifier.fillMaxSize().background(c.background)) {
                    ScreenHeader("target", "Habits", "Dec 28 – Jan 3 · 5-day timeline") {
                        SegmentedModeToggle(listOf("Cards", "Timeline"), 1, {})
                    }
                    HabitsSplitTimeline(week = week, onToggleDay = { _, _ -> })
                }
            }
        }
        rule.onRoot().captureRoboImage("src/test/snapshots/habits-timeline-electric-dark.png")
    }

    @Test
    fun projectBoardMonoDark() {
        val cards = listOf(
            sampleTask(1, "Finalize Midnight proof export UI", 1, today, "15:00", labels = listOf("notarize", "ui"), subtasks = 4, done = 3, desc = "Ensure .metis-proof.json receipts verify offline."),
            sampleTask(2, "Add encrypted attachment download", 2, today.plusDays(1), null, labels = listOf("teams"), subtasks = 3, done = 3, desc = "64 KB encrypted blob verification via SHA-256."),
            sampleTask(3, "Update desktop & Android screenshots", 3, today.plusDays(2), null, labels = listOf("docs"), subtasks = 2, done = 1, desc = "Capture Midnight Mono and Electric themes."),
        )
        rule.setContent {
            MetisTheme(StyleSet.Mono, Appearance.Dark, followSystem = false, accent = "Blue") {
                val c = Metis.colors
                Box(Modifier.fillMaxSize().background(c.background)) {
                    Column(Modifier.fillMaxSize()) {
                        ScreenHeader("square-kanban", "Website Launch", "Policy v3 · 4 members · Board")
                        // Board column with hairline top accent & subtask progress bars
                        Column(
                            Modifier
                                .padding(horizontal = 16.dp)
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(14.dp))
                                .background(c.panel.copy(alpha = 0.65f))
                                .border(1.dp, c.borderVariant, RoundedCornerShape(14.dp)),
                        ) {
                            Box(Modifier.fillMaxWidth().height(2.dp).background(c.accent))
                            Row(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                                Box(Modifier.size(7.dp).clip(CircleShape).background(c.accent))
                                Spacer(Modifier.width(8.dp))
                                Text("In Progress", style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold), color = c.text)
                                Spacer(Modifier.width(8.dp))
                                Text("${cards.size}", style = MaterialTheme.typography.labelMedium, color = c.textMuted)
                            }
                            Column(Modifier.padding(horizontal = 10.dp, vertical = 4.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                                cards.forEach { task ->
                                    Column(
                                        Modifier
                                            .fillMaxWidth()
                                            .clip(RoundedCornerShape(12.dp))
                                            .background(c.elevated)
                                            .border(1.dp, c.borderVariant, RoundedCornerShape(12.dp))
                                            .padding(bottom = 10.dp),
                                    ) {
                                        Row(verticalAlignment = Alignment.Top, modifier = Modifier.padding(end = 10.dp)) {
                                            TaskCheckbox(task.checked, task.priority, {}, label = task.content)
                                            Column(Modifier.weight(1f).padding(top = 9.dp)) {
                                                Text(task.content, style = MaterialTheme.typography.bodyLarge, color = c.text, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                                Spacer(Modifier.height(2.dp))
                                                Text(task.description, style = MaterialTheme.typography.bodySmall, color = c.textMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                                Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                                    Dates.due(task.due, task.dueTime, "H24")?.let { due ->
                                                        Text(due, style = MaterialTheme.typography.labelMedium, color = c.text, modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(c.tile).padding(horizontal = 7.dp, vertical = 2.dp))
                                                    }
                                                    task.labelNames.take(1).forEach { lbl ->
                                                        Text(lbl, style = MaterialTheme.typography.labelMedium, color = c.textMuted, modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(c.tile).padding(horizontal = 7.dp, vertical = 2.dp))
                                                    }
                                                    Text("${task.subtaskDone}/${task.subtaskCount}", style = MaterialTheme.typography.labelMedium, color = c.textMuted, modifier = Modifier.clip(RoundedCornerShape(6.dp)).background(c.tile).padding(horizontal = 7.dp, vertical = 2.dp))
                                                }
                                            }
                                        }
                                        val ratio = task.subtaskDone.toFloat() / task.subtaskCount.toFloat()
                                        Spacer(Modifier.height(8.dp))
                                        Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp).height(2.5.dp).clip(RoundedCornerShape(2.dp)).background(c.borderVariant)) {
                                            Box(Modifier.fillMaxWidth(ratio).height(2.5.dp).background(if (task.subtaskDone == task.subtaskCount) c.accent else c.textMuted))
                                        }
                                    }
                                }
                            }
                            Spacer(Modifier.height(10.dp))
                        }
                    }
                    QuickCaptureDock(
                        placeholder = "Quick add to Website Launch…",
                        onQuickAdd = {},
                        onSearch = {},
                        modifier = Modifier.align(Alignment.BottomCenter),
                    )
                }
            }
        }
        rule.onRoot().captureRoboImage("src/test/snapshots/project-board-mono-dark.png")
    }
}
