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
    val forest: Color,
    val forestText: Color,
    val sage: Color,
    val sageSoft: Color,
    val sageBorder: Color,
    val ringTrack: Color,
    val warning: Color,
    val warningSoft: Color,
    val danger: Color,
    val dangerSoft: Color,
)

private val LightPalette = RailPipePalette(
    bg = Color(0xFFF4F3EE),
    surface = Color(0xFFFFFFFF),
    surfaceAlt = Color(0xFFF7F6F1),
    border = Color(0xFFE5E3DA),
    borderStrong = Color(0xFFD4D1C5),
    textPrimary = Color(0xFF1C221F),
    textSecondary = Color(0xFF555F5A),
    textMuted = Color(0xFF818A85),
    forest = Color(0xFF1E4634),
    forestText = Color(0xFFF8FAF8),
    sage = Color(0xFF2E7D5B),
    sageSoft = Color(0xFFE6F2EC),
    sageBorder = Color(0xFFC5E0D2),
    ringTrack = Color(0xFFE5E7E2),
    warning = Color(0xFFA16207),
    warningSoft = Color(0xFFFEF9C3),
    danger = Color(0xFFB91C1C),
    dangerSoft = Color(0xFFFEE2E2),
)

private val DarkPalette = RailPipePalette(
    bg = Color(0xFF111513),
    surface = Color(0xFF1B221E),
    surfaceAlt = Color(0xFF151B18),
    border = Color(0xFF2A342E),
    borderStrong = Color(0xFF39463E),
    textPrimary = Color(0xFFEEF2EF),
    textSecondary = Color(0xFFA8B5AE),
    textMuted = Color(0xFF7A8880),
    forest = Color(0xFF348C66),
    forestText = Color(0xFF0A1710),
    sage = Color(0xFF48B384),
    sageSoft = Color(0xFF183226),
    sageBorder = Color(0xFF244D3B),
    ringTrack = Color(0xFF26312B),
    warning = Color(0xFFFBBF24),
    warningSoft = Color(0xFF2A220C),
    danger = Color(0xFFF87171),
    dangerSoft = Color(0xFF2E1515),
)

val LocalRailPipeColors = staticCompositionLocalOf { LightPalette }

private val OrganicShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(16.dp),
    large = RoundedCornerShape(20.dp),
    extraLarge = RoundedCornerShape(28.dp),
)

@Composable
fun RailPipeTheme(
    darkTheme: Boolean = false,
    content: @Composable () -> Unit,
) {
    val palette = if (darkTheme) DarkPalette else LightPalette
    val colorScheme = if (darkTheme) {
        darkColorScheme(
            primary = palette.forest,
            onPrimary = palette.forestText,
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
            primary = palette.forest,
            onPrimary = palette.forestText,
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
            shapes = OrganicShapes,
            content = content,
        )
    }
}
