package network.midnight.metis.widget

import android.content.Context
import android.content.Intent
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.action.clickable
import androidx.glance.appwidget.CheckBox
import androidx.glance.appwidget.CheckboxDefaults
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.lazy.LazyColumn
import androidx.glance.appwidget.lazy.items
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.color.ColorProvider
import androidx.glance.layout.Alignment
import androidx.glance.layout.Column
import androidx.glance.layout.Row
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.fillMaxWidth
import androidx.glance.layout.padding
import androidx.glance.layout.width
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import network.midnight.metis.Core
import network.midnight.metis.MainActivity
import network.midnight.metis.reminders.ReminderScheduler
import uniffi.metis_ffi.HabitWeek
import uniffi.metis_ffi.TaskRecord

/** Midnight Mono, following the launcher's light/dark mode. */
private object W {
    val bg = ColorProvider(day = Color(0xFFFFFFFF), night = Color(0xFF111111))
    val text = ColorProvider(day = Color(0xFF0A0A0A), night = Color(0xFFF2F2F2))
    val muted = ColorProvider(day = Color(0xFF5E5E5E), night = Color(0xFFA3A3A3))
    val danger = ColorProvider(day = Color(0xFF000000), night = Color(0xFFFFFFFF))
}

private val TaskKey = ActionParameters.Key<Long>("task")
private val HabitKey = ActionParameters.Key<Long>("habit")
private val DayKey = ActionParameters.Key<String>("day")

/** Refresh every Metis widget (after any change in the app or a notification). */
object MetisWidgets {
    suspend fun updateAll(context: Context) {
        runCatching { TodayWidget().updateAll(context) }
        runCatching { HabitsWidget().updateAll(context) }
    }
}

@Composable
private fun Header(title: String, context: Context, addTask: Boolean) {
    Row(GlanceModifier.fillMaxWidth().padding(bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(
            title,
            style = TextStyle(color = W.text, fontSize = 16.sp, fontWeight = FontWeight.Bold),
            modifier = GlanceModifier.defaultWeight().clickable(actionStartActivity(Intent(context, MainActivity::class.java))),
        )
        if (addTask) {
            Text(
                "+",
                style = TextStyle(color = W.text, fontSize = 22.sp, fontWeight = FontWeight.Bold),
                modifier = GlanceModifier.padding(horizontal = 8.dp).clickable(
                    actionStartActivity(Intent(context, MainActivity::class.java).setAction(MainActivity.ACTION_NEW_TASK)),
                ),
            )
        }
    }
}

/** Today: overdue and today's tasks, tick to complete, tap to open. */
class TodayWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val tasks = withContext(Dispatchers.IO) {
            runCatching { Core.get(context).view("today").flatMap { it.tasks } }.getOrDefault(emptyList())
        }
        provideContent { TodayContent(context, tasks) }
    }
}

@Composable
private fun TodayContent(context: Context, tasks: List<TaskRecord>) {
    Column(GlanceModifier.fillMaxSize().background(W.bg).cornerRadius(18.dp).padding(12.dp)) {
        Header("Today", context, addTask = true)
        if (tasks.isEmpty()) {
            Text("Nothing due today", style = TextStyle(color = W.muted, fontSize = 13.sp))
        } else {
            LazyColumn {
                items(tasks, itemId = { it.id }) { t ->
                    Row(GlanceModifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                        CheckBox(
                            checked = false,
                            onCheckedChange = actionRunCallback<CompleteTaskAction>(actionParametersOf(TaskKey to t.id)),
                            colors = CheckboxDefaults.colors(checkedColor = W.text, uncheckedColor = W.muted),
                        )
                        Text(
                            t.content,
                            maxLines = 1,
                            style = TextStyle(color = if (t.overdue) W.danger else W.text, fontSize = 14.sp),
                            modifier = GlanceModifier.defaultWeight().clickable(
                                actionStartActivity(
                                    Intent(context, MainActivity::class.java)
                                        .setAction(MainActivity.ACTION_OPEN_TASK)
                                        .putExtra(MainActivity.EXTRA_TASK_ID, t.id),
                                ),
                            ),
                        )
                    }
                }
            }
        }
    }
}

class CompleteTaskAction : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val id = parameters[TaskKey] ?: return
        withContext(Dispatchers.IO) {
            Core.get(context).setChecked(id, true)
            ReminderScheduler.reschedule(context)
        }
        MetisWidgets.updateAll(context)
    }
}

class TodayWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = TodayWidget()
}

/** Habits: today's tick for each habit, and the week's count. */
class HabitsWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val week = withContext(Dispatchers.IO) { runCatching { Core.get(context).habitWeek(0) }.getOrNull() }
        provideContent { HabitsContent(context, week) }
    }
}

@Composable
private fun HabitsContent(context: Context, week: HabitWeek?) {
    Column(GlanceModifier.fillMaxSize().background(W.bg).cornerRadius(18.dp).padding(12.dp)) {
        Header("Habits", context, addTask = false)
        val todayIx = week?.days?.indexOf(week.today) ?: -1
        if (week == null || week.habits.isEmpty() || todayIx < 0) {
            Text("No habits yet", style = TextStyle(color = W.muted, fontSize = 13.sp))
        } else {
            LazyColumn {
                items(week.habits, itemId = { it.id }) { h ->
                    Row(GlanceModifier.fillMaxWidth().padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                        CheckBox(
                            checked = h.checks.getOrElse(todayIx) { false },
                            onCheckedChange = actionRunCallback<ToggleHabitAction>(actionParametersOf(HabitKey to h.id, DayKey to week.today)),
                            colors = CheckboxDefaults.colors(checkedColor = W.text, uncheckedColor = W.muted),
                        )
                        Text(
                            (if (h.emoji.isNotEmpty()) h.emoji + " " else "") + h.name,
                            maxLines = 1,
                            style = TextStyle(color = W.text, fontSize = 14.sp),
                            modifier = GlanceModifier.defaultWeight(),
                        )
                        Spacer(GlanceModifier.width(6.dp))
                        Text("${h.count}/${h.weeklyTarget}", style = TextStyle(color = if (h.met) W.text else W.muted, fontSize = 13.sp))
                    }
                }
            }
        }
    }
}

class ToggleHabitAction : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val id = parameters[HabitKey] ?: return
        val day = parameters[DayKey] ?: return
        withContext(Dispatchers.IO) { runCatching { Core.get(context).toggleHabitDay(id, day) } }
        MetisWidgets.updateAll(context)
    }
}

class HabitsWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = HabitsWidget()
}
