package network.midnight.metis

import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasAnyDescendant
import android.content.Intent
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.metis_ffi.QuickAddRequest

/**
 * Teams on the phone, against a real relay: `metis relay` on the host,
 * reachable as http://127.0.0.1:8787 through `adb reverse tcp:8787 tcp:8787`.
 * (Members joining from another device are covered by metis-ffi's
 * teams_lead_on_android_member_elsewhere.)
 */
@RunWith(AndroidJUnit4::class)
class TeamsTest {
    @get:Rule(order = 0)
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)

    @get:Rule(order = 1)
    val rule = createAndroidComposeRule<MainActivity>()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val core get() = Core.get(context)
    private val relay = InstrumentationRegistry.getArguments().getString("relay") ?: "http://127.0.0.1:8787"

    private fun waitFor(text: String, ms: Long = 30_000) {
        rule.waitUntil(ms) {
            runCatching { rule.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false)
        }
    }

    @Test
    fun setUpShareTakeCommentOnARelay() {
        val tag = (System.currentTimeMillis() % 100000).toString()
        // 1. The identity, made from Activity, with its phrase shown once.
        rule.onAllNodesWithText("Activity").onFirst().performClick()
        if (core.teamIdentity() == null) {
            waitFor("Make my team identity")
            rule.onNodeWithTag("teamName").performTextInput("Ada")
            rule.onNodeWithText("Make my team identity").performClick()
            waitFor("Your recovery phrase", 120_000)
            val phrase = rule.onNodeWithTag("phrase").fetchSemanticsNode().config
                .let { c -> c[androidx.compose.ui.semantics.SemanticsProperties.Text].joinToString("") { it.text } }
            assertEquals(24, phrase.trim().split(Regex("\\s+")).size)
            rule.onNodeWithText("I wrote it down").performClick()
        }
        assertNotNull("identity kept in the Keystore vault", core.teamIdentity())

        // 2. Share a project with a task through the relay, from its ⋮ menu.
        val p = core.addProject("Website $tag", "", "blue", null)
        val task = core.quickAdd(
            QuickAddRequest(
                text = "Write the launch post $tag", description = "", projectId = p, sectionId = null, parentId = null,
                view = null, labelId = null, priority = null, due = null, dueTime = null, deadline = null, pinned = false,
                labelIds = emptyList(), reminderAt = null,
            ),
        )
        rule.activityRule.scenario.onActivity {
            it.startActivity(Intent(it, MainActivity::class.java).setAction(MainActivity.ACTION_OPEN_TASK).putExtra(MainActivity.EXTRA_TASK_ID, task))
        }
        waitFor("Properties")
        rule.runOnUiThread { rule.activity.onBackPressedDispatcher.onBackPressed() }
        val team = core.createTeam(p, relay)
        assertEquals(team, core.teamOfProject(p)!!.id)
        val invite = core.teamInvite(team)
        assertTrue(looksLikeInvite(invite))

        // 3. Activity shows the team's feed.
        rule.onAllNodesWithText("Activity").onFirst().performClick()
        rule.onNodeWithContentDescription("Sync teams").performClick()
        waitFor("added Write the launch post $tag")

        // 4. The task's Team section: take it, set a status, comment.
        rule.activityRule.scenario.onActivity {
            it.startActivity(Intent(it, MainActivity::class.java).setAction(MainActivity.ACTION_OPEN_TASK).putExtra(MainActivity.EXTRA_TASK_ID, task))
        }
        waitFor("Nobody has taken it")
        rule.onNodeWithText("I'll do this").performClick()
        waitFor("You're doing it")
        rule.onNodeWithText("In progress").performClick()
        rule.waitUntil(20_000) { core.teamTask(task)?.status == "in_progress" }
        rule.onNode(hasScrollAction() and hasAnyDescendant(hasText("Properties"))).performScrollToNode(hasText("Send"))
        rule.onNodeWithTag("teamComment").performTextInput("Draft is up $tag")
        // The keyboard may cover the button: click through semantics.
        rule.onNodeWithText("Send").performSemanticsAction(androidx.compose.ui.semantics.SemanticsActions.OnClick)
        rule.waitUntil(20_000) { core.teamThread(task).any { it.text == "commented: Draft is up $tag" } }
        assertTrue(core.teamTask(task)!!.committedIsMe)
    }
}
