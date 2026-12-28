package network.midnight.metis.ui.screens

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.draganddrop.dragAndDropSource
import androidx.compose.foundation.draganddrop.dragAndDropTarget
import androidx.compose.ui.draganddrop.mimeTypes
import androidx.compose.ui.draganddrop.toAndroidDragEvent
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PageSize
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.outlined.ViewKanban
import androidx.compose.material.icons.automirrored.outlined.ViewList
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.EmptyState
import network.midnight.metis.ui.GroupHeader
import network.midnight.metis.ui.ListPadding
import network.midnight.metis.ui.MetisIcon
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.QuickAddContext
import network.midnight.metis.ui.QuickCaptureDock
import network.midnight.metis.ui.Routes
import network.midnight.metis.ui.ScheduledSplitTimeline
import network.midnight.metis.ui.SegmentedModeToggle
import network.midnight.metis.ui.TodayAgendaContent
import network.midnight.metis.ui.goTop
import network.midnight.metis.ui.SwipeTaskRow
import network.midnight.metis.ui.TaskCheckbox
import network.midnight.metis.ui.theme.Metis
import network.midnight.metis.ui.viewIcon
import java.time.LocalDate
import java.time.LocalTime
import uniffi.metis_ffi.DayCount
import uniffi.metis_ffi.ProjectRecord
import uniffi.metis_ffi.TaskGroup
import uniffi.metis_ffi.TaskRecord

/** What a task list shows. */
sealed interface TaskSource {
    data class View(val view: String) : TaskSource
    data class Project(val id: Long) : TaskSource
    data class Label(val id: Long) : TaskSource
}


private fun emptyText(view: String): Pair<String, String> = when (view) {
    "today" -> "Nothing due today" to "Enjoy the free time, or add a task with +."
    "inbox" -> "Inbox zero" to "New tasks land here unless you pick a project."
    "scheduled" -> "Nothing scheduled" to "Tasks with a future date show up here, by day."
    "pinboard" -> "No pinned tasks" to "Pin a task from its details to keep it here."
    "completed" -> "Nothing completed yet" to "Completed tasks are kept here."
    else -> "No tasks" to "Add one with the + button."
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TaskListScreen(vm: MetisViewModel, nav: NavHostController, source: TaskSource, clock: String, topLevel: Boolean = false) {
    val colors = Metis.colors
    val rev by vm.revision.collectAsState()
    val shell by vm.shell.collectAsState()
    var showCompleted by rememberSaveable { mutableStateOf(false) }
    var groups by remember { mutableStateOf<List<TaskGroup>?>(null) }
    var project by remember { mutableStateOf<ProjectRecord?>(null) }
    var strip by remember { mutableStateOf<List<DayCount>>(emptyList()) }
    var scheduledTasks by remember { mutableStateOf<List<TaskRecord>>(emptyList()) }
    var selectedTodayDate by remember { mutableStateOf(Dates.today()) }
    var scheduledMode by rememberSaveable { mutableStateOf(0) } // 0 = Timeline, 1 = List
    var menu by remember { mutableStateOf(false) }
    var editProject by remember { mutableStateOf(false) }
    var addSection by remember { mutableStateOf(false) }
    var addSubproject by remember { mutableStateOf(false) }
    var shareTeam by remember { mutableStateOf(false) }
    var members by remember { mutableStateOf(false) }
    var team by remember { mutableStateOf<uniffi.metis_ffi.TeamRecord?>(null) }
    var hasIdentity by remember { mutableStateOf(false) }
    val context = androidx.compose.ui.platform.LocalContext.current
    LaunchedEffect(source, rev) {
        if (source is TaskSource.Project) {
            val (t, id) = vm.core { c -> c.teamOfProject(source.id) to (c.teamIdentity() != null) }
            team = t
            hasIdentity = id
        }
    }
    var confirmDelete by remember { mutableStateOf(false) }
    val collapsed = remember { mutableStateOf(setOf<Long>()) }

    LaunchedEffect(source, rev, showCompleted) {
        val result = vm.core { c ->
            when (source) {
                is TaskSource.View -> Triple(c.view(source.view), null, null)
                is TaskSource.Project -> Triple(c.projectView(source.id, showCompleted), c.project(source.id), null)
                is TaskSource.Label -> Triple(c.labelView(source.id), null, null)
            }
        }
        groups = result.first
        project = result.second
        if (source is TaskSource.View && (source.view == "scheduled" || source.view == "today")) {
            val start = Dates.today().minusDays(1)
            strip = vm.core { it.dueCounts(Dates.iso(start), 14) }
            if (source.view == "today") {
                val sched = vm.core { it.view("scheduled") }
                scheduledTasks = sched.flatMap { it.tasks }
            }
        }
    }

    val title = when (source) {
        is TaskSource.View -> viewTitle(source.view)
        is TaskSource.Project -> project?.let { if (it.isInbox) "Inbox" else it.name } ?: ""
        is TaskSource.Label -> shell.labels.firstOrNull { it.id == source.id }?.let { "@" + it.name } ?: "Label"
    }
    val isBoard = project?.viewStyle == "board"
    val scroll = TopAppBarDefaults.pinnedScrollBehavior()

    Scaffold(
        containerColor = colors.background,
        modifier = Modifier.nestedScroll(scroll.nestedScrollConnection),
        topBar = {
            TopAppBar(
                scrollBehavior = scroll,
                colors = TopAppBarDefaults.topAppBarColors(containerColor = colors.background, scrolledContainerColor = colors.panel),
                navigationIcon = {
                    if (!topLevel) {
                        IconButton(onClick = { nav.popBackStack() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
                    }
                },
                title = {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        val icon = when (source) {
                            is TaskSource.View -> viewIcon(source.view)
                            is TaskSource.Project -> if (project?.isInbox == true) "inbox" else null
                            is TaskSource.Label -> "tag"
                        }
                        val emoji = project?.emoji.orEmpty()
                        if (emoji.isNotEmpty() && project?.isInbox != true) {
                            Text(emoji, style = MaterialTheme.typography.headlineSmall)
                            Spacer(Modifier.width(10.dp))
                        } else if (icon != null) {
                            MetisIcon(icon, null, size = 26.dp, tint = if (source is TaskSource.View) colors.filter(source.view) else colors.text)
                            Spacer(Modifier.width(10.dp))
                        }
                        Text(title, style = MaterialTheme.typography.headlineSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                },
                actions = {
                    if (topLevel && !(source is TaskSource.View && source.view == "today")) {
                        IconButton(onClick = { nav.navigate(Routes.SEARCH) }) { MetisIcon("search", "Search") }
                    }
                    if (source is TaskSource.View && source.view == "scheduled") {
                        SegmentedModeToggle(
                            options = listOf("Timeline", "List"),
                            selectedIndex = scheduledMode,
                            onSelect = { scheduledMode = it },
                            modifier = Modifier.padding(end = 8.dp),
                        )
                    }
                    if (source is TaskSource.Project && project != null) {
                        IconButton(onClick = { vm.mutate { it.setViewStyle(source.id, !isBoard) } }) {
                            Icon(if (isBoard) Icons.AutoMirrored.Outlined.ViewList else Icons.Outlined.ViewKanban, if (isBoard) "List view" else "Board view")
                        }
                        Box {
                            IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "More") }
                            DropdownMenu(menu, onDismissRequest = { menu = false }) {
                                DropdownMenuItem(text = { Text("Add section") }, onClick = { menu = false; addSection = true })
                                if (project?.isInbox == false) {
                                    DropdownMenuItem(text = { Text("Add sub-project") }, onClick = { menu = false; addSubproject = true })
                                    val t = team
                                    if (t == null) {
                                        DropdownMenuItem(text = { Text("Share with a team…") }, onClick = {
                                            menu = false
                                            if (hasIdentity) shareTeam = true else { vm.say("Set up Teams in Activity first"); nav.goTop("activity") }
                                        })
                                    } else {
                                        DropdownMenuItem(text = { Text("Invite someone…") }, onClick = {
                                            menu = false
                                            vm.viewModelScopeLaunch {
                                                runCatching { vm.core { it.teamInvite(t.id) } }
                                                    .onSuccess { shareInvite(context, t.name, it) }
                                                    .onFailure { vm.say(it.message ?: "Can't make an invite") }
                                            }
                                        })
                                        DropdownMenuItem(text = { Text("Team members") }, onClick = { menu = false; members = true })
                                        DropdownMenuItem(text = { Text("Sync team") }, onClick = {
                                            menu = false
                                            vm.mutate(success = "Team synced") { it.syncTeam(t.id) }
                                        })
                                    }
                                }
                                DropdownMenuItem(
                                    text = { Text(if (showCompleted) "Hide completed" else "Show completed") },
                                    onClick = { menu = false; showCompleted = !showCompleted },
                                )
                                if (project?.isInbox == false) {
                                    DropdownMenuItem(text = { Text("Edit project") }, onClick = { menu = false; editProject = true })
                                    DropdownMenuItem(
                                        text = { Text(if (project?.isFavorite == true) "Remove from favourites" else "Add to favourites") },
                                        onClick = { menu = false; val p = project!!; vm.mutate { it.setProjectFavorite(p.id, !p.isFavorite) } },
                                    )
                                    DropdownMenuItem(
                                        text = { Text("Archive") },
                                        onClick = {
                                            menu = false
                                            val p = project!!
                                            vm.mutate(success = "Archived “${p.name}”", undo = { it.setProjectArchived(p.id, false) }) { it.setProjectArchived(p.id, true) }
                                            nav.popBackStack()
                                        },
                                    )
                                    DropdownMenuItem(text = { Text("Delete", color = colors.danger) }, onClick = { menu = false; confirmDelete = true })
                                }
                            }
                        }
                    }
                },
            )
        },
    ) { padding ->
        val g = groups
        val isTodayView = source is TaskSource.View && source.view == "today"
        val isScheduledView = source is TaskSource.View && source.view == "scheduled"
        val showBottomDock = isTodayView || source is TaskSource.Project
        Box(Modifier.padding(padding).fillMaxSize()) {
            Column(Modifier.fillMaxSize()) {
                if (project != null && project!!.description.isNotBlank()) {
                    Text(
                        project!!.description,
                        style = MaterialTheme.typography.bodyMedium,
                        color = colors.textMuted,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                    )
                }
                if (source is TaskSource.Project) {
                    val subs = shell.projects.filter { it.parentId == source.id }
                    subs.forEach { sp ->
                        androidx.compose.foundation.layout.Row(
                            Modifier.fillMaxWidth().clickable { nav.navigate(Routes.project(sp.id)) }.padding(horizontal = 16.dp, vertical = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            if (sp.emoji.isNotEmpty()) Text(sp.emoji) else network.midnight.metis.ui.ColorDot(sp.color)
                            Spacer(Modifier.width(12.dp))
                            Text(sp.name, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
                            if (sp.openCount > 0) Text("${sp.openCount}", color = colors.textMuted, style = MaterialTheme.typography.labelLarge)
                        }
                    }
                }
                if (isScheduledView && scheduledMode == 1 && strip.isNotEmpty()) {
                    WeekStrip(strip)
                }
                val openTask = network.midnight.metis.ui.LocalOpenTask.current
                when {
                    g == null -> Unit
                    isTodayView -> {
                        val todayDate = Dates.today()
                        val todayAll = g.flatMap { it.tasks }
                        val overdue = todayAll.filter { it.overdue && !it.checked }
                        val todayItems = todayAll.filter { !it.overdue }
                        val dayItems = if (selectedTodayDate == todayDate) {
                            todayItems
                        } else {
                            val targetIso = Dates.iso(selectedTodayDate)
                            (todayAll + scheduledTasks).distinctBy { it.id }.filter { it.due == targetIso }
                        }
                        val countsMap = strip.mapNotNull { dc -> Dates.date(dc.date)?.let { it to dc.count } }.toMap()
                        TodayAgendaContent(
                            today = todayDate,
                            selectedDate = selectedTodayDate,
                            onSelectDate = { selectedTodayDate = it },
                            dayCounts = countsMap,
                            overdueTasks = overdue,
                            dayTasks = dayItems,
                            nowTime = LocalTime.now(),
                            clock = clock,
                            onToggle = { t -> vm.toggleChecked(t.id, !t.checked, t.content) },
                            onOpen = { t -> openTask(t.id) },
                        )
                    }
                    isScheduledView && scheduledMode == 0 -> {
                        val flatTasks = g.flatMap { it.tasks }
                        ScheduledSplitTimeline(
                            today = Dates.today(),
                            tasks = flatTasks,
                            dayCounts = strip,
                            onToggle = { t -> vm.toggleChecked(t.id, !t.checked, t.content) },
                            onOpen = { t -> openTask(t.id) },
                        )
                    }
                    g.all { it.tasks.isEmpty() } && (source !is TaskSource.Project || g.size <= 1) -> {
                        val (t, b) = when (source) {
                            is TaskSource.View -> emptyText(source.view)
                            is TaskSource.Project -> "No tasks yet" to "Add one below."
                            is TaskSource.Label -> "No open tasks with this label" to "Add the label to a task, or type @name in Quick Add."
                        }
                        EmptyState(if (source is TaskSource.View) viewIcon(source.view) else "list-checks", t, b)
                    }
                    // An empty "No section" column only takes room when there are sections.
                    isBoard && source is TaskSource.Project -> Board(vm, nav, source.id, g.filter { it.sectionId != null || it.tasks.isNotEmpty() || g.size == 1 }, clock)
                    source is TaskSource.Project || (source is TaskSource.View && source.view == "inbox") -> {
                        val pid = (source as? TaskSource.Project)?.id ?: shell.inboxId
                        ReorderableTaskList(vm, nav, pid, g, clock, collapsed.value, onCollapse = { id ->
                            collapsed.value = if (id in collapsed.value) collapsed.value - id else collapsed.value + id
                        }) { group -> SectionMenu(vm, pid, group) }
                    }
                    else -> TaskList(vm, nav, source, g, clock, collapsed.value, onCollapse = { id ->
                        collapsed.value = if (id in collapsed.value) collapsed.value - id else collapsed.value + id
                    })
                }
            }
            if (showBottomDock) {
                QuickCaptureDock(
                    placeholder = if (source is TaskSource.Project && project != null) {
                        "Quick add to ${project!!.name}…"
                    } else {
                        "Quick add task…"
                    },
                    onQuickAdd = {
                        vm.openQuickAdd(
                            when (source) {
                                is TaskSource.Project -> QuickAddContext(projectId = source.id)
                                is TaskSource.View -> QuickAddContext(view = source.view)
                                is TaskSource.Label -> QuickAddContext(labelId = source.id)
                            },
                        )
                    },
                    onSearch = { nav.navigate(Routes.SEARCH) },
                    modifier = Modifier.align(Alignment.BottomCenter),
                )
            }
        }
    }

    if (editProject && project != null) {
        ProjectDialog(vm, project, onDismiss = { editProject = false })
    }
    if (shareTeam && source is TaskSource.Project) {
        ShareProjectDialog(vm, source.id, onDismiss = { shareTeam = false })
    }
    if (members) team?.let { t -> TeamMembersDialog(vm, t.id, onDismiss = { members = false }) }
    if (addSubproject && source is TaskSource.Project) {
        ProjectDialog(vm, null, onDismiss = { addSubproject = false }, parentId = source.id)
    }
    if (addSection && source is TaskSource.Project) {
        TextPromptDialog("New section", "Section name", "", "Add", onDismiss = { addSection = false }) { name ->
            vm.mutate { it.addSection(source.id, name) }
            addSection = false
        }
    }
    if (confirmDelete && project != null) {
        ConfirmDialog(
            "Delete “${project!!.name}”?",
            "Its tasks, sections and habits' links are deleted too. This can't be undone.",
            "Delete",
            onDismiss = { confirmDelete = false },
        ) {
            val id = project!!.id
            confirmDelete = false
            vm.mutate(success = "Project deleted") { it.deleteProject(id) }
            nav.popBackStack()
        }
    }
}

@Composable
private fun TaskList(
    vm: MetisViewModel,
    nav: NavHostController,
    source: TaskSource,
    groups: List<TaskGroup>,
    clock: String,
    collapsed: Set<Long>,
    onCollapse: (Long) -> Unit,
) {
    val colors = Metis.colors
    val showProject = source !is TaskSource.Project && !(source is TaskSource.View && source.view == "inbox")
    LazyColumn(Modifier.fillMaxSize(), contentPadding = ListPadding) {
        groups.forEachIndexed { index, group ->
            val sectionId = group.sectionId
            if (group.title.isNotEmpty() || sectionId != null) {
                item(key = "h-$index-${group.title}") {
                    GroupHeader(group.title, group.tasks.count { !it.checked }) {
                        if (sectionId != null) {
                            IconButton(onClick = { onCollapse(sectionId) }) {
                                Icon(if (sectionId in collapsed) Icons.Filled.ExpandMore else Icons.Filled.ExpandLess, if (sectionId in collapsed) "Expand" else "Collapse", tint = colors.textMuted)
                            }
                            (source as? TaskSource.Project)?.let { SectionMenu(vm, it.id, group) }
                        }
                    }
                }
            }
            if (sectionId == null || sectionId !in collapsed) {
                items(group.tasks, key = { "t-${it.id}" }) { task ->
                    TaskItem(vm, nav, task, clock, showProject, source)
                }
            }
        }
    }
}

@Composable
private fun TaskItem(vm: MetisViewModel, nav: NavHostController, task: TaskRecord, clock: String, showProject: Boolean, source: TaskSource) {
    val openTask = network.midnight.metis.ui.LocalOpenTask.current
    val completedView = source is TaskSource.View && source.view == "completed"
    SwipeTaskRow(
        task = task,
        clock = clock,
        onToggle = { vm.toggleChecked(task.id, !task.checked, task.content) },
        onOpen = { openTask(task.id) },
        onSwipeLeft = {
            if (completedView) {
                vm.deleteTask(task.id, task.content)
            } else {
                val tomorrow = Dates.iso(Dates.today().plusDays(1))
                val before = task.due
                vm.mutate(success = "Moved to tomorrow", undo = { it.setDue(task.id, before) }) { it.setDue(task.id, tomorrow) }
            }
        },
        leftLabel = if (completedView) "Delete" else "Tomorrow",
        leftDeletes = completedView,
        showProject = showProject,
    )
}

/** Scheduled's two-week strip: open tasks per day. */
@Composable
private fun WeekStrip(days: List<DayCount>) {
    val colors = Metis.colors
    val today = Dates.iso(Dates.today())
    LazyRow(
        contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        items(days, key = { it.date }) { day ->
            val d = Dates.date(day.date)!!
            val isToday = day.date == today
            Column(
                Modifier
                    .width(48.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(if (isToday) colors.accent else colors.panel)
                    .padding(vertical = 8.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                val fg = if (isToday) colors.onAccent else colors.text
                Text(d.dayOfWeek.name.take(3).lowercase().replaceFirstChar { it.uppercase() }, style = MaterialTheme.typography.labelSmall, color = if (isToday) fg else colors.textMuted)
                Text("${d.dayOfMonth}", style = MaterialTheme.typography.titleMedium, color = fg)
                Text(if (day.count > 0) "${day.count}" else "·", style = MaterialTheme.typography.labelSmall, color = if (isToday) fg else colors.textMuted)
            }
        }
    }
}

/** Board view: one column per section, paged with a peek of the next. */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun Board(vm: MetisViewModel, nav: NavHostController, projectId: Long, groups: List<TaskGroup>, clock: String) {
    val colors = Metis.colors
    val pager = rememberPagerState { groups.size + 1 }
    HorizontalPager(
        state = pager,
        pageSize = PageSize.Fixed(300.dp),
        pageSpacing = 12.dp,
        contentPadding = PaddingValues(horizontal = 16.dp),
        modifier = Modifier.fillMaxSize(),
        verticalAlignment = Alignment.Top,
    ) { page ->
        if (page == groups.size) {
            var adding by remember { mutableStateOf(false) }
            Row(
                Modifier
                    .padding(top = 8.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .border(1.dp, colors.border, RoundedCornerShape(14.dp))
                    .clickable { adding = true }
                    .padding(16.dp)
                    .fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(Icons.Filled.Add, null, tint = colors.textMuted)
                Spacer(Modifier.width(8.dp))
                Text("Add section", color = colors.textMuted)
            }
            if (adding) {
                TextPromptDialog("New section", "Section name", "", "Add", onDismiss = { adding = false }) { name ->
                    vm.mutate { it.addSection(projectId, name) }
                    adding = false
                }
            }
            return@HorizontalPager
        }
        val group = groups[page]
        var hovering by remember { mutableStateOf(false) }
        // Cards are dragged with a long press (dragAndDropSource) and
        // dropped on any column; the move goes to the end of the column.
        val dropTarget = remember(group.sectionId) {
            object : androidx.compose.ui.draganddrop.DragAndDropTarget {
                override fun onEntered(event: androidx.compose.ui.draganddrop.DragAndDropEvent) { hovering = true }
                override fun onExited(event: androidx.compose.ui.draganddrop.DragAndDropEvent) { hovering = false }
                override fun onEnded(event: androidx.compose.ui.draganddrop.DragAndDropEvent) { hovering = false }
                override fun onDrop(event: androidx.compose.ui.draganddrop.DragAndDropEvent): Boolean {
                    hovering = false
                    val clip = event.toAndroidDragEvent().clipData ?: return false
                    val id = clip.getItemAt(0).text?.toString()?.removePrefix("metis-task:")?.toLongOrNull() ?: return false
                    vm.mutate { it.moveTask(id, projectId, group.sectionId, null) }
                    return true
                }
            }
        }
        Column(
            Modifier
                .fillMaxSize()
                .clip(RoundedCornerShape(14.dp))
                .background(if (hovering) colors.selected else colors.panel.copy(alpha = 0.55f))
                .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp))
                .dragAndDropTarget(
                    shouldStartDragAndDrop = { e -> e.mimeTypes().contains(android.content.ClipDescription.MIMETYPE_TEXT_PLAIN) },
                    target = dropTarget,
                ),
        ) {
            Box(Modifier.fillMaxWidth().height(2.dp).background(colors.accent.copy(alpha = 0.85f)))
            Row(Modifier.padding(horizontal = 10.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(7.dp).clip(androidx.compose.foundation.shape.CircleShape).background(colors.accent))
                Spacer(Modifier.width(8.dp))
                Text(group.title.ifEmpty { "No section" }, style = MaterialTheme.typography.titleSmall.copy(fontWeight = FontWeight.SemiBold))
                Spacer(Modifier.width(8.dp))
                Text("${group.tasks.count { !it.checked }}", style = MaterialTheme.typography.labelMedium, color = colors.textMuted)
            }
            LazyColumn(
                modifier = Modifier.padding(horizontal = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
                contentPadding = ListPadding,
            ) {
                items(group.tasks, key = { it.id }) { task ->
                    BoardCard(vm, nav, task, clock, groups, page)
                }
                item {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(10.dp))
                            .clickable { vm.openQuickAdd(QuickAddContext(projectId = projectId, sectionId = group.sectionId)) }
                            .padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Filled.Add, null, tint = colors.textMuted, modifier = Modifier.size(18.dp))
                        Spacer(Modifier.width(8.dp))
                        Text("Add task", color = colors.textMuted)
                    }
                }
            }
        }
    }
}

@Composable
private fun BoardCard(vm: MetisViewModel, nav: NavHostController, task: TaskRecord, clock: String, groups: List<TaskGroup>, page: Int) {
    val openTask = network.midnight.metis.ui.LocalOpenTask.current
    val colors = Metis.colors
    var menu by remember { mutableStateOf(false) }
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(colors.elevated)
            .border(1.dp, colors.borderVariant, RoundedCornerShape(14.dp))
            .dragAndDropSource { _ ->
                androidx.compose.ui.draganddrop.DragAndDropTransferData(
                    android.content.ClipData.newPlainText("Metis task", "metis-task:${task.id}"),
                )
            }
            .clickable { openTask(task.id) }
            .padding(end = 4.dp, bottom = 10.dp),
    ) {
        Row(verticalAlignment = Alignment.Top) {
            TaskCheckbox(task.checked, task.priority, { vm.toggleChecked(task.id, !task.checked, task.content) }, label = task.content)
            Text(
                task.content,
                style = MaterialTheme.typography.bodyLarge,
                modifier = Modifier.weight(1f).padding(top = 9.dp),
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
            Box {
                IconButton(onClick = { menu = true }) { Icon(Icons.Filled.MoreVert, "Move", tint = colors.textMuted) }
                DropdownMenu(menu, onDismissRequest = { menu = false }) {
                    groups.forEachIndexed { i, g ->
                        if (i != page) {
                            DropdownMenuItem(text = { Text("Move to ${g.title.ifEmpty { "No section" }}") }, onClick = {
                                menu = false
                                vm.mutate { it.moveTask(task.id, task.projectId, g.sectionId, null) }
                            })
                        }
                    }
                }
            }
        }
        if (task.description.isNotBlank()) {
            Text(
                task.description,
                style = MaterialTheme.typography.bodySmall,
                color = colors.textMuted,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(start = 40.dp, end = 12.dp),
            )
        }
        val chips = buildList {
            Dates.due(task.dueTime?.let { task.due } ?: task.due, task.dueTime, clock)?.let { add(it) }
            addAll(task.labelNames.take(2))
            if (task.labelNames.size > 2) add("+${task.labelNames.size - 2}")
            if (task.subtaskCount > 0) add("${task.subtaskDone}/${task.subtaskCount}")
        }
        if (chips.isNotEmpty()) {
            Row(Modifier.padding(start = 40.dp, top = 6.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                chips.forEach { chip ->
                    Text(
                        chip,
                        style = MaterialTheme.typography.labelMedium,
                        color = if (task.overdue && chip == chips.first()) colors.danger else colors.text,
                        modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(colors.tile).padding(horizontal = 8.dp, vertical = 3.dp),
                    )
                }
            }
        }
        if (task.subtaskCount > 0) {
            val ratio = (task.subtaskDone.toFloat() / task.subtaskCount.toFloat()).coerceIn(0f, 1f)
            Spacer(Modifier.height(8.dp))
            Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp).height(2.5.dp).clip(RoundedCornerShape(2.dp)).background(colors.borderVariant)) {
                Box(
                    Modifier
                        .fillMaxWidth(ratio)
                        .height(2.5.dp)
                        .background(if (task.subtaskDone == task.subtaskCount) colors.accent else colors.textMuted),
                )
            }
        }
    }
}

/** A section's ⋮ menu: add a task to it, rename, delete. */
@Composable
fun SectionMenu(vm: MetisViewModel, projectId: Long, group: TaskGroup) {
    val colors = Metis.colors
    val sectionId = group.sectionId ?: return
    var sectionMenu by remember { mutableStateOf(false) }
    var rename by remember { mutableStateOf(false) }
    var delete by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { sectionMenu = true }) { Icon(Icons.Filled.MoreVert, "${group.title} menu", tint = colors.textMuted) }
        DropdownMenu(sectionMenu, onDismissRequest = { sectionMenu = false }) {
            DropdownMenuItem(text = { Text("Add task") }, onClick = {
                sectionMenu = false
                vm.openQuickAdd(QuickAddContext(projectId = projectId, sectionId = sectionId))
            })
            DropdownMenuItem(text = { Text("Rename") }, onClick = { sectionMenu = false; rename = true })
            DropdownMenuItem(text = { Text("Delete", color = colors.danger) }, onClick = { sectionMenu = false; delete = true })
        }
    }
    if (rename) {
        TextPromptDialog("Rename section", "Section name", group.title, "Rename", onDismiss = { rename = false }) { name ->
            vm.mutate { it.renameSection(sectionId, name) }
            rename = false
        }
    }
    if (delete) {
        ConfirmDialog("Delete “${group.title}”?", "The section and its ${group.tasks.size} tasks are deleted.", "Delete", onDismiss = { delete = false }) {
            delete = false
            vm.mutate(success = "Section deleted") { it.deleteSection(sectionId) }
        }
    }
}
