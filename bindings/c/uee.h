#ifndef UEE_H
#define UEE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Expected C ABI version returned by uee_abi_version() (v1.0 = 0x00010000).
 */
#define UEE_ABI_VERSION 0x00010000u

/**
 * Opaque handle to an embedded Universal Extension Engine (UEE) instance.
 */
typedef struct UeeExtensionEngine UeeExtensionEngine;

/**
 * Returns the UEE C ABI version (0x00010000 for v1.0).
 */
uint32_t uee_abi_version(void);

/**
 * Creates and initializes a new UEE engine instance backed by `data_dir`.
 * Returns NULL if `data_dir` is NULL, invalid UTF-8, or initialization fails.
 * The caller owns the returned handle and must release it with `uee_engine_destroy`.
 */
UeeExtensionEngine *uee_engine_create(const char *data_dir);

/**
 * Invokes a JSON-RPC 2.0 request on the capability broker for `plugin_id`.
 * Returns a newly allocated UTF-8 JSON response string, or NULL on invalid args.
 * The caller must free the returned string using `uee_engine_free_string`.
 */
char *uee_engine_invoke_rpc(
    UeeExtensionEngine *engine,
    const char *plugin_id,
    const char *rpc_json
);

/**
 * Returns the engine and component health report as a UTF-8 JSON string,
 * or NULL if `engine` is NULL.
 * The caller must free the returned string using `uee_engine_free_string`.
 */
char *uee_engine_health(UeeExtensionEngine *engine);

/**
 * Reads a configuration value (or full namespace object when `key` is NULL/empty).
 * `scope` defaults to "host_application" when NULL/empty.
 * Returns a UTF-8 JSON string (`{"ok":true,"value":...}` or `{"ok":false,"error":...}`),
 * or NULL if `engine` is NULL.
 * The caller must free the returned string using `uee_engine_free_string`.
 */
char *uee_engine_get_config(
    UeeExtensionEngine *engine,
    const char *scope,
    const char *scope_id,
    const char *ns,
    const char *key
);

/**
 * Sets a single configuration key from a JSON-encoded `value_json` string.
 * Returns a UTF-8 JSON string (`{"ok":true,"revision":N}` or `{"ok":false,"error":...}`),
 * or NULL if `engine`, `key`, or `value_json` is NULL.
 * The caller must free the returned string using `uee_engine_free_string`.
 */
char *uee_engine_set_config(
    UeeExtensionEngine *engine,
    const char *scope,
    const char *scope_id,
    const char *ns,
    const char *key,
    const char *value_json
);

/**
 * Frees a C string previously returned by any `uee_engine_*` function.
 * Safe to call with NULL.
 */
void uee_engine_free_string(char *ptr);

/**
 * Destroys an engine instance created by `uee_engine_create`.
 * Safe to call with NULL.
 */
void uee_engine_destroy(UeeExtensionEngine *engine);

#ifdef __cplusplus
}
#endif

#endif /* UEE_H */
