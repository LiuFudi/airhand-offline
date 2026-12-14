package app.airhand.android.core

/** How the controller reaches a host: through the relay, or directly over the local network. */
enum class NetworkMode(val wire: String) {
    ONLINE("online"),
    OFFLINE("offline");

    companion object {
        fun of(value: String?): NetworkMode =
            entries.firstOrNull { it.wire.equals(value?.trim(), ignoreCase = true) } ?: ONLINE
    }
}

/** Parses and normalizes the target entered on the remote screen. */
object ConnectionTarget {
    const val DEFAULT_LAN_PORT = 4434

    private val bareIpv4 = Regex("""^\d{1,3}(?:\.\d{1,3}){3}$""")

    /** Online targets are 6-digit control codes; offline targets are IP addresses or IP:port. */
    fun parse(mode: NetworkMode, value: String): String? = when (mode) {
        NetworkMode.ONLINE -> Code.parse(value)
        NetworkMode.OFFLINE -> normalizeLan(value)
    }

    fun normalizeLan(value: String): String? {
        val target = value.trim()
        if (target.isEmpty()) return null
        // Rust accepts a bare IP and applies the default LAN port. Showing the port here makes
        // saved devices unambiguous, while leaving IPv6 and explicit ports untouched.
        return if (bareIpv4.matches(target)) "$target:$DEFAULT_LAN_PORT" else target
    }

    fun display(mode: NetworkMode, value: String): String = when (mode) {
        NetworkMode.ONLINE -> Code.format(value)
        NetworkMode.OFFLINE -> value
    }
}