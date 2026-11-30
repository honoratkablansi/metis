package network.midnight.metis

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Log
import uniffi.metis_ffi.SecretVault
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * The secrets the desktop keeps in the OS keyring (team signing keys, the
 * Midnight wallet seed), kept on Android under an AES-256-GCM key that never
 * leaves the Android Keystore (hardware-backed where the phone has it).
 * Each secret is a file in `no_backup/vault/`: IV then ciphertext. The files
 * are excluded from backups, and useless without this phone's Keystore key.
 */
class KeystoreVault(context: Context) : SecretVault {
    private val dir = File(context.noBackupFilesDir, "vault").apply { mkdirs() }

    private fun key(): SecretKey {
        val ks = KeyStore.getInstance(PROVIDER).apply { load(null) }
        (ks.getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
        gen.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return gen.generateKey()
    }

    private fun file(account: String) = File(dir, account.replace(Regex("[^A-Za-z0-9._-]"), "_") + ".bin")

    override fun get(account: String): String? {
        val f = file(account)
        if (!f.exists()) return null
        return try {
            val bytes = f.readBytes()
            val cipher = Cipher.getInstance(TRANSFORM)
            cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes, 0, IV))
            cipher.doFinal(bytes, IV, bytes.size - IV).decodeToString()
        } catch (e: Exception) {
            Log.w(TAG, "can't read $account: ${e.javaClass.simpleName}")
            null
        }
    }

    override fun set(account: String, value: String): Boolean = try {
        val cipher = Cipher.getInstance(TRANSFORM)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        val iv = cipher.iv
        check(iv.size == IV)
        val out = iv + cipher.doFinal(value.toByteArray())
        val tmp = File(dir, file(account).name + ".tmp")
        tmp.writeBytes(out)
        tmp.renameTo(file(account))
    } catch (e: Exception) {
        Log.w(TAG, "can't keep $account: ${e.javaClass.simpleName}")
        false
    }

    private companion object {
        const val TAG = "MetisVault"
        const val PROVIDER = "AndroidKeyStore"
        const val ALIAS = "metis-vault"
        const val TRANSFORM = "AES/GCM/NoPadding"
        const val IV = 12
    }
}
