package app.airhand.android.ui.phone

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Dns
import androidx.compose.material.icons.outlined.Wifi
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import app.airhand.android.R
import app.airhand.android.core.NetworkMode

/**
 * The connection route is the first decision on the Remote screen. Keeping both choices visible
 * avoids the previous hidden-state problem where the app silently used the relay.
 */
@Composable
fun NetworkModeSelector(
    selected: NetworkMode,
    enabled: Boolean,
    onSelect: (NetworkMode) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier.fillMaxWidth().selectableGroup(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        NetworkModeCard(
            mode = NetworkMode.ONLINE,
            icon = Icons.Outlined.Dns,
            title = stringResource(R.string.network_relay),
            desc = stringResource(R.string.network_relay_short_desc),
            selected = selected == NetworkMode.ONLINE,
            enabled = enabled,
            onSelect = onSelect,
            modifier = Modifier.weight(1f),
        )
        NetworkModeCard(
            mode = NetworkMode.OFFLINE,
            icon = Icons.Outlined.Wifi,
            title = stringResource(R.string.network_lan),
            desc = stringResource(R.string.network_lan_short_desc),
            selected = selected == NetworkMode.OFFLINE,
            enabled = enabled,
            onSelect = onSelect,
            modifier = Modifier.weight(1f),
        )
    }
}

@Composable
private fun NetworkModeCard(
    mode: NetworkMode,
    icon: ImageVector,
    title: String,
    desc: String,
    selected: Boolean,
    enabled: Boolean,
    onSelect: (NetworkMode) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = MaterialTheme.colorScheme
    Surface(
        modifier = modifier.selectable(
            selected = selected,
            enabled = enabled,
            role = Role.RadioButton,
            onClick = { onSelect(mode) },
        ),
        shape = RoundedCornerShape(16.dp),
        color = if (selected) colors.primaryContainer else colors.surfaceContainerHigh,
        contentColor = if (selected) colors.onPrimaryContainer else colors.onSurface,
        border = BorderStroke(
            width = if (selected) 2.dp else 1.dp,
            color = if (selected) colors.primary else colors.outlineVariant,
        ),
    ) {
        Column(Modifier.padding(horizontal = 14.dp, vertical = 12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(icon, contentDescription = null, modifier = Modifier.size(20.dp))
                Spacer(Modifier.width(8.dp))
                Text(title, style = MaterialTheme.typography.titleSmall)
            }
            Spacer(Modifier.height(5.dp))
            Text(
                desc,
                style = MaterialTheme.typography.bodySmall,
                color = if (selected) colors.onPrimaryContainer.copy(alpha = 0.8f) else colors.onSurfaceVariant,
            )
        }
    }
}
