package network.midnight.metis

import android.content.Intent
import android.net.Uri
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.ViewModelProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.rule.GrantPermissionRule
import kotlinx.coroutines.runBlocking
import network.midnight.metis.backup.Backups
import network.midnight.metis.ui.MetisViewModel
import network.midnight.metis.widget.CompleteTaskAction
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.metis_ffi.MetisCore
import uniffi.metis_ffi.QuickAddRequest
import java.io.File

/**
 * The app's flows end to end on a device: the UI drives, the Rust core
 * (the same database the UI uses) checks what was stored.
 */
@RunWith(AndroidJUnit4::class)
class FlowsTest {
    @get:Rule(order = 0)
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)

    @get:Rule(order = 1)
    val rule = createAndroidComposeRule<MainActivity>()

    private val context = androidx.test.platform.app.InstrumentationRegistry.getInstrumentation().targetContext
    private val core: MetisCore get() = Core.get(context)
    private val tag = (System.currentTimeMillis() % 100000).toString()
    private val made = mutableListOf<Long>()
    private val madeProjects = mutableListOf<Long>()

    @Before
    fun quiet() {
        // Start each test on Today with Undo off, whatever the last one left.
        vm().updateSettings { it.copy(homeView = "today", completeWithUndo = false) }
    }

    @After
    fun cleanUp() {
        made.forEach { runCatching { core.deleteTask(it) } }
        madeProjects.forEach { runCatching { core.deleteProject(it) } }
    }

    private fun vm(): MetisViewModel {
        var vm: MetisViewModel? = null
        rule.runOnUiThread { vm = ViewModelProvider(rule.activity)[MetisViewModel::class.java] }
        return vm!!
    }

    private fun refresh() {
        vm().refresh()
        Thread.sleep(600)
    }

    private fun waitFor(text: String, ms: Long = 20_000) {
        rule.waitUntil(ms) {
            runCatching { rule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)
        }
    }

    private fun waitGone(text: String) {
        rule.waitUntil(20_000) {
            runCatching { rule.onAllNodesWithText(text).fetchSemanticsNodes().isEmpty() }.getOrDefault(false)
        }
    }

    private fun text(t: String): SemanticsNodeInteraction = rule.onAllNodesWithText(t).onFirst()

    private fun addTask(text: String, project: Long? = null, section: Long? = null): Long =
        core.quickAdd(
            QuickAddRequest(
                text = text, description = "", projectId = project, sectionId = section, parentId = null, view = null,
                labelId = null, priority = null, due = null, dueTime = null, deadline = null, pinned = false,
                labelIds = emptyList(), reminderAt = null,
            ),
        ).also { made += it }

    private fun goBrowse() {
        text("Browse").performClick()
        waitFor("On This Device")
    }

    // ----- projects -----

    @Test
    fun projectCreateEditArchiveUnarchiveDelete() {
        goBrowse()
        rule.onNodeWithContentDescription("New project").performClick()
        waitFor("New project")
        rule.onNode(hasSetTextAction() and hasText("Name")).performTextInput("Errands $tag")
        text("Add").performClick()
        waitFor("No tasks yet")
        val id = core.projects(false).first { it.name == "Errands $tag" }.id.also { madeProjects += it }

        rule.onNodeWithContentDescription("More").performClick()
        text("Edit project").performClick()
        rule.onNode(hasSetTextAction() and hasText("Errands $tag")).performTextReplacement("Shopping $tag")
        text("Save").performClick()
        waitFor("Shopping $tag")
        assertEquals("Shopping $tag", core.project(id)!!.name)

        rule.onNodeWithContentDescription("More").performClick()
        text("Archive").performClick()
        waitFor("On This Device")
        assertTrue(core.project(id)!!.isArchived)
        text("Archived projects").performScrollTo().performClick()
        waitFor("Shopping $tag")
        text("Unarchive").performSemanticsAction(SemanticsActions.OnClick)
        waitGone("Unarchive")
        assertTrue(!core.project(id)!!.isArchived)
        core.deleteProject(id)
    }

    @Test
    fun subProjectsShowUnderTheirParent() {
        val parent = core.addProject("Home $tag", "", "red", null).also { madeProjects += it }
        val child = core.addProject("Garden $tag", "", "green", parent).also { madeProjects.add(0, it) }
        refresh()
        goBrowse()
        waitFor("Garden $tag")
        text("Home $tag").performScrollTo().performClick()
        waitFor("Garden $tag")
        text("Garden $tag").performClick()
        waitFor("No tasks yet")
        assertEquals(parent, core.project(child)!!.parentId)
    }

    // ----- sections, board, reordering -----

    @Test
    fun boardMovesACardToAnotherColumnAndListReorders() {
        val p = core.addProject("Board $tag", "", "blue", null).also { madeProjects += it }
        val doing = core.addSection(p, "Doing")
        val done = core.addSection(p, "Done")
        val a = addTask("Card A $tag", p, doing)
        val b = addTask("Card B $tag", p, doing)
        refresh()
        goBrowse()
        text("Board $tag").performScrollTo().performClick()
        waitFor("Card A $tag")

        // List: TalkBack's "Move down" puts A after B.
        rule.onNode(hasContentDescription("Complete: Card A $tag")).assertIsDisplayed()
        val moveDown = androidx.compose.ui.test.SemanticsMatcher("has Move down") { node ->
            node.config.getOrElse(SemanticsActions.CustomActions) { emptyList() }.any { it.label == "Move down" }
        }
        val node = rule.onNode(androidx.compose.ui.test.hasAnyDescendant(hasText("Card A $tag")) and moveDown).fetchSemanticsNode()
        rule.runOnUiThread { node.config[SemanticsActions.CustomActions].first { it.label == "Move down" }.action() }
        rule.waitUntil(10_000) {
            core.projectView(p, false).first { it.sectionId == doing }.tasks.map { it.id } == listOf(b, a)
        }

        // Board: the card menu moves B to Done.
        rule.onNodeWithContentDescription("Board view").performClick()
        waitFor("Doing")
        // The Doing column is the second page, partly off screen: click
        // through semantics rather than a touch.
        rule.onAllNodes(hasContentDescription("Move")).onFirst().performSemanticsAction(SemanticsActions.OnClick)
        waitFor("Move to Done")
        text("Move to Done").performSemanticsAction(SemanticsActions.OnClick)
        rule.waitUntil(10_000) { core.task(b)!!.task.sectionId == done }
    }

    // ----- task details -----

    @Test
    fun taskDetailsEditPriorityPinDescriptionAndAttachments() {
        val id = addTask("Details $tag")
        core.addAttachment(id, "content://example/receipt.pdf")
        refresh()
        // Opened the way a reminder notification opens a task.
        rule.activityRule.scenario.onActivity {
            it.startActivity(
                Intent(it, MainActivity::class.java)
                    .setAction(MainActivity.ACTION_OPEN_TASK)
                    .putExtra(MainActivity.EXTRA_TASK_ID, id),
            )
        }
        waitFor("Properties")

        text("Priority 4: None").performClick()
        text("Priority 2").performClick()
        rule.waitUntil(10_000) { core.task(id)!!.task.priority == 2 }

        rule.onNodeWithContentDescription("Pin").performClick()
        rule.waitUntil(10_000) { core.task(id)!!.task.pinned }

        rule.onNode(hasSetTextAction() and hasText("Add a description…")).performTextInput("Bring the receipt")
        rule.waitUntil(10_000) { core.task(id)!!.task.description == "Bring the receipt" }

        rule.onNode(androidx.compose.ui.test.hasScrollAction() and androidx.compose.ui.test.hasAnyDescendant(hasText("Properties")))
            .performScrollToNode(hasText("receipt.pdf"))
        text("receipt.pdf").assertIsDisplayed()
        rule.onNodeWithContentDescription("Remove attachment").performClick()
        rule.waitUntil(10_000) { core.task(id)!!.attachments.isEmpty() }
    }

    // ----- habits -----

    @Test
    fun habitAddAndTickToday() {
        text("Habits").performClick()
        waitFor("Add")
        text("Add").performClick()
        waitFor("New habit")
        rule.onNode(hasSetTextAction() and hasText("Name")).performTextInput("Stretch $tag")
        rule.onAllNodesWithText("Add").fetchSemanticsNodes().size.let { n -> rule.onAllNodesWithText("Add")[n - 1].performClick() }
        waitFor("Stretch $tag")
        val h = core.habitWeek(0).habits.first { it.name == "Stretch $tag" }
        val today = java.time.LocalDate.now().dayOfWeek.name.lowercase()
        rule.onNode(hasContentDescription("Stretch $tag, $today: not done")).performClick()
        rule.waitUntil(10_000) { core.habitWeek(0).habits.first { it.id == h.id }.count == 1 }
        core.deleteHabit(h.id)
    }

    // ----- search -----

    @Test
    fun searchFindsATask() {
        addTask("Find the passport $tag")
        refresh()
        rule.onAllNodes(hasContentDescription("Search")).onFirst().performClick()
        rule.onNodeWithTag("searchField").performTextInput("passport $tag")
        waitFor("Find the passport $tag")
    }

    // ----- settings -----

    @Test
    fun settingsPersistAcrossARestart() {
        goBrowse()
        rule.onNodeWithContentDescription("Settings").performClick()
        waitFor("Appearance")
        rule.onNode(androidx.compose.ui.test.hasScrollToNodeAction())
            .performScrollToNode(hasText("Undo after completing"))
        text("Undo after completing").performClick()
        rule.waitUntil(10_000) { core.settings().completeWithUndo }
        rule.activityRule.scenario.recreate()
        waitFor("Today")
        assertTrue(core.settings().completeWithUndo)
        vm().updateSettings { it.copy(completeWithUndo = false) }
    }

    @Test
    fun homeViewOpensAtLaunch() {
        vm().updateSettings { it.copy(homeView = "habits") }
        Thread.sleep(800)
        rule.activityRule.scenario.close()
        androidx.test.core.app.ActivityScenario.launch(MainActivity::class.java).use {
            waitFor("This week")
        }
        core.updateSettings(core.settings().copy(homeView = "today"))
    }

    // ----- backups -----

    @Test
    fun backUpNowAndRestore() {
        val id = addTask("Backed up $tag")
        val where = Backups.backUpNow(rule.activity)
        assertEquals("app storage", where)
        val file = Backups.privateBackups(rule.activity).first()
        core.deleteTask(id)
        assertTrue(core.search("Backed up $tag").isEmpty())
        core.importBackup(file.readText())
        assertTrue(core.search("Backed up $tag").isNotEmpty())
        refresh()
    }

    // ----- intents -----

    @Test
    fun sharedTextOpensQuickAdd() {
        rule.activityRule.scenario.onActivity {
            it.startActivity(
                Intent(it, MainActivity::class.java)
                    .setAction(Intent.ACTION_SEND)
                    .setType("text/plain")
                    .putExtra(Intent.EXTRA_TEXT, "Read this article $tag"),
            )
        }
        waitFor("Read this article $tag")
        rule.onNodeWithTag("quickAddText").assertIsDisplayed()
    }

    @Test
    fun newTaskShortcutOpensQuickAdd() {
        rule.activityRule.scenario.onActivity {
            it.startActivity(Intent(it, MainActivity::class.java).setAction(MainActivity.ACTION_NEW_TASK))
        }
        rule.waitUntil(10_000) { runCatching { rule.onNodeWithTag("quickAddText").fetchSemanticsNode(); true }.getOrDefault(false) }
    }

    @Test
    fun openingAProofFileVerifiesIt() {
        val file = File(rule.activity.cacheDir, "bad.metis-proof.json").apply { writeText("""{"not":"a proof"}""") }
        rule.activityRule.scenario.onActivity {
            it.startActivity(Intent(it, MainActivity::class.java).setAction(Intent.ACTION_VIEW).setData(Uri.fromFile(file)))
        }
        waitFor("Not valid")
    }

    // ----- widgets -----

    @Test
    fun todayWidgetCompletesATask() {
        val id = addTask("Widget task $tag")
        runBlocking {
            CompleteTaskAction().onAction(
                rule.activity,
                FakeGlanceId,
                androidx.glance.action.actionParametersOf(androidx.glance.action.ActionParameters.Key<Long>("task") to id),
            )
        }
        assertNotNull(core.task(id))
        assertTrue(core.task(id)!!.task.checked)
    }

    private object FakeGlanceId : androidx.glance.GlanceId
}
