package com.miyuna.uee

import com.sun.jna.Library
import com.sun.jna.Native
import com.sun.jna.Pointer

/**
 * JNA C-ABI binding interface matching `bindings/c/uee.h`.
 */
interface UeeNativeLibrary : Library {
    fun uee_abi_version(): Int

    fun uee_engine_create(dataDir: String): Pointer?

    fun uee_engine_invoke_rpc(
        engine: Pointer,
        pluginId: String,
        rpcJson: String,
    ): Pointer?

    fun uee_engine_health(engine: Pointer): Pointer?

    fun uee_engine_get_config(
        engine: Pointer,
        scope: String?,
        scopeId: String?,
        ns: String?,
        key: String?,
    ): Pointer?

    fun uee_engine_set_config(
        engine: Pointer,
        scope: String?,
        scopeId: String?,
        ns: String?,
        key: String,
        valueJson: String,
    ): Pointer?

    fun uee_engine_free_string(ptr: Pointer?)

    fun uee_engine_destroy(engine: Pointer?)

    companion object {
        const val EXPECTED_ABI_VERSION: Int = 0x0001_0000

        fun load(libraryName: String = "uee_api_ffi"): UeeNativeLibrary =
            Native.load(libraryName, UeeNativeLibrary::class.java)
    }
}

/**
 * Android/JVM Kotlin wrapper around the UEE C ABI with [AutoCloseable] lifecycle.
 */
class UeeEngine private constructor(
    private val nativeLib: UeeNativeLibrary,
    private var handle: Pointer?,
) : AutoCloseable {

    companion object {
        /**
         * Loads `uee_api_ffi`, verifies the C ABI version, and initializes an engine at [dataDir].
         */
        @JvmStatic
        @JvmOverloads
        fun create(
            dataDir: String,
            nativeLib: UeeNativeLibrary = UeeNativeLibrary.load(),
        ): UeeEngine {
            val abi = nativeLib.uee_abi_version()
            check(abi == UeeNativeLibrary.EXPECTED_ABI_VERSION) {
                "UEE ABI version mismatch: expected 0x${UeeNativeLibrary.EXPECTED_ABI_VERSION.toString(16)}, " +
                    "got 0x${abi.toString(16)}"
            }
            val ptr = nativeLib.uee_engine_create(dataDir)
                ?: error("uee_engine_create returned null for dataDir='$dataDir'")
            return UeeEngine(nativeLib, ptr)
        }
    }

    /** Returns the UEE C ABI version (`0x00010000` for v1.0). */
    fun abiVersion(): Int = nativeLib.uee_abi_version()

    /** Returns the engine and component health report as a JSON string. */
    fun health(): String {
        val ptr = requireHandle()
        return takeOwnedString(nativeLib.uee_engine_health(ptr))
            ?: error("uee_engine_health returned null")
    }

    /** Reads a configuration value or namespace object as a JSON string. */
    @JvmOverloads
    fun getConfig(
        scope: String? = "host_application",
        scopeId: String? = "host",
        namespace: String? = "engine",
        key: String? = null,
    ): String {
        val ptr = requireHandle()
        return takeOwnedString(nativeLib.uee_engine_get_config(ptr, scope, scopeId, namespace, key))
            ?: error("uee_engine_get_config returned null")
    }

    /** Sets a configuration key from a JSON-encoded [valueJson] string. */
    @JvmOverloads
    fun setConfig(
        key: String,
        valueJson: String,
        scope: String? = "host_application",
        scopeId: String? = "host",
        namespace: String? = "engine",
    ): String {
        val ptr = requireHandle()
        return takeOwnedString(
            nativeLib.uee_engine_set_config(ptr, scope, scopeId, namespace, key, valueJson),
        ) ?: error("uee_engine_set_config returned null")
    }

    /** Invokes a raw JSON-RPC 2.0 request string for [pluginId]. */
    fun invokeRpc(pluginId: String, rpcJson: String): String {
        val ptr = requireHandle()
        return takeOwnedString(nativeLib.uee_engine_invoke_rpc(ptr, pluginId, rpcJson))
            ?: error("uee_engine_invoke_rpc returned null")
    }

    /**
     * Builds and invokes a JSON-RPC 2.0 request for [method] with optional [paramsJson].
     */
    @JvmOverloads
    fun invokeRpcMethod(
        pluginId: String,
        method: String,
        paramsJson: String? = null,
        id: String = "1",
    ): String {
        val escapedId = escapeJsonString(id)
        val escapedMethod = escapeJsonString(method)
        val paramsPart = if (paramsJson != null) ""","params":$paramsJson""" else ""
        val payload = """{"jsonrpc":"2.0","id":"$escapedId","method":"$escapedMethod"$paramsPart}"""
        return invokeRpc(pluginId, payload)
    }

    override fun close() {
        val ptr = handle ?: return
        handle = null
        nativeLib.uee_engine_destroy(ptr)
    }

    private fun requireHandle(): Pointer =
        handle ?: throw IllegalStateException("UeeEngine has been closed")

    private fun takeOwnedString(ptr: Pointer?): String? {
        if (ptr == null) return null
        return try {
            ptr.getString(0, "UTF-8")
        } finally {
            nativeLib.uee_engine_free_string(ptr)
        }
    }

    private fun escapeJsonString(input: String): String =
        input
            .replace("\\", "\\\\")
            .replace("\"", "\\\"")
            .replace("\n", "\\n")
            .replace("\r", "\\r")
            .replace("\t", "\\t")
}
