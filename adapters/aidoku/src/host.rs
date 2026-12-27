//! Wasmtime host ABI for Aidoku `.aix` WASM modules with `uee-runtime-wasm` policy & fuel limits.

use crate::codec::encode_default_value_postcard;
use crate::rid::{
    AidokuHttpMethod, AidokuHttpRequest, AidokuHttpResponse, AidokuResource, Rid, RidTable,
};
use scraper::{Html, Selector};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use uee_core::UeeError;
use uee_runtime_wasm::{WasmCapabilityReport, WasmCapabilityValidator, WasmSecurityPolicy};
use wasmtime::{Caller, Config, Engine, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder};

/// Default memory limit for Aidoku WASM components (64 MiB).
pub const AIDOKU_MEMORY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
/// Default fuel budget per Aidoku WASM invocation.
pub const AIDOKU_DEFAULT_FUEL_LIMIT: u64 = 5_000_000;

/// Builds the default [`WasmSecurityPolicy`] for Aidoku WASM modules.
pub fn aidoku_security_policy(max_memory_bytes: usize, max_fuel: u64) -> WasmSecurityPolicy {
    let allowed_host_modules: HashSet<String> =
        ["env", "std", "net", "defaults", "html", "json", "canvas", "js"]
            .into_iter()
            .map(str::to_string)
            .collect();

    WasmSecurityPolicy {
        max_memory_bytes,
        max_fuel,
        allow_wasi: false,
        allowed_host_modules,
        allowed_host_functions: HashMap::new(),
        forbidden_wasi_functions: WasmSecurityPolicy::default().forbidden_wasi_functions,
    }
}

/// Per-store host state accessible to Aidoku WASM host imports.
pub struct AidokuStoreData {
    pub limits: StoreLimits,
    pub rids: RidTable,
    pub defaults: HashMap<String, Value>,
    pub logs: Vec<String>,
    pub rate_limit: Option<(i32, i32)>,
}

/// Result of executing an Aidoku WASM module export.
#[derive(Debug, Clone)]
pub struct AidokuExecutionResult {
    pub return_value: Option<i32>,
    pub fuel_consumed: u64,
    pub live_rids: usize,
    pub logs: Vec<String>,
    pub defaults: HashMap<String, Value>,
    pub output_resource: Option<AidokuResource>,
}

fn read_guest_bytes(caller: &mut Caller<'_, AidokuStoreData>, ptr: i32, len: i32) -> Option<Vec<u8>> {
    if ptr < 0 || len < 0 {
        return None;
    }
    let mem: Memory = caller.get_export("memory")?.into_memory()?;
    let mut buf = vec![0u8; len as usize];
    mem.read(&*caller, ptr as usize, &mut buf).ok()?;
    Some(buf)
}

fn read_guest_string(caller: &mut Caller<'_, AidokuStoreData>, ptr: i32, len: i32) -> Option<String> {
    let bytes = read_guest_bytes(caller, ptr, len)?;
    String::from_utf8(bytes).ok()
}

fn write_guest_bytes(caller: &mut Caller<'_, AidokuStoreData>, ptr: i32, data: &[u8]) -> bool {
    if ptr < 0 {
        return false;
    }
    let Some(mem) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
        return false;
    };
    mem.write(caller, ptr as usize, data).is_ok()
}

fn json_to_rid(rids: &mut RidTable, val: &Value) -> Rid {
    match val {
        Value::Null => rids.insert(AidokuResource::Null),
        Value::Bool(b) => rids.insert(AidokuResource::Bool(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                rids.insert(AidokuResource::Int(i))
            } else {
                rids.insert(AidokuResource::Float(n.as_f64().unwrap_or(0.0)))
            }
        }
        Value::String(s) => rids.insert(AidokuResource::String(s.clone())),
        Value::Array(arr) => {
            let items = arr.iter().map(|v| json_to_rid(rids, v)).collect();
            rids.insert(AidokuResource::Array(items))
        }
        Value::Object(map) => {
            let obj = map
                .iter()
                .map(|(k, v)| (k.clone(), json_to_rid(rids, v)))
                .collect();
            rids.insert(AidokuResource::Object(obj))
        }
    }
}

async fn send_http_async(
    method: reqwest::Method,
    url: String,
    headers: BTreeMap<String, String>,
    body: Option<Vec<u8>>,
    timeout: std::time::Duration,
) -> Result<AidokuHttpResponse, String> {
    let client = reqwest::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| e.to_string())?;
    let mut builder = client.request(method, &url);
    for (k, v) in &headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    if let Some(b) = body {
        builder = builder.body(b);
    }
    let resp = builder.send().await.map_err(|e| e.to_string())?;
    let status_code = resp.status().as_u16() as i32;
    let final_url = resp.url().to_string();
    let mut resp_headers = BTreeMap::new();
    for (k, v) in resp.headers() {
        if let Ok(vs) = v.to_str() {
            resp_headers.insert(k.to_string(), vs.to_string());
        }
    }
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    Ok(AidokuHttpResponse {
        url: final_url,
        status_code,
        headers: resp_headers,
        body: bytes.to_vec(),
    })
}

fn execute_http_request(req: &AidokuHttpRequest) -> AidokuHttpResponse {
    let Some(url) = req.url.as_deref() else {
        return AidokuHttpResponse {
            url: String::new(),
            status_code: -1,
            headers: BTreeMap::new(),
            body: Vec::new(),
        };
    };
    let timeout = std::time::Duration::from_secs(req.timeout_secs.unwrap_or(30));
    let method = reqwest::Method::from_bytes(req.method.as_str().as_bytes())
        .unwrap_or(reqwest::Method::GET);
    let headers = req.headers.clone();
    let body = req.body.clone();
    let url_owned = url.to_string();

    let res = if let Ok(handle) = tokio::runtime::Handle::try_current() {
        tokio::task::block_in_place(|| {
            handle.block_on(send_http_async(method, url_owned, headers, body, timeout))
        })
    } else {
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
            rt.block_on(send_http_async(method, url_owned, headers, body, timeout))
        })
        .join()
        .unwrap_or_else(|_| Err("HTTP worker panicked".into()))
    };

    res.unwrap_or_else(|_| AidokuHttpResponse {
        url: url.to_string(),
        status_code: -1,
        headers: BTreeMap::new(),
        body: Vec::new(),
    })
}

fn register_aidoku_host_imports(linker: &mut Linker<AidokuStoreData>) -> Result<(), UeeError> {
    // --- std ---
    linker
        .func_wrap("std", "destroy", |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| {
            caller.data_mut().rids.destroy(rid);
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::destroy: {e}")))?;

    linker
        .func_wrap("std", "copy", |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            let Some(res) = caller.data().rids.get(rid).cloned() else {
                return -1;
            };
            caller.data_mut().rids.insert(res)
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::copy: {e}")))?;

    linker
        .func_wrap("std", "typeof", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
            match caller.data().rids.get(rid) {
                None | Some(AidokuResource::Null) => 0,
                Some(AidokuResource::Int(_)) => 1,
                Some(AidokuResource::Float(_)) => 2,
                Some(AidokuResource::String(_)) => 3,
                Some(AidokuResource::Bool(_)) => 4,
                Some(AidokuResource::Array(_)) => 5,
                Some(AidokuResource::Object(_)) => 6,
                _ => 7,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::typeof: {e}")))?;

    linker
        .func_wrap("std", "create_null", |mut caller: Caller<'_, AidokuStoreData>| -> Rid {
            caller.data_mut().rids.insert(AidokuResource::Null)
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::create_null: {e}")))?;

    linker
        .func_wrap(
            "std",
            "create_string",
            |mut caller: Caller<'_, AidokuStoreData>, ptr: i32, len: i32| -> Rid {
                let Some(s) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                caller.data_mut().rids.insert(AidokuResource::String(s))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::create_string: {e}")))?;

    linker
        .func_wrap("std", "string_len", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::String(s)) => s.len() as i32,
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::string_len: {e}")))?;

    linker
        .func_wrap(
            "std",
            "read_string",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| {
                let Some(AidokuResource::String(s)) = caller.data().rids.get(rid).cloned() else {
                    return;
                };
                let copy_len = (len.max(0) as usize).min(s.len());
                write_guest_bytes(&mut caller, ptr, &s.as_bytes()[..copy_len]);
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::read_string: {e}")))?;

    linker
        .func_wrap("std", "create_array", |mut caller: Caller<'_, AidokuStoreData>| -> Rid {
            caller.data_mut().rids.insert(AidokuResource::Array(Vec::new()))
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::create_array: {e}")))?;

    linker
        .func_wrap("std", "array_len", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Array(arr)) => arr.len() as i32,
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::array_len: {e}")))?;

    linker
        .func_wrap(
            "std",
            "array_get",
            |caller: Caller<'_, AidokuStoreData>, rid: Rid, idx: i32| -> Rid {
                match caller.data().rids.get(rid) {
                    Some(AidokuResource::Array(arr)) if idx >= 0 => {
                        arr.get(idx as usize).copied().unwrap_or(-1)
                    }
                    _ => -1,
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::array_get: {e}")))?;

    linker
        .func_wrap(
            "std",
            "array_append",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, val_rid: Rid| {
                if let Some(AidokuResource::Array(arr)) = caller.data_mut().rids.get_mut(rid) {
                    arr.push(val_rid);
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::array_append: {e}")))?;

    linker
        .func_wrap("std", "create_object", |mut caller: Caller<'_, AidokuStoreData>| -> Rid {
            caller
                .data_mut()
                .rids
                .insert(AidokuResource::Object(BTreeMap::new()))
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::create_object: {e}")))?;

    linker
        .func_wrap("std", "object_len", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Object(obj)) => obj.len() as i32,
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::object_len: {e}")))?;

    linker
        .func_wrap(
            "std",
            "object_get",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| -> Rid {
                let Some(key) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                match caller.data().rids.get(rid) {
                    Some(AidokuResource::Object(obj)) => obj.get(&key).copied().unwrap_or(-1),
                    _ => -1,
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::object_get: {e}")))?;

    linker
        .func_wrap(
            "std",
            "object_set",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32, val_rid: Rid| {
                let Some(key) = read_guest_string(&mut caller, ptr, len) else {
                    return;
                };
                if let Some(AidokuResource::Object(obj)) = caller.data_mut().rids.get_mut(rid) {
                    obj.insert(key, val_rid);
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::object_set: {e}")))?;

    linker
        .func_wrap("std", "read_int", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i64 {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Int(i)) => *i,
                Some(AidokuResource::Float(f)) => *f as i64,
                Some(AidokuResource::Bool(b)) => i64::from(*b),
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::read_int: {e}")))?;

    linker
        .func_wrap("std", "read_float", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> f64 {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Float(f)) => *f,
                Some(AidokuResource::Int(i)) => *i as f64,
                _ => -1.0,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::read_float: {e}")))?;

    linker
        .func_wrap("std", "read_bool", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Bool(b)) => i32::from(*b),
                Some(AidokuResource::Int(i)) => i32::from(*i != 0),
                _ => 0,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking std::read_bool: {e}")))?;

    linker
        .func_wrap(
            "std",
            "buffer_len",
            |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
                caller
                    .data()
                    .rids
                    .buffer_bytes(rid)
                    .map(|b| b.len() as i32)
                    .unwrap_or(-1)
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::buffer_len: {e}")))?;

    linker
        .func_wrap(
            "std",
            "read_buffer",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| -> i32 {
                let Some(bytes) = caller.data().rids.buffer_bytes(rid).map(|b| b.to_vec()) else {
                    return -1;
                };
                let copy_len = (len.max(0) as usize).min(bytes.len());
                if write_guest_bytes(&mut caller, ptr, &bytes[..copy_len]) {
                    copy_len as i32
                } else {
                    -1
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking std::read_buffer: {e}")))?;

    // --- net ---
    linker
        .func_wrap(
            "net",
            "init",
            |mut caller: Caller<'_, AidokuStoreData>, method_code: i32| -> Rid {
                let req = AidokuHttpRequest::new(AidokuHttpMethod::from_code(method_code));
                caller.data_mut().rids.insert(AidokuResource::Request(req))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::init: {e}")))?;

    linker
        .func_wrap(
            "net",
            "set_url",
            |mut caller: Caller<'_, AidokuStoreData>, req_rid: Rid, ptr: i32, len: i32| {
                let Some(url) = read_guest_string(&mut caller, ptr, len) else {
                    return;
                };
                if let Some(AidokuResource::Request(req)) = caller.data_mut().rids.get_mut(req_rid) {
                    req.url = Some(url);
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::set_url: {e}")))?;

    linker
        .func_wrap(
            "net",
            "set_header",
            |mut caller: Caller<'_, AidokuStoreData>,
             req_rid: Rid,
             key_ptr: i32,
             key_len: i32,
             val_ptr: i32,
             val_len: i32| {
                let Some(key) = read_guest_string(&mut caller, key_ptr, key_len) else {
                    return;
                };
                let Some(val) = read_guest_string(&mut caller, val_ptr, val_len) else {
                    return;
                };
                if let Some(AidokuResource::Request(req)) = caller.data_mut().rids.get_mut(req_rid) {
                    req.headers.insert(key, val);
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::set_header: {e}")))?;

    linker
        .func_wrap(
            "net",
            "set_rate_limit",
            |mut caller: Caller<'_, AidokuStoreData>, permits: i32, period: i32| {
                caller.data_mut().rate_limit = Some((permits, period));
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::set_rate_limit: {e}")))?;

    linker
        .func_wrap(
            "net",
            "get_status_code",
            |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
                match caller.data().rids.get(rid) {
                    Some(AidokuResource::Response(resp)) => resp.status_code,
                    Some(AidokuResource::Request(req)) => req
                        .response_rid
                        .and_then(|r| caller.data().rids.get(r))
                        .and_then(|r| match r {
                            AidokuResource::Response(resp) => Some(resp.status_code),
                            _ => None,
                        })
                        .unwrap_or(-1),
                    _ => -1,
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::get_status_code: {e}")))?;

    linker
        .func_wrap(
            "net",
            "set_body",
            |mut caller: Caller<'_, AidokuStoreData>, req_rid: Rid, ptr: i32, len: i32| {
                let Some(body) = read_guest_bytes(&mut caller, ptr, len) else {
                    return;
                };
                if let Some(AidokuResource::Request(req)) = caller.data_mut().rids.get_mut(req_rid) {
                    req.body = Some(body);
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::set_body: {e}")))?;

    linker
        .func_wrap("net", "send", |mut caller: Caller<'_, AidokuStoreData>, req_rid: Rid| {
            let Some(AidokuResource::Request(req)) = caller.data().rids.get(req_rid).cloned() else {
                return;
            };
            let resp = execute_http_request(&req);
            let resp_rid = caller.data_mut().rids.insert(AidokuResource::Response(resp));
            if let Some(AidokuResource::Request(req_mut)) = caller.data_mut().rids.get_mut(req_rid) {
                req_mut.response_rid = Some(resp_rid);
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking net::send: {e}")))?;

    linker
        .func_wrap("net", "close", |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| {
            caller.data_mut().rids.destroy(rid);
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking net::close: {e}")))?;

    let get_resp_bytes = |caller: &Caller<'_, AidokuStoreData>, rid: Rid| -> Option<Vec<u8>> {
        match caller.data().rids.get(rid) {
            Some(AidokuResource::Response(resp)) => Some(resp.body.clone()),
            Some(AidokuResource::Request(req)) => req
                .response_rid
                .and_then(|r| caller.data().rids.get(r))
                .and_then(|r| match r {
                    AidokuResource::Response(resp) => Some(resp.body.clone()),
                    _ => None,
                }),
            _ => None,
        }
    };

    linker
        .func_wrap("net", "data_len", move |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
            get_resp_bytes(&caller, rid).map(|b| b.len() as i32).unwrap_or(-1)
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking net::data_len: {e}")))?;

    linker
        .func_wrap(
            "net",
            "get_data_size",
            move |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> i32 {
                get_resp_bytes(&caller, rid).map(|b| b.len() as i32).unwrap_or(-1)
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::get_data_size: {e}")))?;

    linker
        .func_wrap(
            "net",
            "get_data",
            move |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| {
                let Some(bytes) = get_resp_bytes(&caller, rid) else {
                    return;
                };
                let copy_len = (len.max(0) as usize).min(bytes.len());
                write_guest_bytes(&mut caller, ptr, &bytes[..copy_len]);
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::get_data: {e}")))?;

    linker
        .func_wrap("net", "json", move |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            let Some(bytes) = get_resp_bytes(&caller, rid) else {
                return -1;
            };
            let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
                return -1;
            };
            json_to_rid(&mut caller.data_mut().rids, &val)
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking net::json: {e}")))?;

    linker
        .func_wrap("net", "html", move |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            let Some(bytes) = get_resp_bytes(&caller, rid) else {
                return -1;
            };
            let html = String::from_utf8_lossy(&bytes).into_owned();
            caller.data_mut().rids.insert(AidokuResource::Html(html))
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking net::html: {e}")))?;

    linker
        .func_wrap(
            "net",
            "get_header",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| -> Rid {
                let Some(key) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                let key_lower = key.to_ascii_lowercase();
                let resp = match caller.data().rids.get(rid) {
                    Some(AidokuResource::Response(r)) => Some(r.clone()),
                    Some(AidokuResource::Request(req)) => req
                        .response_rid
                        .and_then(|r| caller.data().rids.get(r))
                        .and_then(|r| match r {
                            AidokuResource::Response(resp) => Some(resp.clone()),
                            _ => None,
                        }),
                    _ => None,
                };
                let Some(resp) = resp else {
                    return -1;
                };
                let Some(val) = resp
                    .headers
                    .iter()
                    .find(|(k, _)| k.to_ascii_lowercase() == key_lower)
                    .map(|(_, v)| v.clone())
                else {
                    return -1;
                };
                caller.data_mut().rids.insert(AidokuResource::String(val))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking net::get_header: {e}")))?;

    linker
        .func_wrap("net", "get_url", |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            let url = match caller.data().rids.get(rid) {
                Some(AidokuResource::Response(r)) => Some(r.url.clone()),
                Some(AidokuResource::Request(req)) => req.url.clone(),
                _ => None,
            };
            let Some(url) = url else {
                return -1;
            };
            caller.data_mut().rids.insert(AidokuResource::String(url))
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking net::get_url: {e}")))?;

    // --- html ---
    linker
        .func_wrap(
            "html",
            "parse",
            |mut caller: Caller<'_, AidokuStoreData>, ptr: i32, len: i32| -> Rid {
                let Some(html) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                caller.data_mut().rids.insert(AidokuResource::Html(html))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking html::parse: {e}")))?;

    linker
        .func_wrap(
            "html",
            "parse_fragment",
            |mut caller: Caller<'_, AidokuStoreData>, ptr: i32, len: i32| -> Rid {
                let Some(html) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                caller.data_mut().rids.insert(AidokuResource::Html(html))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking html::parse_fragment: {e}")))?;

    linker
        .func_wrap(
            "html",
            "select",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| -> Rid {
                let Some(sel_str) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                let Some(AidokuResource::Html(raw)) = caller.data().rids.get(rid).cloned() else {
                    return -1;
                };
                let Ok(selector) = Selector::parse(&sel_str) else {
                    return -1;
                };
                let doc = Html::parse_document(&raw);
                let matches: Vec<Rid> = doc
                    .select(&selector)
                    .map(|el| {
                        let html_str = el.html();
                        caller.data_mut().rids.insert(AidokuResource::Html(html_str))
                    })
                    .collect();
                caller.data_mut().rids.insert(AidokuResource::Array(matches))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking html::select: {e}")))?;

    linker
        .func_wrap(
            "html",
            "attr",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid, ptr: i32, len: i32| -> Rid {
                let Some(attr_name) = read_guest_string(&mut caller, ptr, len) else {
                    return -1;
                };
                let Some(AidokuResource::Html(raw)) = caller.data().rids.get(rid).cloned() else {
                    return -1;
                };
                let frag = Html::parse_fragment(&raw);
                let val = frag
                    .root_element()
                    .descendants()
                    .find_map(|node| node.value().as_element().and_then(|el| el.attr(&attr_name)))
                    .map(str::to_string);
                match val {
                    Some(v) => caller.data_mut().rids.insert(AidokuResource::String(v)),
                    None => -1,
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking html::attr: {e}")))?;

    linker
        .func_wrap("html", "first", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Array(arr)) => arr.first().copied().unwrap_or(-1),
                Some(AidokuResource::Html(_)) => rid,
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking html::first: {e}")))?;

    linker
        .func_wrap("html", "last", |caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            match caller.data().rids.get(rid) {
                Some(AidokuResource::Array(arr)) => arr.last().copied().unwrap_or(-1),
                Some(AidokuResource::Html(_)) => rid,
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking html::last: {e}")))?;

    linker
        .func_wrap("html", "array", |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            match caller.data().rids.get(rid).cloned() {
                Some(AidokuResource::Array(_)) => rid,
                Some(AidokuResource::Html(_)) => caller.data_mut().rids.insert(AidokuResource::Array(vec![rid])),
                _ => -1,
            }
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking html::array: {e}")))?;

    linker
        .func_wrap("html", "html", |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
            let Some(AidokuResource::Html(raw)) = caller.data().rids.get(rid).cloned() else {
                return -1;
            };
            caller.data_mut().rids.insert(AidokuResource::String(raw))
        })
        .map_err(|e| UeeError::Internal(format!("Failed linking html::html: {e}")))?;

    linker
        .func_wrap(
            "html",
            "outer_html",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
                let Some(AidokuResource::Html(raw)) = caller.data().rids.get(rid).cloned() else {
                    return -1;
                };
                caller.data_mut().rids.insert(AidokuResource::String(raw))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking html::outer_html: {e}")))?;

    // --- json ---
    linker
        .func_wrap(
            "json",
            "parse",
            |mut caller: Caller<'_, AidokuStoreData>, ptr: i32, len: i32| -> Rid {
                let Some(bytes) = read_guest_bytes(&mut caller, ptr, len) else {
                    return -1;
                };
                let Ok(val) = serde_json::from_slice::<Value>(&bytes) else {
                    return -1;
                };
                json_to_rid(&mut caller.data_mut().rids, &val)
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking json::parse: {e}")))?;

    linker
        .func_wrap(
            "html",
            "text",
            |mut caller: Caller<'_, AidokuStoreData>, rid: Rid| -> Rid {
                let Some(AidokuResource::Html(raw)) = caller.data().rids.get(rid).cloned() else {
                    return -1;
                };
                // Strip simple HTML tags for lightweight text extraction.
                let mut text = String::with_capacity(raw.len());
                let mut in_tag = false;
                for ch in raw.chars() {
                    match ch {
                        '<' => in_tag = true,
                        '>' => in_tag = false,
                        _ if !in_tag => text.push(ch),
                        _ => {}
                    }
                }
                caller
                    .data_mut()
                    .rids
                    .insert(AidokuResource::String(text.trim().to_string()))
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking html::text: {e}")))?;

    // --- defaults ---
    linker
        .func_wrap(
            "defaults",
            "get",
            |mut caller: Caller<'_, AidokuStoreData>, key_ptr: i32, key_len: i32| -> Rid {
                let Some(key) = read_guest_string(&mut caller, key_ptr, key_len) else {
                    return -1;
                };
                let Some(val) = caller.data().defaults.get(&key).cloned() else {
                    return -1;
                };
                match encode_default_value_postcard(&val) {
                    Ok(bytes) => caller.data_mut().rids.insert(AidokuResource::Bytes(bytes)),
                    Err(_) => -1,
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking defaults::get: {e}")))?;

    linker
        .func_wrap(
            "defaults",
            "set",
            |mut caller: Caller<'_, AidokuStoreData>, key_ptr: i32, key_len: i32, val_rid: Rid| {
                let Some(key) = read_guest_string(&mut caller, key_ptr, key_len) else {
                    return;
                };
                if let Some(AidokuResource::String(s)) = caller.data().rids.get(val_rid).cloned() {
                    caller.data_mut().defaults.insert(key, Value::String(s));
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking defaults::set: {e}")))?;

    // --- env ---
    linker
        .func_wrap(
            "env",
            "print",
            |mut caller: Caller<'_, AidokuStoreData>, ptr: i32, len: i32| {
                if let Some(msg) = read_guest_string(&mut caller, ptr, len) {
                    caller.data_mut().logs.push(msg);
                }
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking env::print: {e}")))?;

    linker
        .func_wrap(
            "env",
            "abort",
            |mut caller: Caller<'_, AidokuStoreData>,
             msg_ptr: i32,
             msg_len: i32,
             _file_ptr: i32,
             _file_len: i32,
             line: i32,
             col: i32| {
                let msg = read_guest_string(&mut caller, msg_ptr, msg_len)
                    .unwrap_or_else(|| "WASM abort".into());
                caller
                    .data_mut()
                    .logs
                    .push(format!("ABORT at {line}:{col}: {msg}"));
            },
        )
        .map_err(|e| UeeError::Internal(format!("Failed linking env::abort: {e}")))?;

    Ok(())
}

/// Wasmtime-backed Aidoku host runtime enforcing `uee-runtime-wasm` capability and fuel limits.
pub struct AidokuWasmHost {
    engine: Engine,
    policy: WasmSecurityPolicy,
    fuel_limit: u64,
}

impl AidokuWasmHost {
    /// Creates a new [`AidokuWasmHost`] with the default 64 MiB memory limit and fuel budget.
    pub fn new() -> Result<Self, UeeError> {
        Self::with_limits(AIDOKU_MEMORY_LIMIT_BYTES, AIDOKU_DEFAULT_FUEL_LIMIT)
    }

    /// Creates a new [`AidokuWasmHost`] with explicit memory and fuel limits.
    pub fn with_limits(max_memory_bytes: usize, fuel_limit: u64) -> Result<Self, UeeError> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)
            .map_err(|e| UeeError::Internal(format!("Failed creating Wasmtime engine: {e}")))?;
        let policy = aidoku_security_policy(max_memory_bytes, fuel_limit);

        Ok(Self {
            engine,
            policy,
            fuel_limit,
        })
    }

    /// Validates a WASM or WAT module against the Aidoku security policy without executing it.
    pub fn validate_bytes(&self, wasm_or_wat: &[u8]) -> Result<WasmCapabilityReport, UeeError> {
        let module = Module::new(&self.engine, wasm_or_wat)
            .map_err(|e| UeeError::Validation(format!("Invalid Aidoku WASM module: {e}")))?;
        WasmCapabilityValidator::validate_module(&module, &self.policy, self.fuel_limit)
    }

    /// Executes an exported WASM function (`() -> ()`, `() -> i32`, or `(i32) -> i32`)
    /// with Aidoku host imports, memory limits, and fuel metering.
    pub fn execute_export(
        &self,
        wasm_or_wat: &[u8],
        export_name: &str,
        arg: Option<i32>,
        defaults: HashMap<String, Value>,
    ) -> Result<AidokuExecutionResult, UeeError> {
        let module = Module::new(&self.engine, wasm_or_wat)
            .map_err(|e| UeeError::Validation(format!("Invalid Aidoku WASM module: {e}")))?;
        WasmCapabilityValidator::validate_module(&module, &self.policy, self.fuel_limit)?;

        let mut linker = Linker::new(&self.engine);
        register_aidoku_host_imports(&mut linker)?;

        let limits = StoreLimitsBuilder::new()
            .memory_size(self.policy.max_memory_bytes)
            .build();
        let data = AidokuStoreData {
            limits,
            rids: RidTable::new(),
            defaults,
            logs: Vec::new(),
            rate_limit: None,
        };
        let mut store = Store::new(&self.engine, data);
        store.limiter(|s| &mut s.limits);
        store
            .set_fuel(self.fuel_limit)
            .map_err(|e| UeeError::Internal(format!("Failed setting WASM fuel: {e}")))?;

        let instance = linker
            .instantiate(&mut store, &module)
            .map_err(|e| UeeError::Internal(format!("Aidoku WASM instantiation failed: {e}")))?;

        let return_value = if let Some(input) = arg {
            let func = instance
                .get_typed_func::<i32, i32>(&mut store, export_name)
                .map_err(|_| {
                    UeeError::Validation(format!("WASM export '{export_name}(i32)->i32' not found"))
                })?;
            let out = func
                .call(&mut store, input)
                .map_err(|e| UeeError::Timeout(format!("WASM trap or fuel exhausted: {e}")))?;
            Some(out)
        } else if let Ok(func) = instance.get_typed_func::<(), i32>(&mut store, export_name) {
            let out = func
                .call(&mut store, ())
                .map_err(|e| UeeError::Timeout(format!("WASM trap or fuel exhausted: {e}")))?;
            Some(out)
        } else if let Ok(func) = instance.get_typed_func::<(), ()>(&mut store, export_name) {
            func.call(&mut store, ())
                .map_err(|e| UeeError::Timeout(format!("WASM trap or fuel exhausted: {e}")))?;
            None
        } else {
            return Err(UeeError::Validation(format!(
                "WASM export '{export_name}' not found"
            )));
        };

        let remaining_fuel = store.get_fuel().unwrap_or(0);
        let fuel_consumed = self.fuel_limit.saturating_sub(remaining_fuel);
        let data = store.into_data();
        let output_resource = return_value.and_then(|rid| data.rids.get(rid).cloned());

        Ok(AidokuExecutionResult {
            return_value,
            fuel_consumed,
            live_rids: data.rids.len(),
            logs: data.logs,
            defaults: data.defaults,
            output_resource,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decode_postcard;

    #[test]
    fn executes_wat_module_using_aidoku_rid_host_imports() {
        let wat = r#"
            (module
                (import "net" "init" (func $net_init (param i32) (result i32)))
                (import "std" "destroy" (func $std_destroy (param i32)))
                (import "html" "parse" (func $html_parse (param i32 i32) (result i32)))
                (import "html" "text" (func $html_text (param i32) (result i32)))
                (import "defaults" "get" (func $defaults_get (param i32 i32) (result i32)))
                (import "std" "buffer_len" (func $buf_len (param i32) (result i32)))

                (memory (export "memory") 1)
                (data (i32.const 0) "<p>Hello Aidoku</p>")
                (data (i32.const 32) "lang")

                (func (export "test_lifecycle") (result i32)
                    (local $req_rid i32)
                    (local $html_rid i32)
                    (local $text_rid i32)
                    (local $def_rid i32)

                    ;; Create and destroy a net request Rid
                    (local.set $req_rid (call $net_init (i32.const 0)))
                    (call $std_destroy (local.get $req_rid))

                    ;; Parse HTML and extract text Rid
                    (local.set $html_rid (call $html_parse (i32.const 0) (i32.const 19)))
                    (local.set $text_rid (call $html_text (local.get $html_rid)))
                    (call $std_destroy (local.get $html_rid))

                    ;; Read defaults::get("lang")
                    (local.set $def_rid (call $defaults_get (i32.const 32) (i32.const 4)))
                    (drop (call $buf_len (local.get $def_rid)))
                    (call $std_destroy (local.get $def_rid))

                    ;; Return text_rid so host can inspect the extracted string
                    (local.get $text_rid)
                )
            )
        "#;

        let host = AidokuWasmHost::new().unwrap();
        let mut defaults = HashMap::new();
        defaults.insert("lang".into(), Value::String("en".into()));

        let res = host
            .execute_export(wat.as_bytes(), "test_lifecycle", None, defaults)
            .unwrap();

        assert_eq!(res.return_value, Some(3));
        assert_eq!(res.live_rids, 1);
        assert!(res.fuel_consumed > 0);
        assert_eq!(
            res.output_resource,
            Some(AidokuResource::String("Hello Aidoku".into()))
        );
    }

    #[test]
    fn defaults_get_encodes_postcard_bytes_into_rid_table() {
        let wat = r#"
            (module
                (import "defaults" "get" (func $defaults_get (param i32 i32) (result i32)))
                (memory (export "memory") 1)
                (data (i32.const 0) "quality")
                (func (export "get_quality") (result i32)
                    (call $defaults_get (i32.const 0) (i32.const 7))
                )
            )
        "#;

        let host = AidokuWasmHost::new().unwrap();
        let mut defaults = HashMap::new();
        defaults.insert("quality".into(), Value::String("hd".into()));

        let res = host
            .execute_export(wat.as_bytes(), "get_quality", None, defaults)
            .unwrap();

        match res.output_resource {
            Some(AidokuResource::Bytes(bytes)) => {
                let decoded: String = decode_postcard(&bytes).unwrap();
                assert_eq!(decoded, "hd");
            }
            other => panic!("Expected AidokuResource::Bytes, got {other:?}"),
        }
    }

    #[test]
    fn rejects_unauthorized_host_module_and_excessive_memory() {
        let host = AidokuWasmHost::with_limits(65_536, 100_000).unwrap();

        let bad_import_wat = r#"(module (import "evil" "steal" (func)))"#;
        let err = host.validate_bytes(bad_import_wat.as_bytes()).unwrap_err();
        assert!(matches!(err, UeeError::Security(_)));

        let big_mem_wat = r#"(module (memory (export "memory") 4))"#;
        let err_mem = host.validate_bytes(big_mem_wat.as_bytes()).unwrap_err();
        assert!(matches!(err_mem, UeeError::QuotaExceeded(_)));
    }
}
