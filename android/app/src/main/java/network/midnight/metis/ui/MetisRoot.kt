package network.midnight.metis.ui

import android.Manifest
import android.net.Uri
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material3.FloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffold
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteType
import androidx.compose.material3.NavigationBarItemDefaults
import androidx.compose.material3.NavigationRailItemDefaults
import androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteItemColors
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.navigation.NavHostController
import androidx.navigation.NavType
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import androidx.navigation.navArgument
import network.midnight.metis.Launch
import network.midnight.metis.ui.screens.BrowseScreen
import network.midnight.metis.ui.screens.HabitsScreen
import network.midnight.metis.ui.screens.LabelsScreen
import network.midnight.metis.ui.screens.QuickAddSheet
import network.midnight.metis.ui.screens.SearchScreen
import network.midnight.metis.ui.screens.SettingsScreen
import network.midnight.metis.ui.screens.StatsScreen
import network.midnight.metis.ui.screens.TaskDetailScreen
import network.midnight.metis.ui.screens.TaskListScreen
import network.midnight.metis.ui.screens.TaskSource
import network.midnight.metis.ui.screens.VerifyProofScreen
import network.midnight.metis.ui.theme.Metis

/** The bottom-bar destinations (UX doc §2). */
private enum class Top(val route: String, val label: String, val icon: String) {
    Today("today", "Today", "star"),
    Inbox("inbox", "Inbox", "inbox"),
    Habits("habits", "Habits", "target"),
    Activity("activity", "Activity", "flame"),
    Browse("browse", "Browse", "folder"),
}

object Routes {
    fun view(v: String) = "view/$v"
    fun project(id: Long) = "project/$id"
    fun label(id: Long) = "label/$id"
    fun task(id: Long) = "task/$id"
    const val LABELS = "labels"
    const val SEARCH = "search"
    const val SETTINGS = "settings"
    const val STATS = "stats"
    const val VIEWS = "views"
    const val ARCHIVED = "archived"
    const val MIDNIGHT = "midnight"
    const val STAKES = "stakes"
    const val GIT_SYNC = "git-sync"
    fun verify(uri: Uri?) = if (uri == null) "verify" else "verify?uri=${Uri.encode(uri.toString())}"
}

@Composable
fun MetisRoot(vm: MetisViewModel, launch: Launch?, onLaunchHandled: () -> Unit) {
    val nav = rememberNavController()
    val snackbar = remember { SnackbarHostState() }
    val quickAdd by vm.quickAdd.collectAsState()
    val loadError by vm.loadError.collectAsState()
    val settings by vm.settings.collectAsState()
    val colors = Metis.colors

    // Reminders need the notification permission on Android 13+.
    val notifications = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {}
    LaunchedEffect(Unit) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }

    LaunchedEffect(Unit) {
        vm.messages.collect { m ->
            val result = snackbar.showSnackbar(
                m.text,
                actionLabel = if (m.undo != null) "Undo" else null,
                duration = SnackbarDuration.Short,
                withDismissAction = m.undo == null,
            )
            if (result == SnackbarResult.ActionPerformed) m.undo?.let { vm.runUndo(it) }
        }
    }

    var inviteText by androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf<String?>(null) }

    // Open the home view once, when settings are known (Settings → Home view).
    var homeShown by androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf(false) }
    LaunchedEffect(settings?.homeView) {
        val home = settings?.homeView ?: return@LaunchedEffect
        if (homeShown || launch != null) return@LaunchedEffect
        homeShown = true
        when {
            home == "today" -> Unit
            home == "inbox" || home == "habits" -> nav.goTop(home)
            home.startsWith("project:") -> home.removePrefix("project:").toLongOrNull()?.let { nav.navigate(Routes.project(it)) }
            else -> nav.navigate(Routes.view(home))
        }
    }

    LaunchedEffect(launch) {
        when (launch) {
            is Launch.QuickAdd -> vm.openQuickAdd(QuickAddContext(text = launch.text))
            is Launch.OpenTask -> nav.navigate(Routes.task(launch.id))
            is Launch.VerifyProof -> nav.navigate(Routes.verify(launch.uri))
            is Launch.ImportBackup -> nav.navigate(Routes.SETTINGS)
            is Launch.Invite -> inviteText = launch.json
            null -> return@LaunchedEffect
        }
        onLaunchHandled()
    }

    if (loadError != null) {
        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            EmptyState("shield-check", "Metis couldn't open its database", loadError.orEmpty())
        }
        return
    }

    val entry by nav.currentBackStackEntryAsState()
    val route = entry?.destination?.route ?: Top.Today.route
    // The tab is the top-level screen under the current one, so it stays
    // highlighted in a project or a task opened from it.
    var lastTop by androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf(Top.Today.route) }
    val currentTop = Top.entries.firstOrNull { it.route == route }
    LaunchedEffect(currentTop) {
        if (currentTop != null) lastTop = currentTop.route
    }
    val selected = currentTop ?: Top.entries.firstOrNull { it.route == lastTop }
    val clock = settings?.clockFormat ?: "H24"

    val itemColors = NavigationSuiteDefaults.itemColors(
        navigationBarItemColors = NavigationBarItemDefaults.colors(
            selectedIconColor = colors.text, selectedTextColor = colors.text,
            indicatorColor = colors.tile, unselectedIconColor = colors.textMuted, unselectedTextColor = colors.textMuted,
        ),
        navigationRailItemColors = NavigationRailItemDefaults.colors(
            selectedIconColor = colors.text, selectedTextColor = colors.text,
            indicatorColor = colors.tile, unselectedIconColor = colors.textMuted, unselectedTextColor = colors.textMuted,
        ),
    )

    NavigationSuiteScaffold(
        navigationSuiteItems = {
            Top.entries.forEach { top ->
                val isSelected = selected == top
                item(
                    selected = isSelected,
                    onClick = {
                        // Tapping the current tab again goes back to its top.
                        if (isSelected && route != top.route) nav.popBackStack(top.route, inclusive = false)
                        else nav.goTop(top.route)
                    },
                    icon = { MetisIcon(top.icon, null, tint = if (isSelected) colors.text else colors.textMuted) },
                    label = { Text(top.label) },
                    colors = itemColors,
                )
            }
        },
        navigationSuiteColors = NavigationSuiteDefaults.colors(
            navigationBarContainerColor = colors.panel,
            navigationRailContainerColor = colors.panel,
        ),
        containerColor = colors.background,
        layoutType = if (route.startsWith("task/")) {
            NavigationSuiteType.None
        } else {
            androidx.compose.material3.adaptive.navigationsuite.NavigationSuiteScaffoldDefaults.calculateFromAdaptiveInfo(
                androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2(),
            )
        },
    ) {
        Scaffold(
            containerColor = colors.background,
            // Each screen draws its own top bar and handles the status bar.
            contentWindowInsets = WindowInsets(0),
            snackbarHost = { SnackbarHost(snackbar) },
            floatingActionButton = {
                if (showFab(route)) {
                    FloatingActionButton(
                        onClick = { vm.openQuickAdd(quickAddContextFor(entry?.arguments, route, vm)) },
                        containerColor = colors.accent,
                        contentColor = colors.onAccent,
                        shape = MaterialTheme.shapes.extraLarge,
                    ) { Icon(Icons.Filled.Add, "Add task") }
                }
            },
        ) { innerPadding ->
          androidx.compose.foundation.layout.BoxWithConstraints(Modifier.fillMaxSize().padding(innerPadding)) {
            // Wide screens (>= 840dp, tablets and unfolded foldables): Task
            // Details opens in a pane beside the list, as on the desktop.
            val wide = maxWidth >= 840.dp
            var paneTask by androidx.compose.runtime.saveable.rememberSaveable { androidx.compose.runtime.mutableStateOf<Long?>(null) }
            val openTask: (Long) -> Unit = { id -> if (wide) paneTask = id else nav.navigate(Routes.task(id)) }
            androidx.compose.runtime.CompositionLocalProvider(LocalOpenTask provides openTask) {
            androidx.compose.foundation.layout.Row(Modifier.fillMaxSize()) {
            NavHost(nav, startDestination = Top.Today.route, modifier = Modifier.weight(1f)) {
                composable(Top.Today.route) { TaskListScreen(vm, nav, TaskSource.View("today"), clock, topLevel = true) }
                composable(Top.Inbox.route) { TaskListScreen(vm, nav, TaskSource.View("inbox"), clock, topLevel = true) }
                composable(Top.Habits.route) { HabitsScreen(vm) }
                composable(Top.Browse.route) { BrowseScreen(vm, nav) }
                composable(Top.Activity.route) { network.midnight.metis.ui.screens.ActivityScreen(vm, nav) }
                composable("view/{view}", listOf(navArgument("view") { type = NavType.StringType })) {
                    TaskListScreen(vm, nav, TaskSource.View(it.arguments?.getString("view") ?: "today"), clock)
                }
                composable("project/{id}", listOf(navArgument("id") { type = NavType.LongType })) {
                    TaskListScreen(vm, nav, TaskSource.Project(it.arguments?.getLong("id") ?: 0), clock)
                }
                composable("label/{id}", listOf(navArgument("id") { type = NavType.LongType })) {
                    TaskListScreen(vm, nav, TaskSource.Label(it.arguments?.getLong("id") ?: 0), clock)
                }
                composable("task/{id}", listOf(navArgument("id") { type = NavType.LongType })) {
                    TaskDetailScreen(vm, nav, it.arguments?.getLong("id") ?: 0, clock)
                }
                composable(Routes.LABELS) { LabelsScreen(vm, nav) }
                composable(Routes.SEARCH) { SearchScreen(vm, nav, clock) }
                composable(Routes.SETTINGS) { SettingsScreen(vm, nav) }
                composable(Routes.STATS) { StatsScreen(vm, nav) }
                composable(Routes.VIEWS) { network.midnight.metis.ui.screens.ViewsScreen(vm, nav) }
                composable(Routes.ARCHIVED) { network.midnight.metis.ui.screens.ArchivedScreen(vm, nav) }
                composable(Routes.MIDNIGHT) { network.midnight.metis.ui.screens.MidnightScreen(vm, nav) }
                composable(Routes.STAKES) { network.midnight.metis.ui.screens.StakesScreen(vm, nav) }
                composable(Routes.GIT_SYNC) { network.midnight.metis.ui.screens.GitSyncScreen(vm, nav) }
                composable(
                    "verify?uri={uri}",
                    listOf(navArgument("uri") { type = NavType.StringType; nullable = true; defaultValue = null }),
                ) {
                    VerifyProofScreen(vm, nav, it.arguments?.getString("uri")?.let(Uri::parse))
                }
            }
            if (wide) {
                androidx.compose.material3.VerticalDivider(color = colors.borderVariant)
                Box(Modifier.width(420.dp).fillMaxHeight()) {
                    val id = paneTask
                    if (id != null) {
                        androidx.compose.runtime.key(id) {
                            TaskDetailScreen(vm, nav, id, clock, onClose = { paneTask = null })
                        }
                    } else {
                        EmptyState("circle-check", "No task selected", "Pick a task to see its details here.", Modifier.align(Alignment.Center))
                    }
                }
            }
            }
            }
          }
        }
    }

    inviteText?.let { text ->
        network.midnight.metis.ui.screens.JoinTeamDialog(vm, text, onDismiss = { inviteText = null })
    }

    quickAdd?.let { ctx ->
        QuickAddSheet(vm, ctx, onDismiss = { vm.closeQuickAdd() })
    }
}

private fun showFab(route: String): Boolean =
    route == "today" || route == "inbox" || route == "browse" ||
        route.startsWith("view/") || route.startsWith("project/") || route.startsWith("label/")

private fun quickAddContextFor(args: android.os.Bundle?, route: String, vm: MetisViewModel): QuickAddContext = when {
    route == "today" -> QuickAddContext(view = "today")
    route == "inbox" -> QuickAddContext(projectId = vm.shell.value.inboxId)
    route.startsWith("view/") -> QuickAddContext(view = args?.getString("view"))
    route.startsWith("project/") -> QuickAddContext(projectId = args?.getLong("id"))
    route.startsWith("label/") -> QuickAddContext(labelId = args?.getLong("id"))
    else -> QuickAddContext()
}

/** Switch bottom-bar tab, keeping one copy of each on the back stack. */
fun NavHostController.goTop(route: String) {
    navigate(route) {
        popUpTo(graph.startDestinationId) { saveState = true }
        launchSingleTop = true
        restoreState = true
    }
}
