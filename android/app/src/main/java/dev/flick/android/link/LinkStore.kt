package dev.flick.android.link

import android.content.Context
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject

/**
 * This phone's Link identity and the desktops it is paired with. Public data
 * (ids, names, addresses, pins) is in private SharedPreferences; each token is
 * sealed with AES-GCM under a non-exportable Android Keystore key.
 */
class LinkStore(context: Context) {
    data class Desktop(
        val id: String,
        val name: String,
        val kind: String,
        val hosts: List<String>,
        val port: Int,
        val pin: String,
    )

    private val preferences = context.getSharedPreferences("flick_link", Context.MODE_PRIVATE)

    val nodeId: String
        get() = preferences.getString("node_id", null)?.takeIf { LinkCodes.isHex(it, 32) }
            ?: LinkCodes.newNodeId().also { preferences.edit().putString("node_id", it).apply() }

    var nodeName: String
        get() = preferences.getString("node_name", null) ?: (Build.MODEL ?: "Android").take(40)
        set(value) { preferences.edit().putString("node_name", value.trim().take(40)).apply() }

    var defaultTarget: String?
        get() = preferences.getString("default_target", null)?.takeIf { id -> desktops().any { it.id == id } }
        set(value) {
            preferences.edit().putString("default_target", value).apply()
            changed()
        }

    fun desktops(): List<Desktop> = runCatching {
        val array = JSONArray(preferences.getString("desktops", "[]"))
        (0 until array.length()).map { index ->
            val item = array.getJSONObject(index)
            val hosts = item.getJSONArray("hosts")
            Desktop(
                id = item.getString("id"),
                name = item.getString("name"),
                kind = item.getString("kind"),
                hosts = (0 until hosts.length()).map { hosts.getString(it) },
                port = item.getInt("port"),
                pin = item.getString("pin"),
            )
        }
    }.getOrDefault(emptyList())

    fun save(desktop: Desktop, token: String) {
        preferences.edit().putString("token.${desktop.id}", seal(token)).apply()
        writeDesktops(desktops().filterNot { it.id == desktop.id } + desktop)
    }

    /** Adds an address a paired desktop was found at (Bonjour), keeping the pin. */
    fun addHost(desktopId: String, host: String) {
        val list = desktops()
        val known = list.firstOrNull { it.id == desktopId } ?: return
        if (host in known.hosts || !LinkRoute.validHost(host)) return
        writeDesktops(list.map { if (it.id == desktopId) it.copy(hosts = (listOf(host) + it.hosts).take(6)) else it })
    }

    fun remove(desktopId: String) {
        preferences.edit().remove("token.$desktopId").apply()
        writeDesktops(desktops().filterNot { it.id == desktopId })
        if (preferences.getString("default_target", null) == desktopId) defaultTarget = null
    }

    fun token(desktopId: String): String? = preferences.getString("token.$desktopId", null)?.let(::open)

    private fun writeDesktops(list: List<Desktop>) {
        val array = JSONArray()
        list.forEach { d ->
            array.put(
                JSONObject().put("id", d.id).put("name", d.name).put("kind", d.kind)
                    .put("hosts", JSONArray(d.hosts)).put("port", d.port).put("pin", d.pin),
            )
        }
        preferences.edit().putString("desktops", array.toString()).apply()
        changed()
    }

    private fun key(): SecretKey {
        val keyStore = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (keyStore.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        generator.init(
            KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return generator.generateKey()
    }

    private fun seal(secret: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding").apply { init(Cipher.ENCRYPT_MODE, key()) }
        val sealed = cipher.iv + cipher.doFinal(secret.toByteArray())
        return Base64.encodeToString(sealed, Base64.NO_WRAP)
    }

    private fun open(sealed: String): String? = runCatching {
        val bytes = Base64.decode(sealed, Base64.NO_WRAP)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, 12))
        String(cipher.doFinal(bytes, 12, bytes.size - 12))
    }.getOrNull()

    companion object {
        private const val KEY_ALIAS = "flick_link_tokens"
        private val mutableVersion = MutableStateFlow(0)

        /** Bumped on every change, so a running Flick follows Settings at once. */
        val version: StateFlow<Int> = mutableVersion.asStateFlow()

        private fun changed() {
            mutableVersion.value += 1
        }
    }
}
