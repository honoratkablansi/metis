package network.midnight.metis.ui

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import network.midnight.metis.Core
import network.midnight.metis.reminders.ReminderScheduler
import uniffi.metis_ffi.LabelRecord
import uniffi.metis_ffi.MetisCore
import uniffi.metis_ffi.MetisException
import uniffi.metis_ffi.ProjectRecord
import uniffi.metis_ffi.SettingsRecord
import uniffi.metis_ffi.ViewCount

/** Where Quick Add was opened from; decides the new task's defaults. */
data class QuickAddContext(
    val projectId: Long? = null,
    val sectionId: Long? = null,
    val parentId: Long? = null,
    val view: String? = null,
    val labelId: Long? = null,
    val text: String = "",
)

/** A message for the snackbar, optionally with an undo. */
data class UiMessage(val text: String, val undo: ((MetisCore) -> Unit)? = null)

/** What every screen shares: settings, sidebar data, and a revision. */
data class Shell(
    val projects: List<ProjectRecord> = emptyList(),
    val labels: List<LabelRecord> = emptyList(),
    val counts: Map<String, ViewCount> = emptyMap(),
    val inboxId: Long = 0,
)

class MetisViewModel(app: Application) : AndroidViewModel(app) {
    private val _settings = MutableStateFlow<SettingsRecord?>(null)
    val settings: StateFlow<SettingsRecord?> = _settings.asStateFlow()

    private val _shell = MutableStateFlow(Shell())
    val shell: StateFlow<Shell> = _shell.asStateFlow()

    /** Bumped after every change; screens reload their data when it moves. */
    private val _revision = MutableStateFlow(0)
    val revision: StateFlow<Int> = _revision.asStateFlow()

    private val _quickAdd = MutableStateFlow<QuickAddContext?>(null)
    val quickAdd: StateFlow<QuickAddContext?> = _quickAdd.asStateFlow()

    private val _loadError = MutableStateFlow<String?>(null)
    val loadError: StateFlow<String?> = _loadError.asStateFlow()

    private val messageChannel = Channel<UiMessage>(Channel.BUFFERED)
    val messages = messageChannel.receiveAsFlow()

    init {
        viewModelScope.launch {
            try {
                val s = core { it.settings() }
                _settings.value = s
                reloadShell()
                withContext(Dispatchers.IO) { ReminderScheduler.reschedule(getApplication()) }
            } catch (e: Throwable) {
                _loadError.value = e.message ?: e.toString()
            }
        }
    }

    suspend fun <T> core(block: (MetisCore) -> T): T = Core.io(getApplication(), block)

    private suspend fun reloadShell() {
        _shell.value = core { c ->
            Shell(
                projects = c.projects(false),
                labels = c.labels(),
                counts = c.viewCounts().associateBy { it.view },
                inboxId = c.inboxId(),
            )
        }
    }

    /** Run a change, then refresh everything that shows data. */
    fun mutate(
        success: String? = null,
        undo: ((MetisCore) -> Unit)? = null,
        then: (suspend () -> Unit)? = null,
        block: (MetisCore) -> Unit,
    ) {
        viewModelScope.launch {
            try {
                core(block)
                changed()
                success?.let { messageChannel.send(UiMessage(it, undo)) }
                then?.invoke()
            } catch (e: MetisException) {
                messageChannel.send(UiMessage(e.message ?: "Something went wrong"))
            } catch (e: Exception) {
                messageChannel.send(UiMessage(e.message ?: e.toString()))
            }
        }
    }

    fun runUndo(undo: (MetisCore) -> Unit) {
        viewModelScope.launch {
            try {
                core(undo)
                changed()
            } catch (e: Exception) {
                messageChannel.send(UiMessage(e.message ?: e.toString()))
            }
        }
    }

    suspend fun changed() {
        reloadShell()
        _revision.value++
        withContext(Dispatchers.IO) { ReminderScheduler.reschedule(getApplication()) }
        network.midnight.metis.widget.MetisWidgets.updateAll(getApplication())
    }

    fun refresh() {
        viewModelScope.launch { changed() }
    }

    fun viewModelScopeLaunch(block: suspend () -> Unit) {
        viewModelScope.launch { block() }
    }

    fun say(text: String) {
        viewModelScope.launch { messageChannel.send(UiMessage(text)) }
    }

    /** Complete or reopen a task. "Undo after completing" adds an Undo. */
    fun toggleChecked(id: Long, checked: Boolean, title: String) {
        val withUndo = _settings.value?.completeWithUndo == true
        mutate(
            success = if (checked) "Completed “$title”" else null,
            undo = if (checked && withUndo) { c -> c.setChecked(id, false) } else null,
        ) { it.setChecked(id, checked) }
    }

    fun deleteTask(id: Long, title: String) {
        mutate(success = "Deleted “$title”") { it.deleteTask(id) }
    }

    fun openQuickAdd(context: QuickAddContext) {
        _quickAdd.value = context
    }

    fun closeQuickAdd() {
        _quickAdd.value = null
    }

    fun updateSettings(transform: (SettingsRecord) -> SettingsRecord) {
        val current = _settings.value ?: return
        val next = transform(current)
        _settings.value = next
        mutate { it.updateSettings(next) }
    }
}
