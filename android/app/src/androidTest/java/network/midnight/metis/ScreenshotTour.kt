package network.midnight.metis

import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.lifecycle.ViewModelProvider
import network.midnight.metis.ui.MetisViewModel
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performScrollToNode
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.metis_ffi.HabitDraftRecord
import java.time.LocalDate

/**
 * Not a check: walks the main screens in each style set and saves
 * screenshots to /data/local/tmp/metis-shots for review
 * (`adb pull /data/local/tmp/metis-shots`).
 * Run on its own: `-Pandroid.testInstrumentationRunnerArguments.class=network.midnight.metis.ScreenshotTour`.
 */
private const val DIR = "/data/local/tmp/metis-shots"

@RunWith(AndroidJUnit4::class)
class ScreenshotTour {
    // Granted before the activity starts, so the permission dialog doesn't
    // cover the app.
    @get:Rule(order = 0)
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)

    @get:Rule(order = 1)
    val rule = createAndroidComposeRule<MainActivity>()

    private val instrumentation = InstrumentationRegistry.getInstrumentation()
    private val context = instrumentation.targetContext

    private fun shot(name: String) {
        rule.waitForIdle()
        Thread.sleep(1200)
        // The test APK and the app are uninstalled after the run, so files
        // go to the shell's /data/local/tmp (adb pull /data/local/tmp/metis-shots).
        shell("mkdir -p $DIR")
        shell("screencap -p $DIR/$name.png")
    }

    private fun shell(cmd: String) {
        instrumentation.uiAutomation.executeShellCommand(cmd).close()
        Thread.sleep(300)
    }

    private fun waitFor(text: String) {
        // Before the activity draws there is no Compose hierarchy and the
        // finder throws; that just means "not yet".
        rule.waitUntil(30_000) {
            runCatching { rule.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)
        }
    }

    private fun seed() {
        val core = Core.get(context)
        // Leftovers of MidnightTest runs ("Run 12345") would push the tour's habits off screen.
        core.habitWeek(0).habits.filter { Regex("Run \\d+").matches(it.name) }.forEach { core.deleteHabit(it.id) }
        if (core.habitWeek(0).habits.any { it.name == "Read 20 minutes" }) return
        val today = LocalDate.now()
        val run = core.addHabit(HabitDraftRecord("Run", "🏃", "green", 3, null))
        val read = core.addHabit(HabitDraftRecord("Read 20 minutes", "📚", "blue", 5, null))
        val meditate = core.addHabit(HabitDraftRecord("Meditate", "", "grape", 7, null))
        for (back in 0L..20L) {
            val d = today.minusDays(back).toString()
            if (back % 2 == 0L) core.toggleHabitDay(run, d)
            if (back % 7 != 3L) core.toggleHabitDay(read, d)
            if (back < 9) core.toggleHabitDay(meditate, d)
        }
    }

    private fun vm(): MetisViewModel {
        var vm: MetisViewModel? = null
        rule.runOnUiThread { vm = ViewModelProvider(rule.activity)[MetisViewModel::class.java] }
        return vm!!
    }

    private fun style(set: String, appearance: String) {
        vm().updateSettings { it.copy(styleSet = set, appearance = appearance, systemAppearance = false) }
        Thread.sleep(1000)
    }

    /** Click [text] until [expect] shows: a click can be lost on a slow emulator. */
    private fun go(text: String, expect: String, first: Boolean = false) {
        repeat(3) {
            // Bottom-bar tabs come last in the tree; other matches (a "Today"
            // date chip, the Habits tile) come before them.
            val node = if (first) rule.onAllNodesWithText(text).onLast() else rule.onNodeWithText(text)
            runCatching { node.performClick() }
            val ok = runCatching {
                rule.waitUntil(15_000) {
                    runCatching { rule.onAllNodesWithText(expect, substring = true).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)
                }
            }.isSuccess
            if (ok) return
        }
        waitFor(expect)
    }

    private fun back() {
        rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }
        Thread.sleep(800)
    }

    @Test
    fun tour() {
        seed()
        vm().updateSettings { it.copy(homeView = "today") }
        vm().refresh()
        val styles = listOf("Mono" to "Light", "Electric" to "Dark", "Dusk" to "Dark", "Classic" to "Light")
        for ((set, appearance) in styles) {
            style(set, appearance)
            val tag = "${set.lowercase()}-${appearance.lowercase()}"
            go("Today", "Overdue", first = true)
            runCatching { rule.onNodeWithText("Browse").performClick() }
            Thread.sleep(1500)
            shot("$tag-1-today")
            go("Browse", "On This Device")
            shot("$tag-2-browse")
            go("Meet Metis", "Tap this task")
            shot("$tag-3-project")
            go("Tap this task", "Properties")
            shot("$tag-4-details")
            back()
            waitFor("Tap this task")
            rule.onNodeWithContentDescription("Add task").performClick()
            rule.onNodeWithTag("quickAddText").performTextInput("Pay rent friday 9am p2 @bills")
            shot("$tag-5-quickadd")
            // The sheet is its own window; close it the way its Back does.
            rule.runOnUiThread { vm().closeQuickAdd() }
            Thread.sleep(800)
            go("Habits", "Read 20 minutes", first = true)
            shot("$tag-6-habits")
        }
        style("Mono", "Dark")
        go("Browse", "On This Device")
        rule.onNodeWithContentDescription("Settings").performClick()
        waitFor("Appearance")
        shot("mono-dark-7-settings")
        back()
        waitFor("On This Device")
        go("Scheduled", "Wed", first = true)
        shot("mono-dark-8-scheduled")
        style("Mono", "Light")
        extras()
    }

    private fun openTask(id: Long) {
        rule.runOnUiThread {
            rule.activity.startActivity(
                android.content.Intent(rule.activity, MainActivity::class.java)
                    .setAction(MainActivity.ACTION_OPEN_TASK).putExtra(MainActivity.EXTRA_TASK_ID, id),
            )
        }
        waitFor("Properties")
    }

    /** Teams, Midnight, a tablet-sized screen and large fonts. */
    private fun extras() {
        val core = Core.get(context)
        val relay = InstrumentationRegistry.getArguments().getString("relay")
        // A board.
        val board = core.projects(false).firstOrNull { it.name == "Launch plan" }?.id ?: run {
            val p = core.addProject("Launch plan", "🚀", "blue", null)
            val doing = core.addSection(p, "Doing")
            val done = core.addSection(p, "Done")
            listOf("Write the announcement" to doing, "Record the demo" to doing, "Pick a date" to done).forEach { (t, sec) ->
                core.quickAdd(uniffi.metis_ffi.QuickAddRequest(t, "", p, sec, null, null, null, null, null, null, null, false, emptyList(), null))
            }
            core.setViewStyle(p, true)
            p
        }
        vm().refresh()
        go("Browse", "On This Device")
        go("Launch plan", "Doing")
        shot("mono-light-9-board")
        // Teams: Activity and a team task, when a relay is given.
        if (relay != null) {
            if (core.teamIdentity() == null) core.createTeamIdentity("Ada")
            val p = core.projects(false).firstOrNull { it.name == "Website" }?.id ?: core.addProject("Website", "🌐", "grape", null)
            val t = core.search("Write the launch post").firstOrNull()?.id ?: core.quickAdd(
                uniffi.metis_ffi.QuickAddRequest("Write the launch post", "", p, null, null, null, null, 2, null, null, null, false, emptyList(), null),
            )
            if (core.teamOfProject(p) == null) core.createTeam(p, relay)
            runCatching { core.teamCommit(t, true) }
            runCatching { core.teamSetStatus(t, "in_progress", null) }
            runCatching { core.teamComment(t, "Draft is up, reviews welcome") }
            vm().refresh()
            go("Activity", "Write the launch post", first = true)
            shot("mono-light-10-activity")
            openTask(t)
            rule.onNode(androidx.compose.ui.test.hasScrollAction() and androidx.compose.ui.test.hasAnyDescendant(androidx.compose.ui.test.hasText("Properties")))
                .performScrollToNode(androidx.compose.ui.test.hasText("Team"))
            shot("mono-light-11-team-task")
            back()
        }
        // A notarized task (from a MidnightTest run on the devnet), if any.
        core.search("Ship v1").firstOrNull { t -> core.notarizations(t.id).any { it.status == "confirmed" } }?.let { t ->
            openTask(t.id)
            rule.onNode(androidx.compose.ui.test.hasScrollAction() and androidx.compose.ui.test.hasAnyDescendant(androidx.compose.ui.test.hasText("Properties")))
                .performScrollToNode(androidx.compose.ui.test.hasText("Notarized · block", substring = true))
            shot("mono-light-14-notarized")
            back()
        }
        // Midnight settings.
        go("Browse", "On This Device")
        rule.onNodeWithContentDescription("Settings").performClick()
        waitFor("Appearance")
        rule.onNode(androidx.compose.ui.test.hasScrollToNodeAction()).performScrollToNode(androidx.compose.ui.test.hasText("Notarize"))
        go("Notarize", "only a commitment goes on-chain")
        shot("mono-light-12-midnight")
        back(); back()
        // Tablet: the task opens in the pane beside the list.
        shell("wm size 2560x1600")
        shell("wm density 320")
        Thread.sleep(3000)
        go("Today", "Overdue", first = true)
        go("Tap this task", "Properties")
        shot("tablet-1-today-with-pane")
        go("Browse", "On This Device")
        shot("tablet-2-browse")
        shell("wm size reset")
        shell("wm density reset")
        Thread.sleep(3000)
        // Large fonts.
        shell("settings put system font_scale 1.6")
        Thread.sleep(3000)
        go("Today", "Overdue", first = true)
        shot("mono-light-13-large-font")
        shell("settings put system font_scale 1.0")
        Thread.sleep(2000)
    }
}
