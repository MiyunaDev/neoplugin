import CUee
import Foundation

/// Errors raised by the Swift `UeeEngine` C-ABI wrapper.
public enum UeeEngineError: Error, LocalizedError {
    case abiVersionMismatch(expected: UInt32, actual: UInt32)
    case initializationFailed(dataDir: String)
    case nullResponse(operation: String)
    case disposed

    public var errorDescription: String? {
        switch self {
        case let .abiVersionMismatch(expected, actual):
            return String(format: "UEE ABI mismatch: expected 0x%08X, got 0x%08X", expected, actual)
        case let .initializationFailed(dataDir):
            return "Failed to initialize UEE engine at dataDir='\(dataDir)'"
        case let .nullResponse(operation):
            return "\(operation) returned a null C string"
        case .disposed:
            return "UeeEngine instance has already been destroyed"
        }
    }
}

/// Swift C-ABI wrapper around `UeeExtensionEngine` with automatic `deinit` cleanup.
public final class UeeEngine {
    public static let expectedAbiVersion: UInt32 = UEE_ABI_VERSION

    private var handle: OpaquePointer?

    /// Returns the UEE C ABI version (`0x00010000` for v1.0).
    public static func abiVersion() -> UInt32 {
        uee_abi_version()
    }

    /// Initializes a new embedded UEE engine backed by `dataDir`.
    public init(dataDir: String) throws {
        let abi = Self.abiVersion()
        guard abi == Self.expectedAbiVersion else {
            throw UeeEngineError.abiVersionMismatch(expected: Self.expectedAbiVersion, actual: abi)
        }
        guard let ptr = dataDir.withCString({ uee_engine_create($0) }) else {
            throw UeeEngineError.initializationFailed(dataDir: dataDir)
        }
        self.handle = ptr
    }

    deinit {
        close()
    }

    /// Explicitly destroys the underlying native engine handle.
    public func close() {
        if let ptr = handle {
            handle = nil
            uee_engine_destroy(ptr)
        }
    }

    /// Returns the UEE C ABI version (`0x00010000` for v1.0).
    public func abiVersion() -> UInt32 {
        Self.abiVersion()
    }

    /// Returns the engine and component health report as a JSON string.
    public func health() throws -> String {
        let ptr = try requireHandle()
        return try takeOwnedString(uee_engine_health(ptr), operation: "uee_engine_health")
    }

    /// Reads a configuration value or namespace object as a JSON string.
    public func getConfig(
        scope: String = "host_application",
        scopeId: String = "host",
        namespace: String = "engine",
        key: String? = nil
    ) throws -> String {
        let ptr = try requireHandle()
        let rawPtr: UnsafeMutablePointer<CChar>? = scope.withCString { scopePtr in
            scopeId.withCString { scopeIdPtr in
                namespace.withCString { nsPtr in
                    if let key {
                        return key.withCString { keyPtr in
                            uee_engine_get_config(ptr, scopePtr, scopeIdPtr, nsPtr, keyPtr)
                        }
                    }
                    return uee_engine_get_config(ptr, scopePtr, scopeIdPtr, nsPtr, nil)
                }
            }
        }
        return try takeOwnedString(rawPtr, operation: "uee_engine_get_config")
    }

    /// Sets a configuration key from a JSON-encoded `valueJson` string.
    public func setConfig(
        key: String,
        valueJson: String,
        scope: String = "host_application",
        scopeId: String = "host",
        namespace: String = "engine"
    ) throws -> String {
        let ptr = try requireHandle()
        let rawPtr: UnsafeMutablePointer<CChar>? = scope.withCString { scopePtr in
            scopeId.withCString { scopeIdPtr in
                namespace.withCString { nsPtr in
                    key.withCString { keyPtr in
                        valueJson.withCString { valPtr in
                            uee_engine_set_config(ptr, scopePtr, scopeIdPtr, nsPtr, keyPtr, valPtr)
                        }
                    }
                }
            }
        }
        return try takeOwnedString(rawPtr, operation: "uee_engine_set_config")
    }

    /// Invokes a JSON-RPC 2.0 request on the capability broker for `pluginId`.
    public func invokeRpc(pluginId: String, rpcJson: String) throws -> String {
        let ptr = try requireHandle()
        let rawPtr: UnsafeMutablePointer<CChar>? = pluginId.withCString { pidPtr in
            rpcJson.withCString { rpcPtr in
                uee_engine_invoke_rpc(ptr, pidPtr, rpcPtr)
            }
        }
        return try takeOwnedString(rawPtr, operation: "uee_engine_invoke_rpc")
    }

    private func requireHandle() throws -> OpaquePointer {
        guard let ptr = handle else {
            throw UeeEngineError.disposed
        }
        return ptr
    }

    private func takeOwnedString(
        _ cStr: UnsafeMutablePointer<CChar>?,
        operation: String
    ) throws -> String {
        guard let cStr else {
            throw UeeEngineError.nullResponse(operation: operation)
        }
        defer { uee_engine_free_string(cStr) }
        return String(cString: cStr)
    }
}
