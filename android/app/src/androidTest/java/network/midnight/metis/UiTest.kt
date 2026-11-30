package network.midnight.metis

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performImeAction
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.rule.GrantPermissionRule
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** End-to-end: add a task with Quick Add and find it in Today. */
@RunWith(AndroidJUnit4::class)
class UiTest {
    // Granted before the activity starts, so the permission dialog doesn't
    // cover the app.
    @get:Rule(order = 0)
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)

    @get:Rule(order = 1)
    val rule = createAndroidComposeRule<MainActivity>()

    @Test
    fun quickAddPutsATaskInToday() {
        val title = "UI test task ${System.currentTimeMillis() % 100000}"
        rule.onNodeWithContentDescription("Add task").performClick()
        rule.onNodeWithTag("quickAddText").performTextInput("$title today p2")
        rule.onNodeWithTag("quickAddText").performImeAction()
        rule.waitUntil(10_000) { rule.onAllNodesWithText(title).fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText(title).assertIsDisplayed()
        rule.onNodeWithText(title).performClick()
        rule.waitUntil(10_000) { rule.onAllNodesWithText("Properties").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Priority 2").assertIsDisplayed()
    }

    @Test
    fun browseShowsTheSmartViews() {
        rule.onNodeWithText("Browse").performClick()
        rule.waitUntil(10_000) { rule.onAllNodesWithText("On This Device").fetchSemanticsNodes().isNotEmpty() }
        rule.onNodeWithText("Scheduled").assertIsDisplayed()
        rule.onNodeWithText("Labels").assertIsDisplayed()
    }
}
