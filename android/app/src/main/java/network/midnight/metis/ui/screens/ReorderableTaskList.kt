package network.midnight.metis.ui.screens

import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import network.midnight.metis.ui.Dates
import network.midnight.metis.ui.GroupHeader
import network.midnight.metis.ui.ListPadding
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.ui.Routes
import network.midnight.metis.ui.SwipeTaskRow
import network.midnight.metis.ui.theme.Metis
import sh.calvin.reorderable.ReorderableItem
import sh.calvin.reorderable.rememberReorderableLazyListState
import uniffi.metis_ffi.TaskGroup
import uniffi.metis_ffi.TaskRecord

/** A row of a project's list: a section header or a task. */
private sealed interface Entry {
    val key: String

    data class Header(val sectionId: Long?, val title: String, val count: Int) : Entry {
        override val key get() = "h-$sectionId"
    }

    data class Task(val task: TaskRecord) : Entry {
        override val key get() = "t-${task.id}"
    }
}

/**
 * A project's tasks with long-press drag to reorder, as on the desktop. A
 * task dropped under another section's header moves to that section. The
 * move is saved when the drag ends (`move_task`: the section, and the task
 * it now comes before).
 */
@Composable
fun ReorderableTaskList(
    vm: MetisViewModel,
    nav: NavHostController,
    projectId: Long,
    groups: List<TaskGroup>,
    clock: String,
    collapsed: Set<Long>,
    onCollapse: (Long) -> Unit,
    sectionMenu: @Composable (TaskGroup) -> Unit,
) {
    val openTask = network.midnight.metis.ui.LocalOpenTask.current
    val colors = Metis.colors
    val entries = remember(groups, collapsed) {
        mutableStateListOf<Entry>().apply {
            groups.forEach { g ->
                if (g.sectionId != null) add(Entry.Header(g.sectionId, g.title, g.tasks.count { !it.checked }))
                if (g.sectionId == null || g.sectionId !in collapsed) g.tasks.forEach { add(Entry.Task(it)) }
            }
        }
    }
    val listState = rememberLazyListState()
    val reorder = rememberReorderableLazyListState(listState) { from, to ->
        val f = entries.indexOfFirst { it.key == from.key }
        val t = entries.indexOfFirst { it.key == to.key }
        // Only tasks move, and nothing goes above the first (untitled) group.
        if (f >= 0 && t >= 0 && entries[f] is Entry.Task && !(t == 0 && entries[0] is Entry.Header)) {
            entries.add(t, entries.removeAt(f))
        }
    }

    fun commit(taskId: Long) {
        val ix = entries.indexOfFirst { it is Entry.Task && it.task.id == taskId }
        if (ix < 0) return
        val section = (entries.subList(0, ix).lastOrNull { it is Entry.Header } as Entry.Header?)?.sectionId
        val before = (entries.getOrNull(ix + 1) as? Entry.Task)?.task?.id
        val original = groups.firstOrNull { g -> g.tasks.any { it.id == taskId } }
        val oldBefore = original?.tasks?.let { ts -> ts.getOrNull(ts.indexOfFirst { it.id == taskId } + 1)?.id }
        if (original?.sectionId == section && oldBefore == before) return
        vm.mutate { it.moveTask(taskId, projectId, section, before) }
    }

    /** For TalkBack: move one place up or down without dragging. */
    fun nudge(taskId: Long, delta: Int) {
        val ix = entries.indexOfFirst { it is Entry.Task && it.task.id == taskId }
        val target = ix + delta
        if (ix < 0 || target < 0 || target >= entries.size) return
        if (target == 0 && entries[0] is Entry.Header) return
        entries.add(target, entries.removeAt(ix))
        commit(taskId)
    }

    LazyColumn(Modifier.fillMaxSize(), state = listState, contentPadding = ListPadding) {
        items(entries, key = { it.key }) { entry ->
            when (entry) {
                is Entry.Header -> {
                    val group = groups.first { it.sectionId == entry.sectionId }
                    ReorderableItem(reorder, key = entry.key, enabled = false) {
                        GroupHeader(entry.title, entry.count) {
                            val id = entry.sectionId!!
                            IconButton(onClick = { onCollapse(id) }) {
                                Icon(
                                    if (id in collapsed) Icons.Filled.ExpandMore else Icons.Filled.ExpandLess,
                                    if (id in collapsed) "Expand ${entry.title}" else "Collapse ${entry.title}",
                                    tint = colors.textMuted,
                                )
                            }
                            sectionMenu(group)
                        }
                    }
                }
                is Entry.Task -> ReorderableItem(reorder, key = entry.key) { dragging ->
                    val task = entry.task
                    androidx.compose.foundation.layout.Box(
                        Modifier
                            .then(if (dragging) Modifier.shadow(8.dp) else Modifier)
                            .longPressDraggableHandle(onDragStopped = { commit(task.id) })
                            .semantics {
                                customActions = listOf(
                                    CustomAccessibilityAction("Move up") { nudge(task.id, -1); true },
                                    CustomAccessibilityAction("Move down") { nudge(task.id, 1); true },
                                )
                            },
                    ) {
                        SwipeTaskRow(
                            task = task,
                            clock = clock,
                            onToggle = { vm.toggleChecked(task.id, !task.checked, task.content) },
                            onOpen = { openTask(task.id) },
                            onSwipeLeft = {
                                val tomorrow = Dates.iso(Dates.today().plusDays(1))
                                val before = task.due
                                vm.mutate(success = "Moved to tomorrow", undo = { it.setDue(task.id, before) }) { it.setDue(task.id, tomorrow) }
                            },
                            showProject = false,
                        )
                    }
                }
            }
        }
    }
}
