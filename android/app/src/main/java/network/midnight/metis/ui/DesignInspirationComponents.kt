package network.midnight.metis.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.CheckBox
import androidx.compose.material.icons.outlined.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import network.midnight.metis.ui.theme.Metis
import uniffi.metis_ffi.DayCount
import uniffi.metis_ffi.HabitRow
import uniffi.metis_ffi.HabitWeek
import uniffi.metis_ffi.TaskRecord
import java.time.LocalDate
import java.time.LocalTime

/**
 * Woday-inspired thumb-height docked quick capture + Quick Find bar:
 * `[☑ Quick add task… +] [🔍]`
 */
@Composable
fun QuickCaptureDock(
    placeholder: String = "Quick add task…",
    onQuickAdd: () -> Unit,
    onSearch: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Surface(
            modifier = Modifier.weight(1f),
            shape = RoundedCornerShape(24.dp),
            color = colors.elevated,
            shadowElevation = 4.dp,
        ) {
            Row(
                Modifier
                    .fillMaxWidth()
                    .border(1.dp, colors.border, RoundedCornerShape(24.dp))
                    .clickable(onClick = onQuickAdd)
                    .padding(start = 14.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    Icons.Outlined.CheckBox,
                    contentDescription = null,
                    modifier = Modifier.size(18.dp),
                    tint = colors.textMuted,
                )
                Spacer(Modifier.width(10.dp))
                Text(
                    text = placeholder,
                    style = MaterialTheme.typography.bodyMedium,
                    color = colors.textPlaceholder,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Box(
                    Modifier
                        .size(34.dp)
                        .clip(CircleShape)
                        .background(colors.accent)
                        .clickable(onClick = onQuickAdd),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(
                        Icons.Filled.Add,
                        contentDescription = "Quick add task",
                        modifier = Modifier.size(18.dp),
                        tint = colors.onAccent,
                    )
                }
            }
        }
        Surface(
            shape = RoundedCornerShape(24.dp),
            color = colors.elevated,
            shadowElevation = 4.dp,
        ) {
            Box(
                Modifier
                    .size(48.dp)
                    .border(1.dp, colors.border, RoundedCornerShape(24.dp))
                    .clickable(onClick = onSearch),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    Icons.Outlined.Search,
                    contentDescription = "Quick Find",
                    modifier = Modifier.size(20.dp),
                    tint = colors.text,
                )
            }
        }
    }
}

/**
 * Woday-inspired 7-day interactive horizontal date strip for Android `Today`.
 * Active date renders as a crisp squircle in Midnight Electric / Midnight Mono accent.
 */
@Composable
fun TodaySevenDayStrip(
    days: List<LocalDate>,
    selectedDate: LocalDate,
    today: LocalDate,
    counts: Map<LocalDate, Int>,
    onSelect: (LocalDate) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        days.forEach { d ->
            val isSelected = d == selectedDate
            val isToday = d == today
            val count = counts[d] ?: 0
            Column(
                modifier = Modifier
                    .weight(1f)
                    .clip(RoundedCornerShape(14.dp))
                    .background(
                        when {
                            isSelected -> colors.accent
                            isToday -> colors.selected
                            else -> Color.Transparent
                        },
                    )
                    .border(
                        width = if (isToday && !isSelected) 1.dp else 0.dp,
                        color = if (isToday && !isSelected) colors.accent else Color.Transparent,
                        shape = RoundedCornerShape(14.dp),
                    )
                    .clickable { onSelect(d) }
                    .padding(vertical = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    text = d.dayOfWeek.name.take(3).lowercase().replaceFirstChar { it.uppercase() },
                    style = MaterialTheme.typography.labelSmall,
                    color = if (isSelected) colors.onAccent.copy(alpha = 0.85f) else colors.textMuted,
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    text = "${d.dayOfMonth}",
                    style = MaterialTheme.typography.titleMedium.copy(
                        fontWeight = if (isSelected || isToday) FontWeight.Bold else FontWeight.Medium,
                    ),
                    color = when {
                        isSelected -> colors.onAccent
                        isToday -> colors.accent
                        else -> colors.text
                    },
                )
                Spacer(Modifier.height(4.dp))
                Box(
                    Modifier
                        .size(4.dp)
                        .clip(CircleShape)
                        .background(
                            when {
                                count <= 0 -> Color.Transparent
                                isSelected -> colors.onAccent
                                else -> colors.accent
                            },
                        ),
                )
            }
        }
    }
}

/**
 * Live current-time hairline marker for Android `Today` timed agenda (`Woday`).
 */
@Composable
fun NowTimeMarker(timeLabel: String, modifier: Modifier = Modifier) {
    val colors = Metis.colors
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .clip(RoundedCornerShape(6.dp))
                .background(colors.accent)
                .padding(horizontal = 7.dp, vertical = 2.dp),
        ) {
            Text(
                text = timeLabel,
                style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold, fontSize = 10.sp),
                color = colors.onAccent,
            )
        }
        Spacer(Modifier.width(6.dp))
        Box(Modifier.size(7.dp).clip(CircleShape).background(colors.accent))
        Box(Modifier.weight(1f).height(1.5.dp).background(colors.accent))
    }
}

/**
 * Complete Woday-inspired `Today` agenda body:
 * 7-day strip -> Overdue -> Timed tasks with live current-time hairline & NEXT badge -> Anytime fold.
 */
@Composable
fun TodayAgendaContent(
    today: LocalDate,
    selectedDate: LocalDate,
    onSelectDate: (LocalDate) -> Unit,
    dayCounts: Map<LocalDate, Int>,
    overdueTasks: List<TaskRecord>,
    dayTasks: List<TaskRecord>,
    nowTime: LocalTime,
    clock: String,
    onToggle: (TaskRecord) -> Unit,
    onOpen: (TaskRecord) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    var anytimeExpanded by remember { mutableStateOf(true) }
    val stripDays = remember(today) { (-1L..5L).map { today.plusDays(it) } }
    val timedTasks = remember(dayTasks) {
        dayTasks.filter { !it.dueTime.isNullOrBlank() }.sortedBy { Dates.time(it.dueTime) ?: LocalTime.MAX }
    }
    val anytimeTasks = remember(dayTasks) {
        dayTasks.filter { it.dueTime.isNullOrBlank() }
    }
    val nextTimedId = remember(timedTasks, nowTime, selectedDate, today) {
        if (selectedDate == today) {
            timedTasks.firstOrNull { t ->
                !t.checked && (Dates.time(t.dueTime)?.let { !it.isBefore(nowTime) } == true)
            }?.id
        } else {
            null
        }
    }
    val nowLabel = Dates.formatTime(nowTime, clock)

    Column(modifier.fillMaxSize()) {
        TodaySevenDayStrip(
            days = stripDays,
            selectedDate = selectedDate,
            today = today,
            counts = dayCounts,
            onSelect = onSelectDate,
        )
        HorizontalDivider(color = colors.borderVariant)
        LazyColumn(
            modifier = Modifier.weight(1f).fillMaxWidth(),
            contentPadding = PaddingValues(bottom = 100.dp),
        ) {
            if (selectedDate == today && overdueTasks.isNotEmpty()) {
                item(key = "hdr-overdue") {
                    GroupHeader("Overdue", overdueTasks.size)
                }
                items(overdueTasks, key = { "ov-${it.id}" }) { task ->
                    TaskRow(
                        task = task,
                        clock = clock,
                        onToggle = { onToggle(task) },
                        onOpen = { onOpen(task) },
                    )
                }
            }
            if (timedTasks.isNotEmpty()) {
                item(key = "hdr-timed") {
                    GroupHeader(
                        if (selectedDate == today) "Timed Schedule" else Dates.relative(selectedDate, today),
                        timedTasks.count { !it.checked },
                    )
                }
                var markerShown = false
                timedTasks.forEach { task ->
                    val tTime = Dates.time(task.dueTime)
                    if (selectedDate == today && !markerShown && tTime != null && !tTime.isBefore(nowTime)) {
                        markerShown = true
                        item(key = "now-marker") { NowTimeMarker(nowLabel) }
                    }
                    item(key = "tm-${task.id}") {
                        TimedAgendaRow(
                            task = task,
                            clock = clock,
                            isNext = task.id == nextTimedId,
                            onToggle = { onToggle(task) },
                            onOpen = { onOpen(task) },
                        )
                    }
                }
                if (selectedDate == today && !markerShown) {
                    item(key = "now-marker-end") { NowTimeMarker(nowLabel) }
                }
            } else if (selectedDate == today) {
                item(key = "now-marker-solo") { NowTimeMarker(nowLabel) }
            }
            if (anytimeTasks.isNotEmpty()) {
                item(key = "hdr-anytime") {
                    GroupHeader(
                        title = "Anytime",
                        count = anytimeTasks.count { !it.checked },
                        trailing = {
                            IconButton(onClick = { anytimeExpanded = !anytimeExpanded }) {
                                Icon(
                                    if (anytimeExpanded) Icons.Filled.ExpandLess else Icons.Filled.ExpandMore,
                                    contentDescription = if (anytimeExpanded) "Collapse Anytime" else "Expand Anytime",
                                    tint = colors.textMuted,
                                )
                            }
                        },
                    )
                }
                if (anytimeExpanded) {
                    items(anytimeTasks, key = { "any-${it.id}" }) { task ->
                        TaskRow(
                            task = task,
                            clock = clock,
                            onToggle = { onToggle(task) },
                            onOpen = { onOpen(task) },
                        )
                    }
                }
            }
            if (overdueTasks.isEmpty() && timedTasks.isEmpty() && anytimeTasks.isEmpty()) {
                item(key = "today-empty") {
                    EmptyState("star", "Nothing scheduled for ${Dates.relative(selectedDate, today)}", "Type a task in the quick capture dock below.")
                }
            }
        }
    }
}

@Composable
private fun TimedAgendaRow(
    task: TaskRecord,
    clock: String,
    isNext: Boolean,
    onToggle: () -> Unit,
    onOpen: () -> Unit,
) {
    val colors = Metis.colors
    val timeStr = Dates.time(task.dueTime)?.let { Dates.formatTime(it, clock) } ?: ""
    Row(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(if (isNext) colors.elevated else colors.panel)
            .border(
                width = 1.dp,
                color = if (isNext) colors.accent.copy(alpha = 0.7f) else colors.borderVariant,
                shape = RoundedCornerShape(12.dp),
            )
            .clickable(onClick = onOpen)
            .padding(start = 4.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TaskCheckbox(task.checked, task.priority, onToggle, label = task.content)
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    text = timeStr,
                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                    color = if (isNext) colors.accent else colors.textMuted,
                )
                if (isNext) {
                    Text(
                        text = "NEXT",
                        style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold, fontSize = 9.sp),
                        color = colors.onAccent,
                        modifier = Modifier
                            .clip(RoundedCornerShape(4.dp))
                            .background(colors.accent)
                            .padding(horizontal = 5.dp, vertical = 1.dp),
                    )
                }
                if (task.projectName.isNotEmpty()) {
                    Text(
                        text = "· ${task.projectName}",
                        style = MaterialTheme.typography.labelSmall,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Text(
                text = task.content,
                style = MaterialTheme.typography.bodyLarge,
                color = if (task.checked) colors.textMuted else colors.text,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

/**
 * Compact segmented mode pill (`Timeline` | `List`, or `Cards` | `Timeline`).
 */
@Composable
fun SegmentedModeToggle(
    options: List<String>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    Row(
        modifier = modifier
            .clip(RoundedCornerShape(10.dp))
            .background(colors.panel)
            .border(1.dp, colors.borderVariant, RoundedCornerShape(10.dp))
            .padding(2.dp),
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        options.forEachIndexed { ix, label ->
            val active = ix == selectedIndex
            Box(
                Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .background(if (active) colors.accent else Color.Transparent)
                    .clickable { onSelect(ix) }
                    .padding(horizontal = 10.dp, vertical = 5.dp),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelMedium.copy(
                        fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                    ),
                    color = if (active) colors.onAccent else colors.textMuted,
                )
            }
        }
    }
}

/**
 * Woday-inspired mobile split 5-day Timeline for Android `Scheduled`:
 * Pinned-left column of task titles with circular checkboxes beside a
 * scrollable 5-day grid crossed by a single vertical `Today` accent hairline.
 */
@Composable
fun ScheduledSplitTimeline(
    today: LocalDate,
    tasks: List<TaskRecord>,
    dayCounts: List<DayCount>,
    onToggle: (TaskRecord) -> Unit,
    onOpen: (TaskRecord) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    val days = remember(today) { (-1L..5L).map { today.plusDays(it) } } // 7 scrollable days, 5 visible at once
    val hScroll = rememberScrollState()
    val colWidth = 50.dp
    val pinnedWidth = 140.dp

    Column(modifier.fillMaxSize()) {
        // Header row: "Task" pinned left + scrollable day headers
        Row(
            Modifier
                .fillMaxWidth()
                .background(colors.panel)
                .border(0.5.dp, colors.borderVariant)
                .height(48.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                Modifier.width(pinnedWidth).padding(horizontal = 14.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                Text(
                    "TASK",
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold, letterSpacing = 0.8.sp),
                    color = colors.textMuted,
                )
            }
            Box(Modifier.width(1.dp).fillMaxHeight().background(colors.borderVariant))
            Row(Modifier.weight(1f).horizontalScroll(hScroll)) {
                days.forEach { d ->
                    val isToday = d == today
                    val c = dayCounts.firstOrNull { it.date == Dates.iso(d) }?.count ?: 0
                    Column(
                        Modifier
                            .width(colWidth)
                            .fillMaxHeight()
                            .background(if (isToday) colors.selected else Color.Transparent),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text(
                            d.dayOfWeek.name.take(3).lowercase().replaceFirstChar { it.uppercase() },
                            style = MaterialTheme.typography.labelSmall,
                            color = if (isToday) colors.accent else colors.textMuted,
                        )
                        Text(
                            "${d.dayOfMonth}" + if (c > 0) "·$c" else "",
                            style = MaterialTheme.typography.labelMedium.copy(
                                fontWeight = if (isToday) FontWeight.Bold else FontWeight.Medium,
                            ),
                            color = if (isToday) colors.accent else colors.text,
                        )
                    }
                }
            }
        }
        if (tasks.isEmpty()) {
            EmptyState("calendar-days", "Nothing scheduled", "Tasks with a date show up on the 5-day timeline.")
            return
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = ListPadding) {
            items(tasks, key = { "tl-${it.id}" }) { task ->
                val dueDate = Dates.date(task.due)
                Row(
                    Modifier
                        .fillMaxWidth()
                        .height(52.dp)
                        .clickable { onOpen(task) },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    // Pinned left task title + circular priority checkbox
                    Row(
                        Modifier.width(pinnedWidth).padding(start = 2.dp, end = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        TaskCheckbox(task.checked, task.priority, { onToggle(task) }, size = 18.dp, label = task.content)
                        Column(Modifier.weight(1f)) {
                            Text(
                                text = task.content,
                                style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                                color = if (task.checked) colors.textMuted else colors.text,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            if (task.projectName.isNotEmpty()) {
                                Text(
                                    text = task.projectName,
                                    style = MaterialTheme.typography.labelSmall.copy(fontSize = 10.sp),
                                    color = colors.textMuted,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                    Box(Modifier.width(1.dp).fillMaxHeight().background(colors.borderVariant))
                    // Scrollable 5-day grid cells with single vertical Today hairline
                    Row(Modifier.weight(1f).fillMaxHeight().horizontalScroll(hScroll)) {
                        days.forEach { d ->
                            val isToday = d == today
                            val matches = dueDate == d
                            Box(
                                Modifier
                                    .width(colWidth)
                                    .fillMaxHeight(),
                                contentAlignment = Alignment.Center,
                            ) {
                                // Subtle vertical gridline or prominent Today accent hairline
                                Box(
                                    Modifier
                                        .width(if (isToday) 2.dp else 0.5.dp)
                                        .fillMaxHeight()
                                        .background(
                                            if (isToday) colors.accent else colors.borderVariant.copy(alpha = 0.6f),
                                        ),
                                )
                                if (matches) {
                                    Box(
                                        Modifier
                                            .width(colWidth - 8.dp)
                                            .height(24.dp)
                                            .clip(RoundedCornerShape(7.dp))
                                            .background(
                                                when {
                                                    task.overdue -> colors.danger
                                                    isToday -> colors.accent
                                                    else -> colors.elevated
                                                },
                                            )
                                            .border(
                                                1.dp,
                                                when {
                                                    task.overdue -> colors.danger
                                                    isToday -> colors.accent
                                                    else -> colors.border
                                                },
                                                RoundedCornerShape(7.dp),
                                            ),
                                        contentAlignment = Alignment.Center,
                                    ) {
                                        Text(
                                            text = task.dueTime ?: "●",
                                            style = MaterialTheme.typography.labelSmall.copy(
                                                fontSize = 9.sp,
                                                fontWeight = FontWeight.Bold,
                                            ),
                                            color = if (task.overdue || isToday) colors.onAccent else colors.text,
                                            maxLines = 1,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
                HorizontalDivider(color = colors.borderVariant.copy(alpha = 0.55f))
            }
        }
    }
}

/**
 * Flowline + Zahra dot-matrix habit streak card:
 * Neutral elevated card with left edge indicator, 7 interactive day circles,
 * and a 4-week dot-matrix consistency heatmap.
 */
@Composable
fun HabitDotMatrixCard(
    week: HabitWeek,
    h: HabitRow,
    historyWeeks: List<List<Boolean>>,
    onToggleDay: (String) -> Unit,
    trailingMenu: @Composable () -> Unit = {},
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    val edgeColor = if (h.met) colors.accent else colors.border
    Row(
        modifier
            .padding(horizontal = 16.dp, vertical = 5.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.elevated)
            .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp)),
    ) {
        Box(Modifier.width(3.dp).height(166.dp).background(edgeColor))
        Column(
            Modifier
                .weight(1f)
                .padding(start = 12.dp, end = 6.dp, top = 8.dp, bottom = 12.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (h.emoji.isNotEmpty()) {
                    Text(h.emoji, style = MaterialTheme.typography.titleLarge)
                    Spacer(Modifier.width(10.dp))
                }
                Column(Modifier.weight(1f)) {
                    Text(
                        h.name,
                        style = MaterialTheme.typography.bodyLarge.copy(fontWeight = FontWeight.SemiBold),
                        color = colors.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        if (h.weeklyTarget >= 7) "Every day" else "${h.weeklyTarget}× a week",
                        style = MaterialTheme.typography.labelMedium,
                        color = colors.textMuted,
                    )
                }
                Text(
                    "${h.count}/${h.weeklyTarget}" + if (h.met) " ✓" else "",
                    style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.Bold),
                    color = if (h.met) colors.accent else colors.textMuted,
                )
                if (h.streak > 0) {
                    Spacer(Modifier.width(8.dp))
                    MetisIcon("flame", null, size = 14.dp, tint = colors.accent)
                    Text(" ${h.streak}w", style = MaterialTheme.typography.labelLarge, color = colors.text)
                }
                trailingMenu()
            }
            // Interactive 7-day check circles
            Row(
                Modifier.fillMaxWidth().padding(top = 8.dp, end = 8.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                week.days.forEachIndexed { i, day ->
                    val d = Dates.date(day)!!
                    val checked = h.checks.getOrElse(i) { false }
                    val future = day > week.today
                    val isToday = day == week.today
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(
                            d.dayOfWeek.name.take(1),
                            style = MaterialTheme.typography.labelSmall,
                            color = if (isToday) colors.accent else colors.textMuted,
                            fontWeight = if (isToday) FontWeight.Bold else FontWeight.Normal,
                        )
                        Spacer(Modifier.size(4.dp))
                        Box(
                            Modifier
                                .size(32.dp)
                                .clip(CircleShape)
                                .background(
                                    when {
                                        checked && isToday -> colors.accent
                                        checked -> colors.text
                                        else -> colors.background
                                    },
                                )
                                .border(
                                    if (isToday) 2.dp else 1.5.dp,
                                    when {
                                        isToday -> colors.accent
                                        future -> colors.textMuted.copy(alpha = 0.25f)
                                        checked -> colors.text
                                        else -> colors.textMuted.copy(alpha = 0.5f)
                                    },
                                    CircleShape,
                                )
                                .clickable(enabled = !future) { onToggleDay(day) }
                                .semantics {
                                    contentDescription = "${h.name}, ${d.dayOfWeek.name.lowercase()}: ${if (checked) "done" else "not done"}"
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            if (checked) {
                                Icon(
                                    Icons.Filled.Check,
                                    null,
                                    Modifier.size(16.dp),
                                    tint = if (isToday) colors.onAccent else colors.background,
                                )
                            }
                        }
                    }
                }
            }
            // Flowline 4-week Dot-Matrix Streak Heatmap strip
            if (historyWeeks.isNotEmpty()) {
                val totalHits = historyWeeks.sumOf { w -> w.count { it } }
                Column(
                    Modifier
                        .fillMaxWidth()
                        .padding(top = 10.dp, end = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            "${historyWeeks.size}-week dot heatmap",
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.textMuted,
                        )
                        Text(
                            "$totalHits check-ins",
                            style = MaterialTheme.typography.labelSmall,
                            color = colors.textMuted,
                        )
                    }
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        historyWeeks.forEachIndexed { wix, wk ->
                            val isCurrent = wix == historyWeeks.lastIndex
                            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                wk.forEach { hit ->
                                    Box(
                                        Modifier
                                            .size(6.dp)
                                            .clip(CircleShape)
                                            .background(
                                                when {
                                                    hit && isCurrent -> colors.accent
                                                    hit -> colors.text.copy(alpha = 0.72f)
                                                    else -> colors.borderVariant
                                                },
                                            ),
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/**
 * Woday-inspired mobile split 5-day Timeline mode for Android `Habits`:
 * Pinned-left habit titles beside a 5-day grid with a single vertical `Today` hairline.
 */
@Composable
fun HabitsSplitTimeline(
    week: HabitWeek,
    onToggleDay: (Long, String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = Metis.colors
    val hScroll = rememberScrollState()
    val colWidth = 48.dp
    val pinnedWidth = 148.dp

    Column(modifier.fillMaxSize()) {
        Row(
            Modifier
                .fillMaxWidth()
                .background(colors.panel)
                .border(0.5.dp, colors.borderVariant)
                .height(44.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.width(pinnedWidth).padding(horizontal = 14.dp)) {
                Text(
                    "HABIT",
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold, letterSpacing = 0.8.sp),
                    color = colors.textMuted,
                )
            }
            Box(Modifier.width(1.dp).fillMaxHeight().background(colors.borderVariant))
            Row(Modifier.weight(1f).horizontalScroll(hScroll)) {
                week.days.forEach { day ->
                    val d = Dates.date(day)!!
                    val isToday = day == week.today
                    Column(
                        Modifier
                            .width(colWidth)
                            .fillMaxHeight()
                            .background(if (isToday) colors.selected else Color.Transparent),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.Center,
                    ) {
                        Text(
                            d.dayOfWeek.name.take(3).lowercase().replaceFirstChar { it.uppercase() },
                            style = MaterialTheme.typography.labelSmall,
                            color = if (isToday) colors.accent else colors.textMuted,
                        )
                        Text(
                            "${d.dayOfMonth}",
                            style = MaterialTheme.typography.labelMedium.copy(
                                fontWeight = if (isToday) FontWeight.Bold else FontWeight.Medium,
                            ),
                            color = if (isToday) colors.accent else colors.text,
                        )
                    }
                }
            }
        }
        LazyColumn(Modifier.fillMaxSize(), contentPadding = ListPadding) {
            items(week.habits, key = { "htl-${it.id}" }) { h ->
                Row(
                    Modifier.fillMaxWidth().height(52.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(Modifier.width(pinnedWidth).padding(horizontal = 12.dp)) {
                        Text(
                            (if (h.emoji.isNotEmpty()) "${h.emoji} " else "") + h.name,
                            style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                            color = colors.text,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(
                            "${h.count}/${h.weeklyTarget}" + if (h.streak > 0) " · ${h.streak}w" else "",
                            style = MaterialTheme.typography.labelSmall,
                            color = if (h.met) colors.accent else colors.textMuted,
                        )
                    }
                    Box(Modifier.width(1.dp).fillMaxHeight().background(colors.borderVariant))
                    Row(Modifier.weight(1f).fillMaxHeight().horizontalScroll(hScroll)) {
                        week.days.forEachIndexed { i, day ->
                            val isToday = day == week.today
                            val future = day > week.today
                            val checked = h.checks.getOrElse(i) { false }
                            Box(
                                Modifier
                                    .width(colWidth)
                                    .fillMaxHeight()
                                    .clickable(enabled = !future) { onToggleDay(h.id, day) },
                                contentAlignment = Alignment.Center,
                            ) {
                                Box(
                                    Modifier
                                        .width(if (isToday) 2.dp else 0.5.dp)
                                        .fillMaxHeight()
                                        .background(
                                            if (isToday) colors.accent else colors.borderVariant.copy(alpha = 0.55f),
                                        ),
                                )
                                Box(
                                    Modifier
                                        .size(24.dp)
                                        .clip(CircleShape)
                                        .background(
                                            when {
                                                checked && isToday -> colors.accent
                                                checked -> colors.text
                                                else -> colors.background
                                            },
                                        )
                                        .border(
                                            1.5.dp,
                                            when {
                                                isToday -> colors.accent
                                                future -> colors.borderVariant
                                                checked -> colors.text
                                                else -> colors.textMuted.copy(alpha = 0.5f)
                                            },
                                            CircleShape,
                                        ),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    if (checked) {
                                        Icon(
                                            Icons.Filled.Check,
                                            null,
                                            Modifier.size(13.dp),
                                            tint = if (isToday) colors.onAccent else colors.background,
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
                HorizontalDivider(color = colors.borderVariant.copy(alpha = 0.55f))
            }
        }
    }
}
