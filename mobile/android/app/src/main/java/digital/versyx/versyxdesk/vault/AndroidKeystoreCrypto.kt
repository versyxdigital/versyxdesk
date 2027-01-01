package digital.versyx.versyxdesk.vault

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import android.security.keystore.StrongBoxUnavailableException
import java.nio.ByteBuffer
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.ProviderException
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class VaultKeyInvalidatedException(
    message: String,
    cause: Throwable? = null,
) : GeneralSecurityException(message, cause)

interface VaultCryptoEngine {
    fun encrypt(plaintext: ByteArray, associatedData: ByteArray = DEFAULT_AAD): ByteArray
    fun decrypt(envelope: ByteArray, associatedData: ByteArray = DEFAULT_AAD): ByteArray
    fun resetKey()

    companion object {
        val DEFAULT_AAD: ByteArray = "versyxdesk-android-vault-v1".toByteArray(Charsets.UTF_8)
        const val ENVELOPE_MAGIC_V1: Byte = 0x56 // 'V'
        const val ENVELOPE_VERSION_1: Byte = 0x01
        const val GCM_IV_BYTES: Int = 12
        const val GCM_TAG_BITS: Int = 128
    }
}

/**
 * Hardware-backed `AES-256-GCM` encryption using `AndroidKeyStore` (preferring StrongBox HSE when
 * available on API 28+ with automatic TEE fallback on StrongBox / provider exceptions).
 *
 * When [requireBiometricAuth] is `false` (default), all vault secrets are hardware-sealed at rest
 * while biometric lock gates UI/RAM decryption via [BiometricVaultManager]. When
 * [requireBiometricAuth] is `true`, key operations additionally require recent biometric / device
 * credential authentication (30-second unlock window) and map [KeyPermanentlyInvalidatedException]
 * to [VaultKeyInvalidatedException] for graceful recovery.
 */
class AndroidKeystoreCrypto(
    private val keyAlias: String = MASTER_KEY_ALIAS,
    private val requireBiometricAuth: Boolean = false,
) : VaultCryptoEngine {

    private fun loadKeyStore(): KeyStore =
        KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }

    private fun getOrCreateKey(): SecretKey {
        val ks = loadKeyStore()
        val existing = ks.getKey(keyAlias, null) as? SecretKey
        if (existing != null) return existing
        return generateKey(useStrongBox = Build.VERSION.SDK_INT >= Build.VERSION_CODES.P)
    }

    private fun generateKey(useStrongBox: Boolean): SecretKey {
        val keyGenerator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, ANDROID_KEYSTORE)
        val builder = KeyGenParameterSpec.Builder(
            keyAlias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .setRandomizedEncryptionRequired(true)

        if (requireBiometricAuth) {
            builder.setUserAuthenticationRequired(true)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.setUserAuthenticationParameters(
                    BIOMETRIC_AUTH_WINDOW_SECONDS,
                    KeyProperties.AUTH_BIOMETRIC_STRONG or KeyProperties.AUTH_DEVICE_CREDENTIAL,
                )
            } else {
                @Suppress("DEPRECATION")
                builder.setUserAuthenticationValidityDurationSeconds(BIOMETRIC_AUTH_WINDOW_SECONDS)
            }
            builder.setInvalidatedByBiometricEnrollment(true)
        }

        if (useStrongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            builder.setIsStrongBoxBacked(true)
        }

        return try {
            keyGenerator.init(builder.build())
            keyGenerator.generateKey()
        } catch (e: Exception) {
            val isStrongBoxFailure = useStrongBox && (
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P &&
                    (e is StrongBoxUnavailableException || e.cause is StrongBoxUnavailableException)) ||
                    e is ProviderException ||
                    e is GeneralSecurityException
                )
            if (isStrongBoxFailure) {
                generateKey(useStrongBox = false)
            } else {
                throw e
            }
        }
    }

    override fun encrypt(plaintext: ByteArray, associatedData: ByteArray): ByteArray {
        val key = getOrCreateKey()
        val cipher = Cipher.getInstance(TRANSFORMATION)
        try {
            cipher.init(Cipher.ENCRYPT_MODE, key)
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw VaultKeyInvalidatedException(
                "Biometric credentials changed on this device. Re-authenticate to recover access.",
                e,
            )
        }
        cipher.updateAAD(associatedData)
        val iv = cipher.iv
        require(iv.size == VaultCryptoEngine.GCM_IV_BYTES) {
            "Unexpected AES-GCM IV length: ${iv.size}"
        }
        val ciphertext = cipher.doFinal(plaintext)
        return packEnvelope(iv, ciphertext)
    }

    override fun decrypt(envelope: ByteArray, associatedData: ByteArray): ByteArray {
        val (iv, ciphertext) = unpackEnvelope(envelope)
        val key = getOrCreateKey()
        val cipher = Cipher.getInstance(TRANSFORMATION)
        val spec = GCMParameterSpec(VaultCryptoEngine.GCM_TAG_BITS, iv)
        try {
            cipher.init(Cipher.DECRYPT_MODE, key, spec)
        } catch (e: KeyPermanentlyInvalidatedException) {
            throw VaultKeyInvalidatedException(
                "Biometric credentials changed on this device. Re-authenticate to recover access.",
                e,
            )
        }
        cipher.updateAAD(associatedData)
        return cipher.doFinal(ciphertext)
    }

    override fun resetKey() {
        val ks = loadKeyStore()
        if (ks.containsAlias(keyAlias)) {
            ks.deleteEntry(keyAlias)
        }
    }

    companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val MASTER_KEY_ALIAS = "versyxdesk_vault_master_v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val BIOMETRIC_AUTH_WINDOW_SECONDS = 30

        internal fun packEnvelope(iv: ByteArray, ciphertext: ByteArray): ByteArray {
            val out = ByteBuffer.allocate(2 + iv.size + ciphertext.size)
            out.put(VaultCryptoEngine.ENVELOPE_MAGIC_V1)
            out.put(VaultCryptoEngine.ENVELOPE_VERSION_1)
            out.put(iv)
            out.put(ciphertext)
            return out.array()
        }

        internal fun unpackEnvelope(envelope: ByteArray): Pair<ByteArray, ByteArray> {
            val minLen = 2 + VaultCryptoEngine.GCM_IV_BYTES + 16
            if (envelope.size < minLen) {
                throw GeneralSecurityException("Vault envelope is truncated.")
            }
            if (envelope[0] != VaultCryptoEngine.ENVELOPE_MAGIC_V1 ||
                envelope[1] != VaultCryptoEngine.ENVELOPE_VERSION_1
            ) {
                throw GeneralSecurityException("Unsupported vault envelope version.")
            }
            val ivStart = 2
            val ivEnd = ivStart + VaultCryptoEngine.GCM_IV_BYTES
            val iv = envelope.copyOfRange(ivStart, ivEnd)
            val ciphertext = envelope.copyOfRange(ivEnd, envelope.size)
            return iv to ciphertext
        }
    }
}

/**
 * Software AES-256-GCM implementation backed by JCA `AES` key for JVM/Robolectric tests where
 * `AndroidKeyStore` is not provisioned. Uses the identical envelope format and AAD binding.
 */
class SoftwareAesGcmCryptoEngine(
    private val secureRandom: SecureRandom = SecureRandom(),
) : VaultCryptoEngine {
    private var key: SecretKey = generateLocalKey()

    private fun generateLocalKey(): SecretKey =
        KeyGenerator.getInstance("AES").apply { init(256, secureRandom) }.generateKey()

    override fun encrypt(plaintext: ByteArray, associatedData: ByteArray): ByteArray {
        val iv = ByteArray(VaultCryptoEngine.GCM_IV_BYTES).also { secureRandom.nextBytes(it) }
        val cipher = Cipher.getInstance(AndroidKeystoreCrypto.TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key, GCMParameterSpec(VaultCryptoEngine.GCM_TAG_BITS, iv))
        cipher.updateAAD(associatedData)
        val ciphertext = cipher.doFinal(plaintext)
        return AndroidKeystoreCrypto.packEnvelope(iv, ciphertext)
    }

    override fun decrypt(envelope: ByteArray, associatedData: ByteArray): ByteArray {
        val (iv, ciphertext) = AndroidKeystoreCrypto.unpackEnvelope(envelope)
        val cipher = Cipher.getInstance(AndroidKeystoreCrypto.TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(VaultCryptoEngine.GCM_TAG_BITS, iv))
        cipher.updateAAD(associatedData)
        return cipher.doFinal(ciphertext)
    }

    override fun resetKey() {
        key = generateLocalKey()
    }
}
