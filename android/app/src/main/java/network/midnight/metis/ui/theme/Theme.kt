package network.midnight.metis.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import network.midnight.metis.R

/**
 * A style set, as in the desktop app (`theme.rs`): a palette plus an icon
 * family. The three Midnight sets use the isometric icons; Classic uses
 * Material symbols (the desktop's Lucide stand-in).
 */
enum class StyleSet(val id: String, val label: String, val description: String, val iconDir: String?) {
    Mono("Mono", "Midnight Mono", "Black, grey and white · solid icons", "solid"),
    Electric("Electric", "Midnight Electric", "Black, white and Midnight blue · line icons", "line"),
    Dusk("Dusk", "Midnight Dusk", "Blue-tinted night and day · two-tone icons", "duo"),
    Classic("Classic", "Classic", "Zed palettes, accent picker, Material icons", null);

    companion object {
        fun of(id: String): StyleSet = entries.firstOrNull { it.id == id } ?: Mono
    }
}

enum class Appearance(val id: String, val label: String) {
    Light("Light", "Light"),
    Dark("Dark", "Dark"),
    DarkBlue("DarkBlue", "Dark Blue");

    companion object {
        fun of(id: String): Appearance = entries.firstOrNull { it.id == id } ?: Dark
    }
}

/** The desktop `Theme` fields the Android UI uses. */
@Immutable
data class MetisColors(
    val set: StyleSet,
    val isDark: Boolean,
    val background: Color,
    val panel: Color,
    val elevated: Color,
    val border: Color,
    val borderVariant: Color,
    val text: Color,
    val textMuted: Color,
    val textPlaceholder: Color,
    val hover: Color,
    val active: Color,
    val selected: Color,
    val accent: Color,
    val onAccent: Color,
    val danger: Color,
    /** Smart-view tiles on Browse (the mockup's grey cards). */
    val tile: Color,
) {
    fun priority(priority: Int): Color {
        if (set == StyleSet.Mono) {
            return when (priority) {
                1 -> if (isDark) Color(0xFFFFFFFF) else Color(0xFF000000)
                2 -> if (isDark) Color(0xFFBDBDBD) else Color(0xFF4D4D4D)
                3 -> if (isDark) Color(0xFF8A8A8A) else Color(0xFF8C8C8C)
                else -> textMuted.copy(alpha = 0.7f)
            }
        }
        return when (priority) {
            1 -> Color(0xFFFF7066)
            2 -> Color(0xFFFF9A14)
            3 -> Color(0xFF5297FF)
            else -> textMuted.copy(alpha = 0.7f)
        }
    }

    /** Project / label colour by name (`ITEM_COLORS`); greys in Mono. */
    fun item(name: String): Color {
        val hex = ITEM_COLORS.firstOrNull { it.first == name }?.second ?: 0x808080
        return if (set == StyleSet.Mono) Color(0xFF000000 or greyOf(hex, isDark).toLong()) else rgb(hex)
    }

    /** Colour of a filter view's tile icon and "due today" text. */
    fun filter(view: String): Color = when (set) {
        StyleSet.Classic -> rgb(
            when (view) {
                "inbox" -> 0x3584e4; "today" -> 0x33b864; "scheduled" -> 0x9141ac
                "labels" -> 0x986a44; "pinboard" -> 0xe01b24; "completed" -> 0xed5b00
                "tomorrow" -> 0x2190a4; "anytime" -> 0x6f8396; "unlabeled" -> 0x77767b
                "all-items" -> 0x1c71d8; "habits" -> 0x26a269
                else -> 0x3584e4
            },
        )
        StyleSet.Mono -> text
        StyleSet.Electric -> accent
        StyleSet.Dusk -> {
            val (d, l) = when (view) {
                "today" -> 0x7cc4ff to 0x0067c7; "scheduled" -> 0xb08cff to 0x6b2ee6
                "labels" -> 0x9fa6d9 to 0x4a5199; "pinboard" -> 0xe08cff to 0x9b1fd1
                "completed" -> 0x7fb0ff to 0x2a5bd7; "tomorrow" -> 0x9fd8ff to 0x0a7bb5
                "anytime" -> 0xa0a0d0 to 0x55557e; "unlabeled" -> 0x8a8ab0 to 0x6a6a90
                "all-items" -> 0x8f9bff to 0x2b3ae0; "habits" -> 0x8cc8ff to 0x1f5fd1
                else -> 0x8080ff to MIDNIGHT_BLUE
            }
            rgb(if (isDark) d else l)
        }
    }

    /** Colour of the Notarized mark. */
    val notarized: Color
        get() = when (set) {
            StyleSet.Classic -> rgb(0x6c5ce7)
            StyleSet.Mono -> text
            StyleSet.Electric -> accent
            StyleSet.Dusk -> if (isDark) rgb(0xc8b6ff) else rgb(0x5a2bd6)
        }
}

const val MIDNIGHT_BLACK = 0x0a0a0a
const val MIDNIGHT_BLUE = 0x0000fe

/** Colours offered for projects and labels (same names as the desktop). */
val ITEM_COLORS: List<Pair<String, Int>> = listOf(
    "berry_red" to 0xb8255f, "red" to 0xdb4035, "orange" to 0xff9933, "yellow" to 0xfad000,
    "green" to 0x7ecc49, "teal" to 0x158fad, "sky_blue" to 0x14aaf5, "blue" to 0x4073ff,
    "grape" to 0x884dff, "charcoal" to 0x808080,
)

/** Accent colours for Classic (the GNOME accent set). */
val ACCENTS: List<Pair<String, Int>> = listOf(
    "Blue" to 0x3584e4, "Teal" to 0x2190a4, "Green" to 0x3a944a, "Yellow" to 0xc88800,
    "Orange" to 0xed5b00, "Red" to 0xe62d42, "Pink" to 0xd56199, "Purple" to 0x9141ac,
    "Slate" to 0x6f8396,
)

fun rgb(hex: Int): Color = Color(0xFF000000 or hex.toLong())
private fun rgba(hex: Long): Color = Color(((hex and 0xFF) shl 24) or (hex ushr 8))

/** Mono stand-in for a colour: a grey that keeps its lightness order. */
private fun greyOf(hex: Int, dark: Boolean): Int {
    fun channel(shift: Int): Double {
        val v = ((hex shr shift) and 0xff) / 255.0
        return if (v <= 0.04045) v / 12.92 else Math.pow((v + 0.055) / 1.055, 2.4)
    }
    val luma = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    val lightness = Math.pow(luma, 1.0 / 2.2)
    val (lo, hi) = if (dark) 0x80 to 0xe6 else 0x26 to 0x8c
    val g = Math.round(lo + lightness * (hi - lo)).toInt()
    return (g shl 16) or (g shl 8) or g
}

private data class Palette(
    val background: Int, val panel: Int, val elevated: Int, val border: Int, val borderVariant: Int,
    val text: Int, val textMuted: Int, val textPlaceholder: Int,
    val tint: Int, val hoverAlpha: Int, val activeAlpha: Int,
    val accent: Int, val selected: Float, val onAccent: Int, val danger: Int, val tile: Int,
)

private val MONO_DARK = Palette(
    MIDNIGHT_BLACK, 0x111111, 0x1c1c1c, 0x2e2e2e, 0x1f1f1f,
    0xf2f2f2, 0xa3a3a3, 0x636363, 0xffffff, 0x0f, 0x1a,
    0xf2f2f2, 0.12f, MIDNIGHT_BLACK, 0xffffff, 0x242424,
)
private val MONO_LIGHT = Palette(
    0xffffff, 0xf4f4f4, 0xffffff, 0xdcdcdc, 0xebebeb,
    MIDNIGHT_BLACK, 0x5e5e5e, 0x9e9e9e, 0x000000, 0x0d, 0x1a,
    MIDNIGHT_BLACK, 0.08f, 0xffffff, 0x000000, 0xdcdcdc,
)
private val ELECTRIC_DARK = MONO_DARK.copy(accent = 0x5252ff, selected = 0.26f, onAccent = 0xffffff, danger = 0xff6b6b, tile = 0x1c1c26)
private val ELECTRIC_LIGHT = MONO_LIGHT.copy(accent = MIDNIGHT_BLUE, selected = 0.10f, onAccent = 0xffffff, danger = 0xd92d20, tile = 0xe8e8f4)
private val DUSK_DARK = Palette(
    0x0c0c22, 0x08081a, 0x15153a, 0x2a2a5a, 0x1c1c44,
    0xe8e8ff, 0xa0a0d0, 0x62629a, 0xc8c8ff, 0x10, 0x1c,
    0x8080ff, 0.22f, 0x0a0a2a, 0xff7a8a, 0x1c1c44,
)
private val DUSK_LIGHT = Palette(
    0xf6f6ff, 0xececfb, 0xffffff, 0xd4d4f0, 0xe3e3f7,
    0x0c0c2e, 0x55557e, 0x9a9ac0, 0x0c0c66, 0x0d, 0x1a,
    MIDNIGHT_BLUE, 0.12f, 0xffffff, 0xd92d40, 0xe3e3f7,
)

fun metisColors(set: StyleSet, appearance: Appearance, accentName: String): MetisColors {
    val dark = appearance != Appearance.Light
    if (set == StyleSet.Classic) return classic(appearance, ACCENTS.firstOrNull { it.first == accentName }?.second ?: ACCENTS[0].second)
    val p = when (set) {
        StyleSet.Mono -> if (dark) MONO_DARK else MONO_LIGHT
        StyleSet.Electric -> if (dark) ELECTRIC_DARK else ELECTRIC_LIGHT
        else -> if (dark) DUSK_DARK else DUSK_LIGHT
    }
    val tint = rgb(p.tint)
    val accent = rgb(p.accent)
    return MetisColors(
        set = set, isDark = dark,
        background = rgb(p.background), panel = rgb(p.panel), elevated = rgb(p.elevated),
        border = rgb(p.border), borderVariant = rgb(p.borderVariant),
        text = rgb(p.text), textMuted = rgb(p.textMuted), textPlaceholder = rgb(p.textPlaceholder),
        hover = tint.copy(alpha = p.hoverAlpha / 255f), active = tint.copy(alpha = p.activeAlpha / 255f),
        selected = accent.copy(alpha = p.selected), accent = accent, onAccent = rgb(p.onAccent),
        danger = rgb(p.danger), tile = rgb(p.tile),
    )
}

private fun classic(appearance: Appearance, accentHex: Int): MetisColors {
    val accent = rgb(accentHex)
    return when (appearance) {
        Appearance.Light -> MetisColors(
            StyleSet.Classic, false, rgb(0xfafafa), rgb(0xf0f0f1), rgb(0xffffff), rgb(0xd9d9db), rgb(0xe6e6e8),
            rgb(0x2f3137), rgb(0x6b6e78), rgb(0xa0a1a7), rgba(0x0000000d), rgba(0x0000001a),
            accent.copy(alpha = 0.14f), accent, rgb(0xffffff), rgb(0xe62d42), rgb(0xe6e6e8),
        )
        Appearance.Dark -> MetisColors(
            StyleSet.Classic, true, rgb(0x282c33), rgb(0x2f343e), rgb(0x323843), rgb(0x464b57), rgb(0x363c46),
            rgb(0xdce0e5), rgb(0xa9afbc), rgb(0x6f7582), rgba(0xffffff0f), rgba(0xffffff1a),
            accent.copy(alpha = 0.22f), accent, rgb(0xffffff), rgb(0xff6b6b), rgb(0x363c46),
        )
        Appearance.DarkBlue -> MetisColors(
            StyleSet.Classic, true, rgb(0x1a2130), rgb(0x151b28), rgb(0x222b3d), rgb(0x2e3a52), rgb(0x263046),
            rgb(0xd6deeb), rgb(0x8d9bb5), rgb(0x5b6782), rgba(0xffffff0f), rgba(0xffffff1a),
            accent.copy(alpha = 0.22f), accent, rgb(0xffffff), rgb(0xff6b6b), rgb(0x263046),
        )
    }
}

val LocalMetisColors = staticCompositionLocalOf { metisColors(StyleSet.Mono, Appearance.Light, "Blue") }

val PlexSans = FontFamily(
    Font(R.font.ibm_plex_sans_regular, FontWeight.Normal),
    Font(R.font.ibm_plex_sans_medium, FontWeight.Medium),
    Font(R.font.ibm_plex_sans_semibold, FontWeight.SemiBold),
    Font(R.font.ibm_plex_sans_bold, FontWeight.Bold),
)

private fun typography(): Typography {
    val base = Typography()
    fun TextStyle.plex() = copy(fontFamily = PlexSans)
    return Typography(
        displayLarge = base.displayLarge.plex(), displayMedium = base.displayMedium.plex(),
        displaySmall = base.displaySmall.plex(),
        headlineLarge = base.headlineLarge.plex().copy(fontWeight = FontWeight.SemiBold),
        headlineMedium = base.headlineMedium.plex().copy(fontWeight = FontWeight.SemiBold),
        headlineSmall = base.headlineSmall.plex().copy(fontWeight = FontWeight.SemiBold),
        titleLarge = base.titleLarge.plex().copy(fontWeight = FontWeight.SemiBold),
        titleMedium = base.titleMedium.plex().copy(fontWeight = FontWeight.SemiBold),
        titleSmall = base.titleSmall.plex().copy(fontWeight = FontWeight.Medium),
        bodyLarge = base.bodyLarge.plex().copy(fontSize = 16.sp),
        bodyMedium = base.bodyMedium.plex(), bodySmall = base.bodySmall.plex(),
        labelLarge = base.labelLarge.plex().copy(fontWeight = FontWeight.Medium),
        labelMedium = base.labelMedium.plex(), labelSmall = base.labelSmall.plex(),
    )
}

private fun MetisColors.toMaterial(): ColorScheme {
    val scheme = if (isDark) darkColorScheme() else lightColorScheme()
    return scheme.copy(
        primary = accent, onPrimary = onAccent, primaryContainer = selected, onPrimaryContainer = text,
        secondary = accent, onSecondary = onAccent, secondaryContainer = active, onSecondaryContainer = text,
        tertiary = accent, onTertiary = onAccent,
        background = background, onBackground = text, surface = background, onSurface = text,
        surfaceVariant = panel, onSurfaceVariant = textMuted,
        surfaceContainerLowest = background, surfaceContainerLow = panel, surfaceContainer = panel,
        surfaceContainerHigh = elevated, surfaceContainerHighest = tile,
        surfaceBright = elevated, surfaceDim = panel,
        outline = border, outlineVariant = borderVariant, error = danger, onError = onAccent,
        inverseSurface = text, inverseOnSurface = background, inversePrimary = background,
        scrim = Color.Black,
    )
}

/** Card radius from the UX doc: cards/tiles 14dp, chips 8dp, sheets 24dp. */
val MetisShapes = Shapes(
    extraSmall = RoundedCornerShape(6.dp),
    small = RoundedCornerShape(8.dp),
    medium = RoundedCornerShape(14.dp),
    large = RoundedCornerShape(18.dp),
    extraLarge = RoundedCornerShape(24.dp),
)

@Composable
fun MetisTheme(
    styleSet: StyleSet,
    appearance: Appearance,
    followSystem: Boolean,
    accent: String,
    content: @Composable () -> Unit,
) {
    val systemDark = isSystemInDarkTheme()
    val effective = when {
        !followSystem -> appearance
        systemDark -> if (appearance == Appearance.Light) Appearance.Dark else appearance
        else -> Appearance.Light
    }
    val colors = metisColors(styleSet, effective, accent)
    CompositionLocalProvider(LocalMetisColors provides colors) {
        MaterialTheme(colorScheme = colors.toMaterial(), typography = typography(), shapes = MetisShapes, content = content)
    }
}

object Metis {
    val colors: MetisColors
        @Composable get() = LocalMetisColors.current
}
