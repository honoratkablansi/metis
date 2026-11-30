package network.midnight.metis

import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.lifecycle.ViewModelProvider
import network.midnight.metis.ui.MetisViewModel
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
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
        if (core.habitWeek(0).habits.isNotEmpty()) return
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
            val node = if (first) rule.onAllNodesWithText(text).onFirst() else rule.onNodeWithText(text)
            runCatching { node.performClick() }
            val ok = runCatching {
                rule.waitUntil(15_000) {
                    runCatching { rule.onAllNodesWithText(expect).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)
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
    }
}
