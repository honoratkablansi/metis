package network.midnight.metis

import android.content.Intent
import android.util.Log
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.semantics.SemanticsActions
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.rule.GrantPermissionRule
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import uniffi.metis_ffi.HabitDraftRecord
import uniffi.metis_ffi.MidnightProgress
import uniffi.metis_ffi.QuickAddRequest
import uniffi.metis_ffi.midnightAvailable

/**
 * Notarize, a habit seal and a stake from the phone, on a local devnet
 * (midnight/devnet/compose.yml) reached through `adb reverse` for ports
 * 19944 and 18088. Two phases, run with `am instrument -e phase …` so the
 * app (and its wallet) stays installed in between:
 *
 * - `wallet`: set Notarize up and log the wallet's address
 *   (`METIS_E2E address=…`) for the host to fund it;
 * - `notarize`: register for DUST, notarize a task from Task Details, check
 *   the proof, seal this week, stake on a habit and settle week 1.
 *
 * Arguments: `contract`, `stake` (contract addresses). Skipped without `phase`.
 */
@RunWith(AndroidJUnit4::class)
class MidnightTest {
    @get:Rule(order = 0)
    val notifications: GrantPermissionRule = GrantPermissionRule.grant(android.Manifest.permission.POST_NOTIFICATIONS)

    @get:Rule(order = 1)
    val rule = createAndroidComposeRule<MainActivity>()

    private val args = InstrumentationRegistry.getArguments()
    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val core get() = Core.get(context)
    private val log = object : MidnightProgress {
        override fun onStep(label: String) { Log.i(TAG, "step: $label") }
    }

    private fun setUp() {
        assumeTrue("this build has the Midnight prover", midnightAvailable())
        core.updateMidnightSettings(
            core.midnightSettings().copy(
                enabled = true,
                network = "undeployed",
                nodeUrl = "ws://127.0.0.1:19944",
                indexerUrl = "http://127.0.0.1:18088/api/v4/graphql",
                contractAddress = args.getString("contract"),
                stakeContract = args.getString("stake"),
            ),
        )
    }

    @Test
    fun midnightOnADevnet() {
        val phase = args.getString("phase")
        assumeTrue("run with -e phase wallet|notarize", phase != null)
        setUp()
        when (phase) {
            "wallet" -> {
                val w = core.walletStatus(log)
                Log.i(TAG, "address=${w.address}")
                Log.i(TAG, "referee=${core.myRefereeId()}")
            }
            "notarize" -> notarizeSealStake()
        }
    }

    private fun notarizeSealStake() {
        // DUST pays the fees: register the funded NIGHT, then wait for DUST.
        var w = core.walletStatus(log)
        Log.i(TAG, "wallet ${w.night} tNIGHT, ${w.dust} DUST, ${w.unregisteredNightUtxos} unregistered")
        if (w.unregisteredNightUtxos > 0) Log.i(TAG, "registered ${core.registerDust()}")
        val deadline = System.currentTimeMillis() + 8 * 60_000
        while (w.notReady != null && System.currentTimeMillis() < deadline) {
            Thread.sleep(15_000)
            w = core.walletStatus(log)
            Log.i(TAG, "waiting: ${w.notReady}; ${w.dust} DUST")
        }
        assertEquals(null, w.notReady)

        // Notarize from Task Details, through the foreground service.
        val tag = (System.currentTimeMillis() % 100000).toString()
        val task = core.quickAdd(
            QuickAddRequest(
                text = "Ship v1 $tag", description = "", projectId = null, sectionId = null, parentId = null, view = null,
                labelId = null, priority = null, due = null, dueTime = null, deadline = null, pinned = false,
                labelIds = emptyList(), reminderAt = null,
            ),
        )
        rule.activityRule.scenario.onActivity {
            it.startActivity(Intent(it, MainActivity::class.java).setAction(MainActivity.ACTION_OPEN_TASK).putExtra(MainActivity.EXTRA_TASK_ID, task))
        }
        rule.waitUntil(30_000) { runCatching { rule.onAllNodesWithText("Properties").fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false) }
        rule.onNode(hasScrollAction() and hasAnyDescendant(hasText("Properties"))).performScrollToNode(hasText("Notarize"))
        rule.onNode(hasText("Notarize") and androidx.compose.ui.test.hasClickAction()).performSemanticsAction(SemanticsActions.OnClick)
        var last = ""
        rule.waitUntil(20 * 60_000L) {
            val now = core.notarizations(task).joinToString { "${it.status}${it.blockHeight?.let { b -> "@$b" } ?: ""}" }
            if (now != last) { Log.i(TAG, "notarizations: [$now]"); last = now }
            core.notarizations(task).any { it.status == "confirmed" || it.status == "failed" }
        }
        val n = core.notarizations(task).first()
        Log.i(TAG, "notarized: ${n.status} block ${n.blockHeight} tx ${n.txHash} ${n.error ?: ""}")
        assertEquals("confirmed", n.status)
        rule.waitUntil(30_000) { runCatching { rule.onAllNodesWithText("Notarized · block", substring = true).fetchSemanticsNodes().isNotEmpty() }.getOrDefault(false) }
        val proof = core.proofJson(n.id)
        val check = core.verifyProof(proof.toByteArray(), true)
        Log.i(TAG, "proof check: ${check.message}")
        assertEquals(0, check.code)
        assertTrue(check.message.contains("Ship v1 $tag"))

        // Seal this week's habits.
        val habit = core.addHabit(HabitDraftRecord("Run $tag", "", "green", 1, null))
        core.toggleHabitDay(habit, core.today())
        val week = core.habitWeek(0).start
        val seal = core.sealHabitWeek(week, log)
        Log.i(TAG, "sealed: ${seal.status} block ${seal.blockHeight}")
        assertEquals("confirmed", seal.status)
        val habitProof = core.habitSealProof(week, habit)
        assertEquals(0, core.verifyProof(habitProof.toByteArray(), true).code)

        // Stake on the habit (weeks aligned with the habit week), with this
        // phone as its own referee. On the production contract a week lasts
        // 7 days, so settling it now must reach the contract and be refused
        // with "week not over" (settling itself is checked on the desktop
        // with the devnet build, `metis stake --dev-week`).
        if (core.stakeContract() != null) {
            val me = core.myRefereeId()
            val id = core.stakeOnHabit(habit, "2", 2, me, null, week, log)
            Log.i(TAG, "staked $id")
            val s = core.stakes().first { it.id == id }
            assertEquals("Run $tag", s.habitName)
            assertTrue(s.mine && s.iReferee)
            assertEquals(2, s.weeks.size)
            assertEquals(week, s.weeks[0].starts)
            assertEquals("", s.weeks[0].outcome)
            val refused = runCatching { core.settleStakeWeek(id, 0, true) }.exceptionOrNull()?.message.orEmpty()
            Log.i(TAG, "settle now: $refused")
            assertTrue(refused, refused.contains("week not over"))
        }
    }

    private companion object {
        const val TAG = "METIS_E2E"
    }
}
