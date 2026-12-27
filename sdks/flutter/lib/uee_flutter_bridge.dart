import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:flutter/services.dart';
import 'package:uee_ffi/uee_ffi.dart';

/// Transport mode used by [UeeFlutterBridge].
enum UeeTransportMode {
  /// Direct in-process C ABI via `dart:ffi`.
  ffi,

  /// Platform channel bridge to Android/iOS/Desktop native host code.
  methodChannel,
}

/// Flutter host SDK wrapper for the Miyuna Universal Extension Engine (UEE).
class UeeFlutterBridge {
  UeeFlutterBridge({
    this.mode = UeeTransportMode.ffi,
    this.libraryPath,
    MethodChannel? channel,
  }) : _channel = channel ?? const MethodChannel('com.miyuna.uee/bridge');

  final UeeTransportMode mode;
  final String? libraryPath;
  final MethodChannel _channel;

  UeeFfiEngine? _ffiEngine;
  bool _initialized = false;

  bool get isInitialized => _initialized;

  /// Initializes the UEE engine with [dataDir].
  Future<void> initialize(String dataDir) async {
    if (_initialized) return;
    if (mode == UeeTransportMode.ffi) {
      _ffiEngine = UeeFfiEngine.create(dataDir, libraryPath: libraryPath);
    } else {
      await _channel.invokeMethod<void>('initialize', {'dataDir': dataDir});
    }
    _initialized = true;
  }

  /// Returns the engine and component health report.
  Future<Map<String, dynamic>> health() async {
    _ensureInitialized();
    if (mode == UeeTransportMode.ffi) {
      return _ffiEngine!.health();
    }
    final res = await _channel.invokeMethod<dynamic>('health');
    return _decodeMap(res);
  }

  /// Reads a configuration value or namespace object.
  Future<Map<String, dynamic>> getConfig({
    String scope = 'host_application',
    String scopeId = 'host',
    String namespaceName = 'engine',
    String? key,
  }) async {
    _ensureInitialized();
    if (mode == UeeTransportMode.ffi) {
      return _ffiEngine!.getConfig(
        scope: scope,
        scopeId: scopeId,
        namespaceName: namespaceName,
        key: key,
      );
    }
    final res = await _channel.invokeMethod<dynamic>('getConfig', {
      'scope': scope,
      'scopeId': scopeId,
      'namespace': namespaceName,
      if (key != null) 'key': key,
    });
    return _decodeMap(res);
  }

  /// Sets a configuration value and returns `{ok, revision}` or `{ok: false, error}`.
  Future<Map<String, dynamic>> setConfig({
    String scope = 'host_application',
    String scopeId = 'host',
    String namespaceName = 'engine',
    required String key,
    required Object? value,
  }) async {
    _ensureInitialized();
    if (mode == UeeTransportMode.ffi) {
      return _ffiEngine!.setConfig(
        scope: scope,
        scopeId: scopeId,
        namespaceName: namespaceName,
        key: key,
        value: value,
      );
    }
    final res = await _channel.invokeMethod<dynamic>('setConfig', {
      'scope': scope,
      'scopeId': scopeId,
      'namespace': namespaceName,
      'key': key,
      'valueJson': jsonEncode(value),
    });
    return _decodeMap(res);
  }

  /// Installs a `.mpk` extension package via the host MethodChannel bridge.
  ///
  /// Note: The v1.0 C ABI (`uee.h`) does not export `uee_engine_install`;
  /// package installation is handled by the platform host over [MethodChannel].
  Future<String> installPackage(
    Uint8List mpkBytes, {
    bool allowLocalNetwork = false,
  }) async {
    _ensureInitialized();
    if (mode == UeeTransportMode.ffi) {
      throw UnsupportedError(
        'installPackage requires UeeTransportMode.methodChannel or host-side '
        'ExtensionEngine.install_package (not exported in v1.0 C ABI).',
      );
    }
    final pluginId = await _channel.invokeMethod<String>('installPackage', {
      'mpkBytes': mpkBytes,
      'allowLocalNetwork': allowLocalNetwork,
    });
    if (pluginId == null || pluginId.isEmpty) {
      throw StateError('installPackage returned an empty pluginId');
    }
    return pluginId;
  }

  /// Invokes a JSON-RPC 2.0 request on the capability broker for [pluginId].
  Future<Map<String, dynamic>> invokeRpc(
    String pluginId,
    Map<String, dynamic> request,
  ) async {
    _ensureInitialized();
    if (mode == UeeTransportMode.ffi) {
      return _ffiEngine!.invokeRpc(pluginId, request);
    }
    final res = await _channel.invokeMethod<dynamic>('invokeRpc', {
      'pluginId': pluginId,
      'rpcJson': jsonEncode(request),
    });
    return _decodeMap(res);
  }

  /// Releases native engine resources.
  Future<void> dispose() async {
    if (!_initialized) return;
    _initialized = false;
    if (mode == UeeTransportMode.ffi) {
      _ffiEngine?.dispose();
      _ffiEngine = null;
    } else {
      await _channel.invokeMethod<void>('dispose');
    }
  }

  void _ensureInitialized() {
    if (!_initialized) {
      throw StateError('UeeFlutterBridge.initialize() must be called first');
    }
  }

  Map<String, dynamic> _decodeMap(dynamic raw) {
    if (raw is Map<String, dynamic>) return raw;
    if (raw is Map) return Map<String, dynamic>.from(raw);
    if (raw is String) return jsonDecode(raw) as Map<String, dynamic>;
    throw StateError('Unexpected response type from UEE bridge: ${raw.runtimeType}');
  }
}
