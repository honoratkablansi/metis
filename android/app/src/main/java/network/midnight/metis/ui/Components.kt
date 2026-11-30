package network.midnight.metis.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.outlined.CalendarToday
import androidx.compose.material.icons.outlined.CheckCircle
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material.icons.outlined.Description
import androidx.compose.material.icons.outlined.Flag
import androidx.compose.material.icons.outlined.NotificationsNone
import androidx.compose.material.icons.outlined.PushPin
import androidx.compose.material.icons.outlined.Schedule
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.TaskRecord

/** The round task checkbox; its ring colour says the priority. */
@Composable
fun TaskCheckbox(checked: Boolean, priority: Int, onToggle: () -> Unit, modifier: Modifier = Modifier, size: Dp = 22.dp, label: String = "") {
    val colors = Metis.colors
    val ring = colors.priority(priority)
    val fill by animateColorAsState(if (checked) ring else Color.Transparent, label = "check")
    Box(
        modifier
            .size(40.dp)
            .clip(CircleShape)
            .clickable(role = Role.Checkbox, onClick = onToggle)
            .semantics {
                contentDescription = (if (checked) "Mark as not done" else "Complete") + if (label.isNotEmpty()) ": $label" else ""
            },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier
                .size(size)
                .clip(CircleShape)
                .background(if (priority in 1..3 && !checked) ring.copy(alpha = 0.12f) else fill)
                .border(if (priority in 1..3) 2.dp else 1.5.dp, ring, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Icon(Icons.Filled.Check, null, Modifier.size(size * 0.7f), tint = colors.background)
            }
        }
    }
}

/** A small inline fact under a task title: date, labels, subtasks. */
@Composable
fun MetaChip(text: String, icon: ImageVector? = null, color: Color = Metis.colors.textMuted) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        if (icon != null) {
            Icon(icon, null, Modifier.size(13.dp), tint = color)
            Spacer(Modifier.width(3.dp))
        }
        Text(text, style = MaterialTheme.typography.labelMedium, color = color, maxLines = 1)
    }
}

/** One task in a list: checkbox, title, and a line of facts. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun TaskRow(
    task: TaskRecord,
    clock: String,
    onToggle: () -> Unit,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
    showProject: Boolean = true,
    indent: Dp = 0.dp,
) {
    val colors = Metis.colors
    Row(
        modifier
            .fillMaxWidth()
            .background(colors.background)
            .clickable(onClick = onOpen)
            .padding(start = 4.dp + indent, end = 16.dp, top = 2.dp, bottom = 2.dp),
        verticalAlignment = Alignment.Top,
    ) {
        TaskCheckbox(task.checked, task.priority, onToggle, label = task.content)
        Column(Modifier.weight(1f).padding(top = 9.dp, bottom = 8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    task.content,
                    style = MaterialTheme.typography.bodyLarge,
                    color = if (task.checked) colors.textMuted else colors.text,
                    textDecoration = if (task.checked) TextDecoration.LineThrough else null,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (task.pinned) {
                    Spacer(Modifier.width(6.dp))
                    Icon(Icons.Outlined.PushPin, "Pinned", Modifier.size(14.dp), tint = colors.textMuted)
                }
            }
            val due = Dates.due(task.due, task.dueTime, clock)
            val hasMeta = due != null || task.labelNames.isNotEmpty() || task.subtaskCount > 0 ||
                task.description.isNotBlank() || task.hasReminder || task.deadline != null || showProject
            if (hasMeta) {
                FlowRow(
                    Modifier.padding(top = 3.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    if (due != null) {
                        val c = when {
                            task.overdue -> colors.danger
                            Dates.date(task.due) == Dates.today() -> colors.filter("today")
                            else -> colors.textMuted
                        }
                        MetaChip(due, Icons.Outlined.CalendarToday, c)
                    }
                    if (task.deadline != null) {
                        MetaChip(Dates.relative(Dates.date(task.deadline)!!), Icons.Outlined.Flag)
                    }
                    if (task.subtaskCount > 0) {
                        MetaChip("${task.subtaskDone}/${task.subtaskCount}", Icons.Outlined.CheckCircle)
                    }
                    if (task.description.isNotBlank()) {
                        Icon(Icons.Outlined.Description, "Has a description", Modifier.size(13.dp), tint = colors.textMuted)
                    }
                    if (task.hasReminder) {
                        Icon(Icons.Outlined.NotificationsNone, "Has a reminder", Modifier.size(13.dp), tint = colors.textMuted)
                    }
                    task.labelNames.forEach { MetaChip(it, color = colors.textMuted) }
                }
            }
        }
        if (showProject && task.projectName.isNotEmpty()) {
            Text(
                (if (task.projectEmoji.isNotEmpty()) task.projectEmoji + " " else "") + task.projectName,
                style = MaterialTheme.typography.labelMedium,
                color = colors.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 11.dp, start = 8.dp).width(96.dp),
            )
        }
    }
}

/**
 * A task row with the UX doc's swipes: right completes, left reschedules
 * to tomorrow (or deletes, when [leftDeletes]).
 */
@Composable
fun SwipeTaskRow(
    task: TaskRecord,
    clock: String,
    onToggle: () -> Unit,
    onOpen: () -> Unit,
    onSwipeLeft: () -> Unit,
    leftLabel: String = "Tomorrow",
    leftDeletes: Boolean = false,
    showProject: Boolean = true,
    indent: Dp = 0.dp,
) {
    val colors = Metis.colors
    val state = rememberSwipeToDismissBoxState()
    LaunchedEffect(state.currentValue) {
        when (state.currentValue) {
            SwipeToDismissBoxValue.StartToEnd -> { onToggle(); state.snapTo(SwipeToDismissBoxValue.Settled) }
            SwipeToDismissBoxValue.EndToStart -> { onSwipeLeft(); state.snapTo(SwipeToDismissBoxValue.Settled) }
            SwipeToDismissBoxValue.Settled -> Unit
        }
    }
    SwipeToDismissBox(
        state = state,
        backgroundContent = {
            val toRight = state.dismissDirection == SwipeToDismissBoxValue.StartToEnd
            val bg = if (toRight) colors.accent else if (leftDeletes) colors.danger else colors.tile
            val fg = if (toRight || leftDeletes) colors.onAccent else colors.text
            Row(
                Modifier.fillMaxSize().background(bg).padding(horizontal = 20.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = if (toRight) Arrangement.Start else Arrangement.End,
            ) {
                val icon = if (toRight) Icons.Filled.Check else if (leftDeletes) Icons.Outlined.Delete else Icons.Outlined.Schedule
                Icon(icon, null, tint = fg)
                Spacer(Modifier.width(8.dp))
                Text(if (toRight) (if (task.checked) "Undo" else "Done") else leftLabel, color = fg, style = MaterialTheme.typography.labelLarge)
            }
        },
    ) {
        TaskRow(task, clock, onToggle, onOpen, showProject = showProject, indent = indent)
    }
}

@Composable
fun GroupHeader(title: String, count: Int, modifier: Modifier = Modifier, trailing: @Composable (() -> Unit)? = null) {
    val colors = Metis.colors
    Column(modifier.fillMaxWidth().background(colors.background)) {
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 18.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(title, style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold), color = colors.text)
            if (count > 0) {
                Spacer(Modifier.width(8.dp))
                Text("$count", style = MaterialTheme.typography.labelMedium, color = colors.textMuted)
            }
            Spacer(Modifier.weight(1f))
            trailing?.invoke()
        }
        HorizontalDivider(Modifier.padding(horizontal = 16.dp), color = colors.borderVariant)
    }
}

/** Empty-state message with the view's icon. */
@Composable
fun EmptyState(icon: String, title: String, body: String, modifier: Modifier = Modifier) {
    val colors = Metis.colors
    Column(
        modifier.fillMaxWidth().padding(horizontal = 40.dp, vertical = 64.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        MetisIcon(icon, null, tint = colors.textMuted, size = 48.dp)
        Spacer(Modifier.size(16.dp))
        Text(title, style = MaterialTheme.typography.titleMedium, color = colors.text)
        Spacer(Modifier.size(6.dp))
        Text(body, style = MaterialTheme.typography.bodyMedium, color = colors.textMuted, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
    }
}

/** A coloured dot for a project or label. */
@Composable
fun ColorDot(name: String, modifier: Modifier = Modifier, size: Dp = 10.dp) {
    Box(modifier.size(size).clip(CircleShape).background(Metis.colors.item(name)))
}

/** A rounded property tile (Task Details' grid, Settings' choices). */
@Composable
fun PropertyTile(
    icon: String,
    title: String,
    value: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    highlight: Color? = null,
) {
    val colors = Metis.colors
    Row(
        modifier
            .clip(RoundedCornerShape(14.dp))
            .background(highlight ?: colors.panel)
            .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        MetisIcon(icon, null, size = 20.dp, tint = colors.text)
        Spacer(Modifier.width(10.dp))
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.labelLarge, color = colors.text, maxLines = 1)
            Text(value, style = MaterialTheme.typography.labelMedium.copy(fontSize = 12.sp), color = colors.textMuted, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

val ListPadding = PaddingValues(bottom = 96.dp)

/**
 * Opens a task: Task Details as its own screen on phones, in the pane beside
 * the list on wide screens (MetisRoot decides).
 */
val LocalOpenTask = androidx.compose.runtime.staticCompositionLocalOf<(Long) -> Unit> { {} }
