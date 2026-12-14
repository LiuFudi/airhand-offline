package app.airhand.android.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ConnectionTargetTest {
    @Test
    fun onlineTargetsAreControlCodes() {
        assertEquals("123456", ConnectionTarget.parse(NetworkMode.ONLINE, "123 456"))
        assertNull(ConnectionTarget.parse(NetworkMode.ONLINE, "192.168.1.10"))
        assertEquals("123 456", ConnectionTarget.display(NetworkMode.ONLINE, "123456"))
    }

    @Test
    fun offlineTargetsUseTheLanPortByDefault() {
        assertEquals("192.168.100.169:4434", ConnectionTarget.parse(NetworkMode.OFFLINE, " 192.168.100.169 "))
        assertEquals("192.168.100.169:5000", ConnectionTarget.parse(NetworkMode.OFFLINE, "192.168.100.169:5000"))
        assertEquals("[fd00::1]:4434", ConnectionTarget.parse(NetworkMode.OFFLINE, "[fd00::1]:4434"))
        assertNull(ConnectionTarget.parse(NetworkMode.OFFLINE, "   "))
    }

    @Test
    fun unknownModesFallBackToOnline() {
        assertEquals(NetworkMode.ONLINE, NetworkMode.of(null))
        assertEquals(NetworkMode.ONLINE, NetworkMode.of("nope"))
        assertEquals(NetworkMode.OFFLINE, NetworkMode.of("OFFLINE"))
    }
}