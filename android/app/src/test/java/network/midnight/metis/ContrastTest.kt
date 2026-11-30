package network.midnight.metis

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import network.midnight.metis.ui.theme.Appearance
import network.midnight.metis.ui.theme.StyleSet
import network.midnight.metis.ui.theme.metisColors
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * WCAG contrast in every theme variant: body text 4.5:1 (AA); muted text,
 * the accent, overdue dates and what's drawn on the accent 3:1 (AA for
 * large text and UI parts).
 */
class ContrastTest {
    private fun ratio(a: Color, b: Color): Double {
        val (hi, lo) = listOf(a.luminance(), b.luminance()).sortedDescending()
        return (hi + 0.05) / (lo + 0.05)
    }

    private val variants = StyleSet.entries.flatMap { set ->
        val appearances = if (set == StyleSet.Classic) Appearance.entries else listOf(Appearance.Light, Appearance.Dark)
        appearances.map { a -> "${set.label} ${a.label}" to metisColors(set, a, "Blue") }
    }

    @Test
    fun allNineVariants() {
        // 3 Midnight sets × light/dark, Classic × light/dark/dark blue.
        assertTrue(variants.size == 9)
    }

    @Test
    fun textIsReadable() {
        val failures = mutableListOf<String>()
        for ((name, c) in variants) {
            for ((surface, bg) in listOf("background" to c.background, "panel" to c.panel, "elevated" to c.elevated, "tile" to c.tile)) {
                val t = ratio(c.text, bg)
                if (t < 4.5) failures += "$name: text on $surface %.2f".format(t)
                val m = ratio(c.textMuted, bg)
                if (m < 3.0) failures += "$name: muted text on $surface %.2f".format(m)
            }
            // On the accent the app draws icons (FAB, send) and large bold
            // text only, so 3:1 applies. Classic's GNOME blue with white is
            // 3.77:1, the same as on the desktop.
            val fab = ratio(c.onAccent, c.accent)
            if (fab < 3.0) failures += "$name: on-accent on accent %.2f".format(fab)
            val accent = ratio(c.accent, c.background)
            if (accent < 3.0) failures += "$name: accent on background %.2f".format(accent)
            val danger = ratio(c.danger, c.background)
            if (danger < 3.0) failures += "$name: overdue on background %.2f".format(danger)
        }
        assertTrue(failures.joinToString("\n"), failures.isEmpty())
    }
}
