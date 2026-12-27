import 'dart:convert';
import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';

/// Expected C ABI version (`0x0001_0000` = v1.0).
const int ueeExpectedAbiVersion = 0x00010000;

/// Opaque native handle to `ExtensionEngine`.
final class UeeExtensionEngine extends Opaque {}

// Native C ABI typedefs
typedef _UeeAbiVersionNative = Uint32 Function();
typedef _UeeAbiVersionDart = int Function();

typedef _UeeEngineCreateNative = Pointer<UeeExtensionEngine> Function(
  Pointer<Utf8> dataDir,
);
typedef _UeeEngineCreateDart = Pointer<UeeExtensionEngine> Function(
  Pointer<Utf8> dataDir,
);

typedef _UeeEngineInvokeRpcNative = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
  Pointer<Utf8> pluginId,
  Pointer<Utf8> rpcJson,
);
typedef _UeeEngineInvokeRpcDart = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
  Pointer<Utf8> pluginId,
  Pointer<Utf8> rpcJson,
);

typedef _UeeEngineHealthNative = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
);
typedef _UeeEngineHealthDart = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
);

typedef _UeeEngineGetConfigNative = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
  Pointer<Utf8> scope,
  Pointer<Utf8> scopeId,
  Pointer<Utf8> ns,
  Pointer<Utf8> key,
);
typedef _UeeEngineGetConfigDart = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
  Pointer<Utf8> scope,
  Pointer<Utf8> scopeId,
  Pointer<Utf8> ns,
  Pointer<Utf8> key,
);

typedef _UeeEngineSetConfigNative = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
  Pointer<Utf8> scope,
  Pointer<Utf8> scopeId,
  Pointer<Utf8> ns,
  Pointer<Utf8> key,
  Pointer<Utf8> valueJson,
);
typedef _UeeEngineSetConfigDart = Pointer<Utf8> Function(
  Pointer<UeeExtensionEngine> engine,
  Pointer<Utf8> scope,
  Pointer<Utf8> scopeId,
  Pointer<Utf8> ns,
  Pointer<Utf8> key,
  Pointer<Utf8> valueJson,
);

typedef _UeeEngineFreeStringNative = Void Function(Pointer<Utf8> ptr);
typedef _UeeEngineFreeStringDart = void Function(Pointer<Utf8> ptr);

typedef _UeeEngineDestroyNative = Void Function(
  Pointer<UeeExtensionEngine> engine,
);
typedef _UeeEngineDestroyDart = void Function(
  Pointer<UeeExtensionEngine> engine,
);

/// Low-level `dart:ffi` bindings to `uee_api_ffi`.
class UeeFfiBindings {
  UeeFfiBindings(this.library)
      : _abiVersion = library.lookupFunction<_UeeAbiVersionNative, _UeeAbiVersionDart>(
          'uee_abi_version',
        ),
        _engineCreate = library.lookupFunction<_UeeEngineCreateNative, _UeeEngineCreateDart>(
          'uee_engine_create',
        ),
        _engineInvokeRpc =
            library.lookupFunction<_UeeEngineInvokeRpcNative, _UeeEngineInvokeRpcDart>(
          'uee_engine_invoke_rpc',
        ),
        _engineHealth = library.lookupFunction<_UeeEngineHealthNative, _UeeEngineHealthDart>(
          'uee_engine_health',
        ),
        _engineGetConfig =
            library.lookupFunction<_UeeEngineGetConfigNative, _UeeEngineGetConfigDart>(
          'uee_engine_get_config',
        ),
        _engineSetConfig =
            library.lookupFunction<_UeeEngineSetConfigNative, _UeeEngineSetConfigDart>(
          'uee_engine_set_config',
        ),
        _engineFreeString =
            library.lookupFunction<_UeeEngineFreeStringNative, _UeeEngineFreeStringDart>(
          'uee_engine_free_string',
        ),
        _engineDestroy =
            library.lookupFunction<_UeeEngineDestroyNative, _UeeEngineDestroyDart>(
          'uee_engine_destroy',
        );

  /// Loads the platform-appropriate `uee_api_ffi` dynamic library.
  factory UeeFfiBindings.open({String? libraryPath}) {
    if (libraryPath != null && libraryPath.isNotEmpty) {
      return UeeFfiBindings(DynamicLibrary.open(libraryPath));
    }
    if (Platform.isWindows) {
      return UeeFfiBindings(DynamicLibrary.open('uee_api_ffi.dll'));
    }
    if (Platform.isMacOS) {
      return UeeFfiBindings(DynamicLibrary.open('libuee_api_ffi.dylib'));
    }
    if (Platform.isIOS) {
      try {
        return UeeFfiBindings(DynamicLibrary.open('libuee_api_ffi.dylib'));
      } catch (_) {
        return UeeFfiBindings(DynamicLibrary.process());
      }
    }
    return UeeFfiBindings(DynamicLibrary.open('libuee_api_ffi.so'));
  }

  final DynamicLibrary library;

  final _UeeAbiVersionDart _abiVersion;
  final _UeeEngineCreateDart _engineCreate;
  final _UeeEngineInvokeRpcDart _engineInvokeRpc;
  final _UeeEngineHealthDart _engineHealth;
  final _UeeEngineGetConfigDart _engineGetConfig;
  final _UeeEngineSetConfigDart _engineSetConfig;
  final _UeeEngineFreeStringDart _engineFreeString;
  final _UeeEngineDestroyDart _engineDestroy;

  int abiVersion() => _abiVersion();

  Pointer<UeeExtensionEngine> createEngine(String dataDir) {
    final dirPtr = dataDir.toNativeUtf8();
    try {
      return _engineCreate(dirPtr);
    } finally {
      calloc.free(dirPtr);
    }
  }

  String? invokeRpcRaw(
    Pointer<UeeExtensionEngine> engine,
    String pluginId,
    String rpcJson,
  ) {
    final pidPtr = pluginId.toNativeUtf8();
    final rpcPtr = rpcJson.toNativeUtf8();
    try {
      return _takeOwnedString(_engineInvokeRpc(engine, pidPtr, rpcPtr));
    } finally {
      calloc.free(pidPtr);
      calloc.free(rpcPtr);
    }
  }

  String? healthRaw(Pointer<UeeExtensionEngine> engine) {
    return _takeOwnedString(_engineHealth(engine));
  }

  String? getConfigRaw(
    Pointer<UeeExtensionEngine> engine, {
    String? scope,
    String? scopeId,
    String? namespaceName,
    String? key,
  }) {
    final scopePtr = scope != null ? scope.toNativeUtf8() : nullptr;
    final scopeIdPtr = scopeId != null ? scopeId.toNativeUtf8() : nullptr;
    final nsPtr = namespaceName != null ? namespaceName.toNativeUtf8() : nullptr;
    final keyPtr = key != null ? key.toNativeUtf8() : nullptr;
    try {
      return _takeOwnedString(
        _engineGetConfig(engine, scopePtr, scopeIdPtr, nsPtr, keyPtr),
      );
    } finally {
      if (scopePtr != nullptr) calloc.free(scopePtr);
      if (scopeIdPtr != nullptr) calloc.free(scopeIdPtr);
      if (nsPtr != nullptr) calloc.free(nsPtr);
      if (keyPtr != nullptr) calloc.free(keyPtr);
    }
  }

  String? setConfigRaw(
    Pointer<UeeExtensionEngine> engine, {
    String? scope,
    String? scopeId,
    String? namespaceName,
    required String key,
    required String valueJson,
  }) {
    final scopePtr = scope != null ? scope.toNativeUtf8() : nullptr;
    final scopeIdPtr = scopeId != null ? scopeId.toNativeUtf8() : nullptr;
    final nsPtr = namespaceName != null ? namespaceName.toNativeUtf8() : nullptr;
    final keyPtr = key.toNativeUtf8();
    final valPtr = valueJson.toNativeUtf8();
    try {
      return _takeOwnedString(
        _engineSetConfig(engine, scopePtr, scopeIdPtr, nsPtr, keyPtr, valPtr),
      );
    } finally {
      if (scopePtr != nullptr) calloc.free(scopePtr);
      if (scopeIdPtr != nullptr) calloc.free(scopeIdPtr);
      if (nsPtr != nullptr) calloc.free(nsPtr);
      calloc.free(keyPtr);
      calloc.free(valPtr);
    }
  }

  void destroyEngine(Pointer<UeeExtensionEngine> engine) {
    if (engine != nullptr) {
      _engineDestroy(engine);
    }
  }

  String? _takeOwnedString(Pointer<Utf8> ptr) {
    if (ptr == nullptr) return null;
    try {
      return ptr.toDartString();
    } finally {
      _engineFreeString(ptr);
    }
  }
}

/// Safe, idiomatic Dart wrapper around a native UEE engine instance.
class UeeFfiEngine {
  UeeFfiEngine._(this._bindings, this._handle);

  final UeeFfiBindings _bindings;
  Pointer<UeeExtensionEngine> _handle;
  bool _disposed = false;

  /// Opens the native library, verifies ABI compatibility, and initializes an engine.
  static UeeFfiEngine create(
    String dataDir, {
    String? libraryPath,
    UeeFfiBindings? bindings,
  }) {
    final ffi = bindings ?? UeeFfiBindings.open(libraryPath: libraryPath);
    final abi = ffi.abiVersion();
    if (abi != ueeExpectedAbiVersion) {
      throw StateError(
        'UEE ABI version mismatch: expected 0x${ueeExpectedAbiVersion.toRadixString(16)}, '
        'got 0x${abi.toRadixString(16)}',
      );
    }
    final handle = ffi.createEngine(dataDir);
    if (handle == nullptr) {
      throw StateError('uee_engine_create returned null for dataDir="$dataDir"');
    }
    return UeeFfiEngine._(ffi, handle);
  }

  int abiVersion() => _bindings.abiVersion();

  Map<String, dynamic> health() {
    _ensureActive();
    final raw = _bindings.healthRaw(_handle);
    if (raw == null) {
      throw StateError('uee_engine_health returned null');
    }
    return jsonDecode(raw) as Map<String, dynamic>;
  }

  Map<String, dynamic> getConfig({
    String scope = 'host_application',
    String scopeId = 'host',
    String namespaceName = 'engine',
    String? key,
  }) {
    _ensureActive();
    final raw = _bindings.getConfigRaw(
      _handle,
      scope: scope,
      scopeId: scopeId,
      namespaceName: namespaceName,
      key: key,
    );
    if (raw == null) {
      throw StateError('uee_engine_get_config returned null');
    }
    return jsonDecode(raw) as Map<String, dynamic>;
  }

  Map<String, dynamic> setConfig({
    String scope = 'host_application',
    String scopeId = 'host',
    String namespaceName = 'engine',
    required String key,
    required Object? value,
  }) {
    _ensureActive();
    final raw = _bindings.setConfigRaw(
      _handle,
      scope: scope,
      scopeId: scopeId,
      namespaceName: namespaceName,
      key: key,
      valueJson: jsonEncode(value),
    );
    if (raw == null) {
      throw StateError('uee_engine_set_config returned null');
    }
    return jsonDecode(raw) as Map<String, dynamic>;
  }

  Map<String, dynamic> invokeRpc(String pluginId, Map<String, dynamic> request) {
    _ensureActive();
    final raw = _bindings.invokeRpcRaw(_handle, pluginId, jsonEncode(request));
    if (raw == null) {
      throw StateError('uee_engine_invoke_rpc returned null');
    }
    return jsonDecode(raw) as Map<String, dynamic>;
  }

  void dispose() {
    if (_disposed) return;
    _disposed = true;
    _bindings.destroyEngine(_handle);
    _handle = nullptr;
  }

  void _ensureActive() {
    if (_disposed || _handle == nullptr) {
      throw StateError('UeeFfiEngine has been disposed');
    }
  }
}
