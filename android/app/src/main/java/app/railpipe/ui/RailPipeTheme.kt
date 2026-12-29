package app.railpipe.ui

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp

@Immutable
data class RailPipePalette(
    val bg: Color,
    val surface: Color,
    val surfaceAlt: Color,
    val border: Color,
    val borderStrong: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val accent: Color,
    val accentSoft: Color,
    val accentText: Color,
    val success: Color,
    val successSoft: Color,
    val warning: Color,
    val warningSoft: Color,
    val danger: Color,
    val dangerSoft: Color,
    val laneA: Color,
    val laneB: Color,
)

private val LightPalette = RailPipePalette(
    bg = Color(0xFFF4F6F8),
    surface = Color(0xFFFFFFFF),
    surfaceAlt = Color(0xFFF8FAFC),
    border = Color(0xFFDCE2E8),
    borderStrong = Color(0xFFBAC4D0),
    textPrimary = Color(0xFF0F172A),
    textSecondary = Color(0xFF334155),
    textMuted = Color(0xFF64748B),
    accent = Color(0xFF1D4ED8),
    accentSoft = Color(0xFFEFF6FF),
    accentText = Color(0xFFFFFFFF),
    success = Color(0xFF047857),
    successSoft = Color(0xFFECFDF5),
    warning = Color(0xFFB45309),
    warningSoft = Color(0xFFFFFBEB),
    danger = Color(0xFFB91C1C),
    dangerSoft = Color(0xFFFEF2F2),
    laneA = Color(0xFF0369A1),
    laneB = Color(0xFF475569),
)

private val DarkPalette = RailPipePalette(
    bg = Color(0xFF0B0F14),
    surface = Color(0xFF121820),
    surfaceAlt = Color(0xFF171F2A),
    border = Color(0xFF243040),
    borderStrong = Color(0xFF35455B),
    textPrimary = Color(0xFFE6EDF5),
    textSecondary = Color(0xFFB6C2D2),
    textMuted = Color(0xFF7B8B9F),
    accent = Color(0xFF60A5FA),
    accentSoft = Color(0xFF132238),
    accentText = Color(0xFF081220),
    success = Color(0xFF34D399),
    successSoft = Color(0xFF0B251D),
    warning = Color(0xFFFBBF24),
    warningSoft = Color(0xFF291F0B),
    danger = Color(0xFFF87171),
    dangerSoft = Color(0xFF2C1316),
    laneA = Color(0xFF38BDF8),
    laneB = Color(0xFF94A3B8),
)

val LocalRailPipeColors = staticCompositionLocalOf { DarkPalette }

private val SharpShapes = Shapes(
    extraSmall = RoundedCornerShape(2.dp),
    small = RoundedCornerShape(2.dp),
    medium = RoundedCornerShape(2.dp),
    large = RoundedCornerShape(2.dp),
    extraLarge = RoundedCornerShape(2.dp),
)

@Composable
fun RailPipeTheme(
    darkTheme: Boolean,
    content: @Composable () -> Unit,
) {
    val palette = if (darkTheme) DarkPalette else LightPalette
    val colorScheme = if (darkTheme) {
        darkColorScheme(
            primary = palette.accent,
            onPrimary = palette.accentText,
            background = palette.bg,
            onBackground = palette.textPrimary,
            surface = palette.surface,
            onSurface = palette.textPrimary,
            surfaceVariant = palette.surfaceAlt,
            onSurfaceVariant = palette.textSecondary,
            outline = palette.border,
            error = palette.danger,
        )
    } else {
        lightColorScheme(
            primary = palette.accent,
            onPrimary = palette.accentText,
            background = palette.bg,
            onBackground = palette.textPrimary,
            surface = palette.surface,
            onSurface = palette.textPrimary,
            surfaceVariant = palette.surfaceAlt,
            onSurfaceVariant = palette.textSecondary,
            outline = palette.border,
            error = palette.danger,
        )
    }

    CompositionLocalProvider(LocalRailPipeColors provides palette) {
        MaterialTheme(
            colorScheme = colorScheme,
            shapes = SharpShapes,
            content = content,
        )
    }
}
