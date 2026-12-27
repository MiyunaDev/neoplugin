// Built-in UEE LNReader Compatibility Polyfills (QuickJS)
// Provides: @libs/fetch, @libs/storage, @libs/novelStatus, @libs/filterInputs,
// @libs/isAbsoluteUrl, @libs/defaultCover, cheerio, URL, URLSearchParams,
// TextEncoder, TextDecoder, btoa, atob, console.

(function(global) {
  "use strict";

  // ---------------------------------------------------------------------------
  // console (safe no-op / log buffer if not already defined)
  // ---------------------------------------------------------------------------
  if (!global.console) {
    global.console = {
      log: function() {},
      info: function() {},
      warn: function() {},
      error: function() {},
      debug: function() {}
    };
  }

  // ---------------------------------------------------------------------------
  // btoa / atob / TextEncoder / TextDecoder
  // ---------------------------------------------------------------------------
  const __B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=";

  if (typeof global.btoa !== "function") {
    global.btoa = function(input) {
      const str = String(input);
      let output = "";
      for (let i = 0; i < str.length; i += 3) {
        const c1 = str.charCodeAt(i) & 0xff;
        const hasC2 = i + 1 < str.length;
        const hasC3 = i + 2 < str.length;
        const c2 = hasC2 ? str.charCodeAt(i + 1) & 0xff : 0;
        const c3 = hasC3 ? str.charCodeAt(i + 2) & 0xff : 0;
        const e1 = c1 >> 2;
        const e2 = ((c1 & 3) << 4) | (c2 >> 4);
        const e3 = hasC2 ? (((c2 & 15) << 2) | (c3 >> 6)) : 64;
        const e4 = hasC3 ? (c3 & 63) : 64;
        output += __B64.charAt(e1) + __B64.charAt(e2) + __B64.charAt(e3) + __B64.charAt(e4);
      }
      return output;
    };
  }

  if (typeof global.atob !== "function") {
    global.atob = function(input) {
      const str = String(input).replace(/[\t\n\f\r =]+/g, "");
      let output = "";
      for (let i = 0; i < str.length; i += 4) {
        const e1 = __B64.indexOf(str.charAt(i));
        const e2 = __B64.indexOf(str.charAt(i + 1));
        const e3 = i + 2 < str.length ? __B64.indexOf(str.charAt(i + 2)) : 64;
        const e4 = i + 3 < str.length ? __B64.indexOf(str.charAt(i + 3)) : 64;
        const c1 = (e1 << 2) | (e2 >> 4);
        output += String.fromCharCode(c1);
        if (e3 !== 64 && e3 !== -1) {
          const c2 = ((e2 & 15) << 4) | (e3 >> 2);
          output += String.fromCharCode(c2);
        }
        if (e4 !== 64 && e4 !== -1) {
          const c3 = ((e3 & 3) << 6) | e4;
          output += String.fromCharCode(c3);
        }
      }
      return output;
    };
  }

  if (typeof global.TextEncoder !== "function") {
    global.TextEncoder = function TextEncoder() {};
    global.TextEncoder.prototype.encode = function(str) {
      const s = String(str || "");
      const bytes = [];
      for (let i = 0; i < s.length; i++) {
        let code = s.charCodeAt(i);
        if (code < 0x80) {
          bytes.push(code);
        } else if (code < 0x800) {
          bytes.push(0xc0 | (code >> 6), 0x80 | (code & 0x3f));
        } else if (code >= 0xd800 && code <= 0xdbff && i + 1 < s.length) {
          const next = s.charCodeAt(++i);
          const cp = 0x10000 + (((code - 0xd800) << 10) | (next - 0xdc00));
          bytes.push(
            0xf0 | (cp >> 18),
            0x80 | ((cp >> 12) & 0x3f),
            0x80 | ((cp >> 6) & 0x3f),
            0x80 | (cp & 0x3f)
          );
        } else {
          bytes.push(0xe0 | (code >> 12), 0x80 | ((code >> 6) & 0x3f), 0x80 | (code & 0x3f));
        }
      }
      return new Uint8Array(bytes);
    };
  }

  if (typeof global.TextDecoder !== "function") {
    global.TextDecoder = function TextDecoder() {};
    global.TextDecoder.prototype.decode = function(bytes) {
      if (!bytes) return "";
      const arr = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
      let out = "";
      for (let i = 0; i < arr.length;) {
        const b0 = arr[i++];
        if (b0 < 0x80) {
          out += String.fromCharCode(b0);
        } else if ((b0 & 0xe0) === 0xc0 && i < arr.length) {
          const b1 = arr[i++];
          out += String.fromCharCode(((b0 & 0x1f) << 6) | (b1 & 0x3f));
        } else if ((b0 & 0xf0) === 0xe0 && i + 1 < arr.length) {
          const b1 = arr[i++];
          const b2 = arr[i++];
          out += String.fromCharCode(((b0 & 0x0f) << 12) | ((b1 & 0x3f) << 6) | (b2 & 0x3f));
        } else if ((b0 & 0xf8) === 0xf0 && i + 2 < arr.length) {
          const b1 = arr[i++];
          const b2 = arr[i++];
          const b3 = arr[i++];
          const cp = (((b0 & 0x07) << 18) | ((b1 & 0x3f) << 12) | ((b2 & 0x3f) << 6) | (b3 & 0x3f)) - 0x10000;
          out += String.fromCharCode(0xd800 + (cp >> 10), 0xdc00 + (cp & 0x3ff));
        }
      }
      return out;
    };
  }

  // ---------------------------------------------------------------------------
  // URLSearchParams & URL polyfills
  // ---------------------------------------------------------------------------
  function URLSearchParams(init) {
    this._entries = [];
    if (typeof init === "string") {
      const q = init.charAt(0) === "?" ? init.slice(1) : init;
      if (q.length > 0) {
        const parts = q.split("&");
        for (let i = 0; i < parts.length; i++) {
          const part = parts[i];
          if (!part) continue;
          const eq = part.indexOf("=");
          const k = eq === -1 ? part : part.slice(0, eq);
          const v = eq === -1 ? "" : part.slice(eq + 1);
          this._entries.push([
            decodeURIComponent(k.replace(/\+/g, " ")),
            decodeURIComponent(v.replace(/\+/g, " "))
          ]);
        }
      }
    } else if (Array.isArray(init)) {
      for (let i = 0; i < init.length; i++) {
        if (Array.isArray(init[i]) && init[i].length >= 2) {
          this._entries.push([String(init[i][0]), String(init[i][1])]);
        }
      }
    } else if (init && typeof init === "object") {
      const keys = Object.keys(init);
      for (let i = 0; i < keys.length; i++) {
        this._entries.push([keys[i], String(init[keys[i]])]);
      }
    }
  }

  URLSearchParams.prototype.append = function(name, value) {
    this._entries.push([String(name), String(value)]);
  };

  URLSearchParams.prototype.delete = function(name) {
    const key = String(name);
    this._entries = this._entries.filter(function(e) { return e[0] !== key; });
  };

  URLSearchParams.prototype.get = function(name) {
    const key = String(name);
    for (let i = 0; i < this._entries.length; i++) {
      if (this._entries[i][0] === key) return this._entries[i][1];
    }
    return null;
  };

  URLSearchParams.prototype.getAll = function(name) {
    const key = String(name);
    const out = [];
    for (let i = 0; i < this._entries.length; i++) {
      if (this._entries[i][0] === key) out.push(this._entries[i][1]);
    }
    return out;
  };

  URLSearchParams.prototype.has = function(name) {
    return this.get(name) !== null;
  };

  URLSearchParams.prototype.set = function(name, value) {
    const key = String(name);
    const val = String(value);
    let replaced = false;
    const next = [];
    for (let i = 0; i < this._entries.length; i++) {
      if (this._entries[i][0] === key) {
        if (!replaced) {
          next.push([key, val]);
          replaced = true;
        }
      } else {
        next.push(this._entries[i]);
      }
    }
    if (!replaced) next.push([key, val]);
    this._entries = next;
  };

  URLSearchParams.prototype.keys = function() {
    return this._entries.map(function(e) { return e[0]; });
  };

  URLSearchParams.prototype.values = function() {
    return this._entries.map(function(e) { return e[1]; });
  };

  URLSearchParams.prototype.entries = function() {
    return this._entries.slice();
  };

  URLSearchParams.prototype.forEach = function(cb, thisArg) {
    for (let i = 0; i < this._entries.length; i++) {
      cb.call(thisArg, this._entries[i][1], this._entries[i][0], this);
    }
  };

  URLSearchParams.prototype.toString = function() {
    return this._entries.map(function(e) {
      return encodeURIComponent(e[0]) + "=" + encodeURIComponent(e[1]);
    }).join("&");
  };

  function normalizePathname(p) {
    if (!p) return "/";
    const parts = p.split("/");
    const stack = [];
    for (let i = 0; i < parts.length; i++) {
      const seg = parts[i];
      if (seg === "" || seg === ".") {
        if (i === 0) stack.push("");
      } else if (seg === "..") {
        if (stack.length > 1) stack.pop();
      } else {
        stack.push(seg);
      }
    }
    let res = stack.join("/");
    if (res.charAt(0) !== "/") res = "/" + res;
    if (p.length > 1 && p.charAt(p.length - 1) === "/" && res.charAt(res.length - 1) !== "/") {
      res += "/";
    }
    return res;
  }

  function URL(input, base) {
    let raw = String(input || "");
    const absMatch = /^([a-zA-Z][a-zA-Z0-9+.-]*):\/\/([^/?#]*)([^?#]*)(\?[^#]*)?(#.*)?$/.exec(raw);
    let protocol, host, pathname, searchStr, hash;
    if (absMatch) {
      protocol = absMatch[1].toLowerCase() + ":";
      host = absMatch[2];
      pathname = absMatch[3] || "/";
      searchStr = absMatch[4] || "";
      hash = absMatch[5] || "";
    } else if (base !== undefined) {
      const b = base instanceof URL ? base : new URL(base);
      protocol = b.protocol;
      host = b.host;
      if (raw.indexOf("//") === 0) {
        const rest = raw.slice(2);
        const m2 = /^([^/?#]*)([^?#]*)(\?[^#]*)?(#.*)?$/.exec(rest);
        host = m2[1];
        pathname = m2[2] || "/";
        searchStr = m2[3] || "";
        hash = m2[4] || "";
      } else {
        const mRel = /^([^?#]*)(\?[^#]*)?(#.*)?$/.exec(raw);
        const relPath = mRel[1] || "";
        searchStr = mRel[2] || "";
        hash = mRel[3] || "";
        if (relPath === "") {
          pathname = b.pathname;
          if (!searchStr) searchStr = b.search;
        } else if (relPath.charAt(0) === "/") {
          pathname = normalizePathname(relPath);
        } else {
          const baseDir = b.pathname.replace(/\/[^/]*$/, "/");
          pathname = normalizePathname(baseDir + relPath);
        }
      }
    } else {
      throw new TypeError("Invalid URL: " + raw);
    }

    const hostParts = host.split(":");
    this.protocol = protocol;
    this.host = host;
    this.hostname = hostParts[0] || "";
    this.port = hostParts[1] || "";
    this.origin = protocol + "//" + host;
    this.pathname = pathname.charAt(0) === "/" ? pathname : "/" + pathname;
    this.hash = hash;
    this.searchParams = new URLSearchParams(searchStr);

    Object.defineProperty(this, "search", {
      enumerable: true,
      get: function() {
        const s = this.searchParams.toString();
        return s ? "?" + s : "";
      },
      set: function(v) {
        this.searchParams = new URLSearchParams(String(v || ""));
      }
    });

    Object.defineProperty(this, "href", {
      enumerable: true,
      get: function() {
        return this.origin + this.pathname + this.search + this.hash;
      }
    });
  }

  URL.prototype.toString = function() {
    return this.href;
  };
  URL.prototype.toJSON = function() {
    return this.href;
  };

  if (typeof global.URL !== "function") global.URL = URL;
  if (typeof global.URLSearchParams !== "function") global.URLSearchParams = URLSearchParams;

  // ---------------------------------------------------------------------------
  // @libs/fetch
  // ---------------------------------------------------------------------------
  function fetchApi(url, init) {
    const opts = init || {};
    let bodyStr;
    if (opts.body !== undefined && opts.body !== null) {
      if (typeof opts.body === "string") {
        bodyStr = opts.body;
      } else if (opts.body instanceof URLSearchParams) {
        bodyStr = opts.body.toString();
      } else {
        bodyStr = JSON.stringify(opts.body);
      }
    }
    const res = global.miyuna.broker.invoke("network.fetch", "fetch", {
      url: String(url),
      method: opts.method || "GET",
      headers: opts.headers || undefined,
      body: bodyStr,
      timeoutMs: opts.timeoutMs || undefined
    });
    const body = res.body || "";
    const status = typeof res.status === "number" ? res.status : 0;
    const rawHeaders = res.headers || {};
    const hdrObj = Object.assign({}, rawHeaders);
    Object.defineProperty(hdrObj, "get", {
      value: function(name) {
        const target = String(name || "").toLowerCase();
        const keys = Object.keys(rawHeaders);
        for (let i = 0; i < keys.length; i++) {
          if (keys[i].toLowerCase() === target) return rawHeaders[keys[i]];
        }
        return null;
      }
    });
    Object.defineProperty(hdrObj, "has", {
      value: function(name) { return hdrObj.get(name) !== null; }
    });
    return {
      ok: status >= 200 && status < 300,
      status: status,
      statusText: res.statusText || "",
      url: res.url || String(url),
      headers: hdrObj,
      text: function() { return body; },
      json: function() { return JSON.parse(body || "null"); },
      arrayBuffer: function() { return new global.TextEncoder().encode(body).buffer; }
    };
  }

  function fetchText(url, init) {
    return fetchApi(url, init).text();
  }

  function fetchProto(protoInit, url) {
    const targetUrl = typeof protoInit === "string" ? protoInit : url;
    const init = typeof protoInit === "object" && protoInit !== null ? protoInit : {};
    return fetchApi(targetUrl, init);
  }

  global.fetchApi = fetchApi;
  global.fetchText = fetchText;
  global.fetchProto = fetchProto;

  // ---------------------------------------------------------------------------
  // Standard Web / Node globals: Headers, fetch, setTimeout, Buffer, process
  // ---------------------------------------------------------------------------
  if (typeof global.Headers !== "function") {
    function Headers(init) {
      this._map = {};
      if (init instanceof Headers) {
        const keys = Object.keys(init._map);
        for (let i = 0; i < keys.length; i++) {
          this._map[keys[i]] = init._map[keys[i]];
        }
      } else if (Array.isArray(init)) {
        for (let i = 0; i < init.length; i++) {
          if (Array.isArray(init[i]) && init[i].length >= 2) {
            this.append(init[i][0], init[i][1]);
          }
        }
      } else if (init && typeof init === "object") {
        const keys = Object.keys(init);
        for (let i = 0; i < keys.length; i++) {
          this.set(keys[i], init[keys[i]]);
        }
      }
    }
    Headers.prototype.get = function(name) {
      const k = String(name).toLowerCase();
      return Object.prototype.hasOwnProperty.call(this._map, k) ? this._map[k] : null;
    };
    Headers.prototype.set = function(name, value) {
      this._map[String(name).toLowerCase()] = String(value);
    };
    Headers.prototype.has = function(name) {
      return Object.prototype.hasOwnProperty.call(this._map, String(name).toLowerCase());
    };
    Headers.prototype.delete = function(name) {
      delete this._map[String(name).toLowerCase()];
    };
    Headers.prototype.append = function(name, value) {
      const k = String(name).toLowerCase();
      this._map[k] = Object.prototype.hasOwnProperty.call(this._map, k)
        ? this._map[k] + ", " + String(value)
        : String(value);
    };
    Headers.prototype.forEach = function(cb, thisArg) {
      const keys = Object.keys(this._map);
      for (let i = 0; i < keys.length; i++) {
        cb.call(thisArg, this._map[keys[i]], keys[i], this);
      }
    };
    Headers.prototype.entries = function() {
      const self = this;
      return Object.keys(this._map).map(function(k) { return [k, self._map[k]]; });
    };
    Headers.prototype.keys = function() {
      return Object.keys(this._map);
    };
    Headers.prototype.values = function() {
      const self = this;
      return Object.keys(this._map).map(function(k) { return self._map[k]; });
    };
    global.Headers = Headers;
  }

  if (typeof global.fetch !== "function") {
    global.fetch = function(url, init) {
      return new Promise(function(resolve, reject) {
        try {
          const res = fetchApi(url, init);
          resolve({
            ok: res.ok,
            status: res.status,
            statusText: res.statusText || "",
            url: res.url || String(url),
            headers: new global.Headers(res.headers || {}),
            text: function() { return Promise.resolve(res.text()); },
            json: function() {
              return new Promise(function(resJson, rejJson) {
                try {
                  resJson(res.json());
                } catch (e) {
                  rejJson(e);
                }
              });
            },
            arrayBuffer: function() { return Promise.resolve(res.arrayBuffer()); }
          });
        } catch (e) {
          reject(e);
        }
      });
    };
  }

  if (typeof global.setTimeout !== "function") {
    global.setTimeout = function(fn, _delay) {
      if (typeof fn === "function") {
        const args = Array.prototype.slice.call(arguments, 2);
        Promise.resolve().then(function() { fn.apply(undefined, args); });
      }
      return 0;
    };
  }
  if (typeof global.clearTimeout !== "function") {
    global.clearTimeout = function(_id) {};
  }

  if (typeof global.Buffer !== "function") {
    function attachBufferMethods(bytes) {
      bytes._isBuffer = true;
      bytes.toString = function(encoding) {
        const enc = String(encoding || "utf8").toLowerCase();
        if (enc === "base64") {
          let bin = "";
          for (let i = 0; i < bytes.length; i++) {
            bin += String.fromCharCode(bytes[i]);
          }
          return global.btoa(bin);
        }
        if (enc === "hex") {
          let hex = "";
          for (let i = 0; i < bytes.length; i++) {
            hex += (bytes[i] < 16 ? "0" : "") + bytes[i].toString(16);
          }
          return hex;
        }
        return new global.TextDecoder().decode(bytes);
      };
      return bytes;
    }

    const Buffer = {
      from: function(input, encoding) {
        if (typeof input === "string") {
          const enc = String(encoding || "utf8").toLowerCase();
          if (enc === "base64") {
            const bin = global.atob(input);
            const arr = new Uint8Array(bin.length);
            for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i) & 0xff;
            return attachBufferMethods(arr);
          }
          if (enc === "hex") {
            const clean = input.replace(/[^0-9a-fA-F]/g, "");
            const arr = new Uint8Array(Math.floor(clean.length / 2));
            for (let i = 0; i < arr.length; i++) {
              arr[i] = parseInt(clean.slice(i * 2, i * 2 + 2), 16) || 0;
            }
            return attachBufferMethods(arr);
          }
          return attachBufferMethods(new global.TextEncoder().encode(input));
        }
        if (input instanceof ArrayBuffer) {
          return attachBufferMethods(new Uint8Array(input));
        }
        return attachBufferMethods(new Uint8Array(input || 0));
      },
      alloc: function(size, fill) {
        const arr = new Uint8Array(Number(size) || 0);
        if (fill !== undefined) {
          arr.fill(typeof fill === "number" ? fill : String(fill).charCodeAt(0) || 0);
        }
        return attachBufferMethods(arr);
      },
      concat: function(list) {
        let total = 0;
        for (let i = 0; i < list.length; i++) total += list[i].length;
        const out = new Uint8Array(total);
        let offset = 0;
        for (let i = 0; i < list.length; i++) {
          out.set(list[i], offset);
          offset += list[i].length;
        }
        return attachBufferMethods(out);
      },
      isBuffer: function(obj) {
        return Boolean(obj && obj._isBuffer);
      }
    };
    global.Buffer = Buffer;
  }

  if (!global.process) {
    global.process = {
      env: {},
      version: "v18.0.0",
      platform: "linux"
    };
  }

  // ---------------------------------------------------------------------------
  // @libs/storage (backed by miyuna.broker.invoke("storage.local", ...))
  // ---------------------------------------------------------------------------
  const STORAGE_INDEX_KEY = "__lnreader_storage_keys__";

  function readStorageIndex() {
    try {
      const out = global.miyuna.broker.invoke("storage.local", "getItem", { key: STORAGE_INDEX_KEY });
      if (out && Array.isArray(out.value)) return out.value;
    } catch (_) {}
    return [];
  }

  function writeStorageIndex(keys) {
    global.miyuna.broker.invoke("storage.local", "setItem", {
      key: STORAGE_INDEX_KEY,
      value: keys
    });
  }

  const storage = {
    get: function(key) {
      const out = global.miyuna.broker.invoke("storage.local", "getItem", { key: String(key) });
      return out && out.value !== undefined ? out.value : null;
    },
    set: function(key, value) {
      const k = String(key);
      global.miyuna.broker.invoke("storage.local", "setItem", { key: k, value: value });
      const keys = readStorageIndex();
      if (keys.indexOf(k) === -1) {
        keys.push(k);
        writeStorageIndex(keys);
      }
    },
    delete: function(key) {
      const k = String(key);
      global.miyuna.broker.invoke("storage.local", "removeItem", { key: k });
      const keys = readStorageIndex().filter(function(item) { return item !== k; });
      writeStorageIndex(keys);
    },
    remove: function(key) {
      storage.delete(key);
    },
    clearAll: function() {
      const keys = readStorageIndex();
      for (let i = 0; i < keys.length; i++) {
        global.miyuna.broker.invoke("storage.local", "removeItem", { key: keys[i] });
      }
      global.miyuna.broker.invoke("storage.local", "removeItem", { key: STORAGE_INDEX_KEY });
    },
    getAllKeys: function() {
      return readStorageIndex();
    }
  };

  // ---------------------------------------------------------------------------
  // @libs/novelStatus & @libs/filterInputs & helpers
  // ---------------------------------------------------------------------------
  const NovelStatus = {
    Unknown: "Unknown",
    Ongoing: "Ongoing",
    Completed: "Completed",
    Licensed: "Licensed",
    PublishingFinished: "Publishing Finished",
    Cancelled: "Cancelled",
    OnHiatus: "On Hiatus"
  };

  const FilterTypes = {
    TextInput: "Text",
    Picker: "Picker",
    CheckboxGroup: "Checkbox",
    Switch: "Switch",
    ExcludableCheckboxGroup: "XCheckbox"
  };

  function isUrlAbsolute(url) {
    return /^(?:[a-z+]+:)?\/\//i.test(String(url || ""));
  }

  // ---------------------------------------------------------------------------
  // Cheerio Polyfill (HTML Parser + CSS Selector Engine + Cheerio API)
  // ---------------------------------------------------------------------------
  const VOID_TAGS = {
    area: 1, base: 1, br: 1, col: 1, embed: 1, hr: 1, img: 1, input: 1,
    link: 1, meta: 1, param: 1, source: 1, track: 1, wbr: 1
  };
  const RAW_TAGS = { script: 1, style: 1 };

  const NAMED_ENTITIES = {
    amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'", nbsp: "\u00a0",
    mdash: "\u2014", ndash: "\u2013", hellip: "\u2026", copy: "\u00a9",
    reg: "\u00ae", trade: "\u2122", lsquo: "\u2018", rsquo: "\u2019",
    ldquo: "\u201c", rdquo: "\u201d"
  };

  function decodeEntities(str) {
    if (!str || str.indexOf("&") === -1) return str;
    return str.replace(/&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z]+);/g, function(m, code) {
      if (code.charAt(0) === "#") {
        const num = code.charAt(1).toLowerCase() === "x"
          ? parseInt(code.slice(2), 16)
          : parseInt(code.slice(1), 10);
        return isNaN(num) ? m : String.fromCodePoint(num);
      }
      return Object.prototype.hasOwnProperty.call(NAMED_ENTITIES, code) ? NAMED_ENTITIES[code] : m;
    });
  }

  function escapeHtmlAttr(str) {
    return String(str)
      .replace(/&/g, "&amp;")
      .replace(/"/g, "&quot;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
  }

  function parseAttributes(attrStr) {
    const attrs = {};
    const re = /([^\s=/>]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
    let m;
    while ((m = re.exec(attrStr)) !== null) {
      const name = m[1].toLowerCase();
      const rawVal = m[2] !== undefined ? m[2] : (m[3] !== undefined ? m[3] : (m[4] !== undefined ? m[4] : ""));
      attrs[name] = decodeEntities(rawVal);
    }
    return attrs;
  }

  function parseHtml(html) {
    const src = String(html || "");
    const root = { type: "root", tag: "#root", attrs: {}, children: [], parent: null };
    const stack = [root];
    let pos = 0;
    const len = src.length;

    while (pos < len) {
      const lt = src.indexOf("<", pos);
      if (lt === -1) {
        const text = src.slice(pos);
        if (text) {
          stack[stack.length - 1].children.push({
            type: "text",
            data: decodeEntities(text),
            parent: stack[stack.length - 1]
          });
        }
        break;
      }
      if (lt > pos) {
        const text = src.slice(pos, lt);
        stack[stack.length - 1].children.push({
          type: "text",
          data: decodeEntities(text),
          parent: stack[stack.length - 1]
        });
      }

      // Comment
      if (src.substr(lt, 4) === "<!--") {
        const end = src.indexOf("-->", lt + 4);
        pos = end === -1 ? len : end + 3;
        continue;
      }
      // Doctype / Processing instruction
      if (src.charAt(lt + 1) === "!" || src.charAt(lt + 1) === "?") {
        const end = src.indexOf(">", lt + 2);
        pos = end === -1 ? len : end + 1;
        continue;
      }

      // Closing tag
      if (src.charAt(lt + 1) === "/") {
        const end = src.indexOf(">", lt + 2);
        if (end === -1) break;
        const closeTag = src.slice(lt + 2, end).trim().toLowerCase();
        for (let i = stack.length - 1; i > 0; i--) {
          if (stack[i].tag === closeTag) {
            stack.length = i;
            break;
          }
        }
        pos = end + 1;
        continue;
      }

      // Opening tag: scan respecting quotes
      let end = lt + 1;
      let quote = null;
      while (end < len) {
        const ch = src.charAt(end);
        if (quote) {
          if (ch === quote) quote = null;
        } else {
          if (ch === "\"" || ch === "'") quote = ch;
          else if (ch === ">") break;
        }
        end++;
      }
      if (end >= len) break;

      const inner = src.slice(lt + 1, end);
      const selfClosing = inner.charAt(inner.length - 1) === "/";
      const cleanInner = selfClosing ? inner.slice(0, -1).trim() : inner.trim();
      const spaceIdx = cleanInner.search(/\s/);
      const tagName = (spaceIdx === -1 ? cleanInner : cleanInner.slice(0, spaceIdx)).toLowerCase();
      if (!tagName) {
        pos = end + 1;
        continue;
      }
      const attrPart = spaceIdx === -1 ? "" : cleanInner.slice(spaceIdx + 1);
      const parent = stack[stack.length - 1];
      const node = {
        type: "element",
        tag: tagName,
        attrs: attrPart ? parseAttributes(attrPart) : {},
        children: [],
        parent: parent
      };
      parent.children.push(node);
      pos = end + 1;

      if (!selfClosing && !VOID_TAGS[tagName]) {
        if (RAW_TAGS[tagName]) {
          const closeRe = new RegExp("</" + tagName + "\\s*>", "i");
          const rest = src.slice(pos);
          const m = closeRe.exec(rest);
          if (m) {
            const rawText = rest.slice(0, m.index);
            if (rawText) {
              node.children.push({ type: "text", data: rawText, parent: node });
            }
            pos += m.index + m[0].length;
          } else {
            if (rest) node.children.push({ type: "text", data: rest, parent: node });
            pos = len;
          }
        } else {
          stack.push(node);
        }
      }
    }

    return root;
  }

  function nodeText(node) {
    if (!node) return "";
    if (node.type === "text") return node.data || "";
    if (!node.children) return "";
    let out = "";
    for (let i = 0; i < node.children.length; i++) {
      out += nodeText(node.children[i]);
    }
    return out;
  }

  function renderNodeHtml(node) {
    if (!node) return "";
    if (node.type === "text") return node.data || "";
    if (node.type === "root") return renderChildrenHtml(node);
    let out = "<" + node.tag;
    const keys = Object.keys(node.attrs || {});
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      const v = node.attrs[k];
      out += v === "" ? " " + k : " " + k + "=\"" + escapeHtmlAttr(v) + "\"";
    }
    if (VOID_TAGS[node.tag]) {
      return out + ">";
    }
    return out + ">" + renderChildrenHtml(node) + "</" + node.tag + ">";
  }

  function renderChildrenHtml(node) {
    if (!node || !node.children) return "";
    let out = "";
    for (let i = 0; i < node.children.length; i++) {
      out += renderNodeHtml(node.children[i]);
    }
    return out;
  }

  // --- CSS Selector Parser & Matcher ---
  function splitSelectorList(selector) {
    const parts = [];
    let cur = "";
    let bracket = 0;
    let paren = 0;
    let quote = null;
    for (let i = 0; i < selector.length; i++) {
      const ch = selector.charAt(i);
      if (quote) {
        if (ch === quote) quote = null;
        cur += ch;
      } else if (ch === "\"" || ch === "'") {
        quote = ch;
        cur += ch;
      } else if (ch === "[") {
        bracket++;
        cur += ch;
      } else if (ch === "]") {
        if (bracket > 0) bracket--;
        cur += ch;
      } else if (ch === "(") {
        paren++;
        cur += ch;
      } else if (ch === ")") {
        if (paren > 0) paren--;
        cur += ch;
      } else if (ch === "," && bracket === 0 && paren === 0) {
        if (cur.trim()) parts.push(cur.trim());
        cur = "";
      } else {
        cur += ch;
      }
    }
    if (cur.trim()) parts.push(cur.trim());
    return parts;
  }

  function tokenizeComplexSelector(sel) {
    const tokens = [];
    let i = 0;
    const len = sel.length;
    while (i < len) {
      while (i < len && /\s/.test(sel.charAt(i))) i++;
      if (i >= len) break;

      const ch = sel.charAt(i);
      if (ch === ">" || ch === "+" || ch === "~") {
        tokens.push({ type: "comb", value: ch });
        i++;
        continue;
      }
      if (tokens.length > 0 && tokens[tokens.length - 1].type === "compound") {
        tokens.push({ type: "comb", value: " " });
      }

      // Read one compound selector
      let start = i;
      let bracket = 0;
      let paren = 0;
      let quote = null;
      while (i < len) {
        const c = sel.charAt(i);
        if (quote) {
          if (c === quote) quote = null;
        } else if (c === "\"" || c === "'") {
          quote = c;
        } else if (c === "[") {
          bracket++;
        } else if (c === "]") {
          if (bracket > 0) bracket--;
        } else if (c === "(") {
          paren++;
        } else if (c === ")") {
          if (paren > 0) paren--;
        } else if (bracket === 0 && paren === 0 && (/\s/.test(c) || c === ">" || c === "+" || c === "~")) {
          break;
        }
        i++;
      }
      tokens.push({ type: "compound", value: sel.slice(start, i) });
    }
    return tokens;
  }

  function elementSiblings(node) {
    if (!node || !node.parent || !node.parent.children) return [];
    return node.parent.children.filter(function(c) { return c.type === "element"; });
  }

  function matchesCompound(el, compound) {
    if (!el || el.type !== "element") return false;
    let i = 0;
    const len = compound.length;

    // Optional leading tag or *
    const tagMatch = /^(\*|[a-zA-Z_][a-zA-Z0-9_-]*)/.exec(compound);
    if (tagMatch) {
      const t = tagMatch[1].toLowerCase();
      if (t !== "*" && el.tag !== t) return false;
      i = tagMatch[0].length;
    }

    while (i < len) {
      const ch = compound.charAt(i);
      if (ch === "#") {
        const m = /^#([a-zA-Z0-9_-]+)/.exec(compound.slice(i));
        if (!m) return false;
        if (el.attrs.id !== m[1]) return false;
        i += m[0].length;
      } else if (ch === ".") {
        const m = /^\.([a-zA-Z0-9_-]+)/.exec(compound.slice(i));
        if (!m) return false;
        const cls = el.attrs["class"] || "";
        const list = cls.trim().split(/\s+/);
        if (list.indexOf(m[1]) === -1) return false;
        i += m[0].length;
      } else if (ch === "[") {
        const end = compound.indexOf("]", i + 1);
        if (end === -1) return false;
        const inner = compound.slice(i + 1, end).trim();
        const am = /^([^\s~|^$*=]+)\s*(?:([~|^$*]?=)\s*(?:"([^"]*)"|'([^']*)'|([^\]]*)))?$/.exec(inner);
        if (!am) return false;
        const attrName = am[1].toLowerCase();
        const op = am[2];
        const expected = am[3] !== undefined ? am[3] : (am[4] !== undefined ? am[4] : (am[5] !== undefined ? am[5].trim() : ""));
        const hasAttr = Object.prototype.hasOwnProperty.call(el.attrs, attrName);
        if (!hasAttr) return false;
        if (op) {
          const actual = el.attrs[attrName];
          if (op === "=" && actual !== expected) return false;
          if (op === "^=" && (!expected || actual.indexOf(expected) !== 0)) return false;
          if (op === "$=" && (!expected || actual.slice(-expected.length) !== expected)) return false;
          if (op === "*=" && (!expected || actual.indexOf(expected) === -1)) return false;
          if (op === "~=" && actual.trim().split(/\s+/).indexOf(expected) === -1) return false;
          if (op === "|=" && actual !== expected && actual.indexOf(expected + "-") !== 0) return false;
        }
        i = end + 1;
      } else if (ch === ":") {
        const pm = /^:([a-zA-Z-]+)(?:\(([^)]*)\))?/.exec(compound.slice(i));
        if (!pm) return false;
        const pseudo = pm[1].toLowerCase();
        const arg = pm[2];
        if (pseudo === "first-child") {
          const sibs = elementSiblings(el);
          if (sibs[0] !== el) return false;
        } else if (pseudo === "last-child") {
          const sibs = elementSiblings(el);
          if (sibs[sibs.length - 1] !== el) return false;
        } else if (pseudo === "nth-child") {
          const sibs = elementSiblings(el);
          const idx = sibs.indexOf(el) + 1;
          const n = parseInt(arg, 10);
          if (arg === "odd" && idx % 2 !== 1) return false;
          else if (arg === "even" && idx % 2 !== 0) return false;
          else if (!isNaN(n) && idx !== n) return false;
        } else if (pseudo === "not") {
          if (matchesSelector(el, arg || "")) return false;
        } else if (pseudo === "contains") {
          const needle = (arg || "").replace(/^["']|["']$/g, "");
          if (nodeText(el).indexOf(needle) === -1) return false;
        } else if (pseudo === "empty") {
          if (el.children.length > 0) return false;
        }
        i += pm[0].length;
      } else {
        return false;
      }
    }
    return true;
  }

  function matchesTokens(el, tokens, idx) {
    if (idx < 0) return true;
    const tok = tokens[idx];
    if (!tok || tok.type !== "compound") return false;
    if (!matchesCompound(el, tok.value)) return false;
    if (idx === 0) return true;

    const comb = tokens[idx - 1].value;
    if (comb === " ") {
      let cur = el.parent;
      while (cur && cur.type === "element") {
        if (matchesTokens(cur, tokens, idx - 2)) return true;
        cur = cur.parent;
      }
      return false;
    } else if (comb === ">") {
      return el.parent && el.parent.type === "element" && matchesTokens(el.parent, tokens, idx - 2);
    } else if (comb === "+") {
      const sibs = elementSiblings(el);
      const pos = sibs.indexOf(el);
      return pos > 0 && matchesTokens(sibs[pos - 1], tokens, idx - 2);
    } else if (comb === "~") {
      const sibs = elementSiblings(el);
      const pos = sibs.indexOf(el);
      for (let j = pos - 1; j >= 0; j--) {
        if (matchesTokens(sibs[j], tokens, idx - 2)) return true;
      }
      return false;
    }
    return false;
  }

  function matchesSingleSelector(el, sel) {
    // Strip positional pseudo-selectors :first / :last / :eq(n) when used on element check
    const cleaned = sel.replace(/:(first|last|eq\(\d+\))$/i, "");
    const tokens = tokenizeComplexSelector(cleaned || "*");
    if (tokens.length === 0) return false;
    return matchesTokens(el, tokens, tokens.length - 1);
  }

  function matchesSelector(el, selector) {
    const list = splitSelectorList(String(selector || ""));
    for (let i = 0; i < list.length; i++) {
      if (matchesSingleSelector(el, list[i])) return true;
    }
    return false;
  }

  function queryDescendants(roots, selector) {
    const list = splitSelectorList(String(selector || ""));
    const matched = [];
    const seen = new Set();

    function walk(node, singleSel) {
      if (!node || !node.children) return;
      for (let i = 0; i < node.children.length; i++) {
        const child = node.children[i];
        if (child.type === "element") {
          if (matchesSingleSelector(child, singleSel) && !seen.has(child)) {
            seen.add(child);
            matched.push(child);
          }
          walk(child, singleSel);
        }
      }
    }

    for (let s = 0; s < list.length; s++) {
      const single = list[s];
      const posMatch = /^(.*?):(first|last|eq\((\d+)\))$/i.exec(single);
      if (posMatch) {
        const sub = [];
        const subSeen = new Set();
        const baseSel = posMatch[1] || "*";
        const kind = posMatch[2].toLowerCase();
        const eqIdx = posMatch[3] !== undefined ? parseInt(posMatch[3], 10) : 0;
        function walkSub(node) {
          if (!node || !node.children) return;
          for (let i = 0; i < node.children.length; i++) {
            const c = node.children[i];
            if (c.type === "element") {
              if (matchesSingleSelector(c, baseSel) && !subSeen.has(c)) {
                subSeen.add(c);
                sub.push(c);
              }
              walkSub(c);
            }
          }
        }
        for (let r = 0; r < roots.length; r++) walkSub(roots[r]);
        let pick = null;
        if (kind === "first") pick = sub[0];
        else if (kind === "last") pick = sub[sub.length - 1];
        else pick = sub[eqIdx];
        if (pick && !seen.has(pick)) {
          seen.add(pick);
          matched.push(pick);
        }
      } else {
        for (let r = 0; r < roots.length; r++) walk(roots[r], single);
      }
    }
    return matched;
  }

  function cheerioLoad(html) {
    const root = parseHtml(html);

    function CheerioResult(nodes) {
      this._nodes = Array.isArray(nodes) ? nodes : [];
      this.length = this._nodes.length;
      for (let i = 0; i < this._nodes.length; i++) {
        this[i] = this._nodes[i];
      }
    }

    CheerioResult.prototype.find = function(selector) {
      return new CheerioResult(queryDescendants(this._nodes, selector));
    };

    CheerioResult.prototype.children = function(selector) {
      const out = [];
      const seen = new Set();
      for (let i = 0; i < this._nodes.length; i++) {
        const ch = this._nodes[i].children || [];
        for (let j = 0; j < ch.length; j++) {
          const c = ch[j];
          if (c.type === "element" && !seen.has(c)) {
            if (!selector || matchesSelector(c, selector)) {
              seen.add(c);
              out.push(c);
            }
          }
        }
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.parent = function(selector) {
      const out = [];
      const seen = new Set();
      for (let i = 0; i < this._nodes.length; i++) {
        const p = this._nodes[i].parent;
        if (p && p.type === "element" && !seen.has(p)) {
          if (!selector || matchesSelector(p, selector)) {
            seen.add(p);
            out.push(p);
          }
        }
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.closest = function(selector) {
      const out = [];
      const seen = new Set();
      for (let i = 0; i < this._nodes.length; i++) {
        let cur = this._nodes[i];
        while (cur && cur.type === "element") {
          if (matchesSelector(cur, selector)) {
            if (!seen.has(cur)) {
              seen.add(cur);
              out.push(cur);
            }
            break;
          }
          cur = cur.parent;
        }
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.next = function(selector) {
      const out = [];
      for (let i = 0; i < this._nodes.length; i++) {
        const sibs = elementSiblings(this._nodes[i]);
        const idx = sibs.indexOf(this._nodes[i]);
        if (idx !== -1 && idx + 1 < sibs.length) {
          const n = sibs[idx + 1];
          if (!selector || matchesSelector(n, selector)) out.push(n);
        }
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.prev = function(selector) {
      const out = [];
      for (let i = 0; i < this._nodes.length; i++) {
        const sibs = elementSiblings(this._nodes[i]);
        const idx = sibs.indexOf(this._nodes[i]);
        if (idx > 0) {
          const p = sibs[idx - 1];
          if (!selector || matchesSelector(p, selector)) out.push(p);
        }
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.siblings = function(selector) {
      const out = [];
      const seen = new Set();
      for (let i = 0; i < this._nodes.length; i++) {
        const self = this._nodes[i];
        const sibs = elementSiblings(self);
        for (let j = 0; j < sibs.length; j++) {
          const s = sibs[j];
          if (s !== self && !seen.has(s) && (!selector || matchesSelector(s, selector))) {
            seen.add(s);
            out.push(s);
          }
        }
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.filter = function(selOrFn) {
      const out = [];
      for (let i = 0; i < this._nodes.length; i++) {
        const n = this._nodes[i];
        const keep = typeof selOrFn === "function"
          ? Boolean(selOrFn.call(n, i, n))
          : matchesSelector(n, selOrFn);
        if (keep) out.push(n);
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.not = function(selOrFn) {
      const out = [];
      for (let i = 0; i < this._nodes.length; i++) {
        const n = this._nodes[i];
        const drop = typeof selOrFn === "function"
          ? Boolean(selOrFn.call(n, i, n))
          : matchesSelector(n, selOrFn);
        if (!drop) out.push(n);
      }
      return new CheerioResult(out);
    };

    CheerioResult.prototype.first = function() {
      return new CheerioResult(this._nodes.length > 0 ? [this._nodes[0]] : []);
    };

    CheerioResult.prototype.last = function() {
      return new CheerioResult(this._nodes.length > 0 ? [this._nodes[this._nodes.length - 1]] : []);
    };

    CheerioResult.prototype.eq = function(index) {
      const idx = index < 0 ? this._nodes.length + index : index;
      return new CheerioResult(idx >= 0 && idx < this._nodes.length ? [this._nodes[idx]] : []);
    };

    CheerioResult.prototype.slice = function(start, end) {
      return new CheerioResult(this._nodes.slice(start, end));
    };

    CheerioResult.prototype.get = function(index) {
      if (index === undefined) return this._nodes.slice();
      const idx = index < 0 ? this._nodes.length + index : index;
      return this._nodes[idx];
    };

    CheerioResult.prototype.toArray = function() {
      return this._nodes.slice();
    };

    CheerioResult.prototype.each = function(fn) {
      for (let i = 0; i < this._nodes.length; i++) {
        if (fn.call(this._nodes[i], i, this._nodes[i]) === false) break;
      }
      return this;
    };

    CheerioResult.prototype.map = function(fn) {
      const mapped = [];
      for (let i = 0; i < this._nodes.length; i++) {
        const val = fn.call(this._nodes[i], i, this._nodes[i]);
        if (Array.isArray(val)) {
          for (let j = 0; j < val.length; j++) {
            if (val[j] !== null && val[j] !== undefined) mapped.push(val[j]);
          }
        } else if (val !== null && val !== undefined) {
          mapped.push(val);
        }
      }
      return new CheerioResult(mapped);
    };

    CheerioResult.prototype.text = function(val) {
      if (val !== undefined) {
        const str = String(val);
        for (let i = 0; i < this._nodes.length; i++) {
          this._nodes[i].children = [{ type: "text", data: str, parent: this._nodes[i] }];
        }
        return this;
      }
      let out = "";
      for (let i = 0; i < this._nodes.length; i++) {
        out += nodeText(this._nodes[i]);
      }
      return out;
    };

    CheerioResult.prototype.html = function(val) {
      if (val !== undefined) {
        const parsed = parseHtml(String(val));
        for (let i = 0; i < this._nodes.length; i++) {
          const target = this._nodes[i];
          target.children = parsed.children.map(function(c) {
            c.parent = target;
            return c;
          });
        }
        return this;
      }
      if (this._nodes.length === 0) return null;
      return renderChildrenHtml(this._nodes[0]);
    };

    CheerioResult.prototype.attr = function(name, val) {
      if (typeof name === "object" && name !== null) {
        const keys = Object.keys(name);
        for (let i = 0; i < this._nodes.length; i++) {
          for (let k = 0; k < keys.length; k++) {
            this._nodes[i].attrs[keys[k].toLowerCase()] = String(name[keys[k]]);
          }
        }
        return this;
      }
      const key = String(name).toLowerCase();
      if (val !== undefined) {
        for (let i = 0; i < this._nodes.length; i++) {
          this._nodes[i].attrs[key] = String(val);
        }
        return this;
      }
      if (this._nodes.length === 0) return undefined;
      return this._nodes[0].attrs[key];
    };

    CheerioResult.prototype.prop = function(name) {
      if (this._nodes.length === 0) return undefined;
      if (name === "tagName" || name === "nodeName") return this._nodes[0].tag.toUpperCase();
      return this._nodes[0].attrs[String(name).toLowerCase()];
    };

    CheerioResult.prototype.data = function(name) {
      if (this._nodes.length === 0) return undefined;
      if (name === undefined) {
        const out = {};
        const attrs = this._nodes[0].attrs;
        const keys = Object.keys(attrs);
        for (let i = 0; i < keys.length; i++) {
          if (keys[i].indexOf("data-") === 0) {
            out[keys[i].slice(5)] = attrs[keys[i]];
          }
        }
        return out;
      }
      return this._nodes[0].attrs["data-" + String(name).toLowerCase()];
    };

    CheerioResult.prototype.hasClass = function(cls) {
      const target = String(cls || "").trim();
      if (!target) return false;
      for (let i = 0; i < this._nodes.length; i++) {
        const list = (this._nodes[i].attrs["class"] || "").trim().split(/\s+/);
        if (list.indexOf(target) !== -1) return true;
      }
      return false;
    };

    CheerioResult.prototype.addClass = function(cls) {
      const toAdd = String(cls || "").trim().split(/\s+/).filter(Boolean);
      for (let i = 0; i < this._nodes.length; i++) {
        const list = (this._nodes[i].attrs["class"] || "").trim().split(/\s+/).filter(Boolean);
        for (let j = 0; j < toAdd.length; j++) {
          if (list.indexOf(toAdd[j]) === -1) list.push(toAdd[j]);
        }
        this._nodes[i].attrs["class"] = list.join(" ");
      }
      return this;
    };

    CheerioResult.prototype.removeClass = function(cls) {
      const toRem = String(cls || "").trim().split(/\s+/).filter(Boolean);
      for (let i = 0; i < this._nodes.length; i++) {
        const list = (this._nodes[i].attrs["class"] || "").trim().split(/\s+/).filter(Boolean);
        this._nodes[i].attrs["class"] = list.filter(function(c) { return toRem.indexOf(c) === -1; }).join(" ");
      }
      return this;
    };

    CheerioResult.prototype.remove = function(selector) {
      const targets = selector ? queryDescendants(this._nodes, selector) : this._nodes;
      for (let i = 0; i < targets.length; i++) {
        const node = targets[i];
        if (node.parent && node.parent.children) {
          node.parent.children = node.parent.children.filter(function(c) { return c !== node; });
          node.parent = null;
        }
      }
      return this;
    };

    CheerioResult.prototype.is = function(selector) {
      for (let i = 0; i < this._nodes.length; i++) {
        if (matchesSelector(this._nodes[i], selector)) return true;
      }
      return false;
    };

    function $(selector, context) {
      if (!selector) return new CheerioResult([]);
      if (selector instanceof CheerioResult) return selector;
      if (typeof selector === "object" && selector.type === "element") {
        return new CheerioResult([selector]);
      }
      if (typeof selector === "string") {
        const trimmed = selector.trim();
        if (trimmed.charAt(0) === "<") {
          const frag = parseHtml(trimmed);
          return new CheerioResult(frag.children.filter(function(c) { return c.type === "element"; }));
        }
        const roots = context
          ? (context instanceof CheerioResult ? context._nodes : [context])
          : [root];
        return new CheerioResult(queryDescendants(roots, trimmed));
      }
      return new CheerioResult([]);
    }

    $.html = function(el) {
      if (el) {
        if (el instanceof CheerioResult) return el._nodes.map(renderNodeHtml).join("");
        return renderNodeHtml(el);
      }
      return renderChildrenHtml(root);
    };
    $.text = function(el) {
      if (el) {
        if (el instanceof CheerioResult) return el.text();
        return nodeText(el);
      }
      return nodeText(root);
    };
    $.root = function() {
      return new CheerioResult([root]);
    };

    return $;
  }

  // ---------------------------------------------------------------------------
  // Lightweight CommonJS Polyfills: dayjs, htmlparser2, entities, qs
  // ---------------------------------------------------------------------------
  function pad2(n) {
    return n < 10 ? "0" + n : String(n);
  }

  function DayjsWrapper(input) {
    if (input instanceof DayjsWrapper) {
      this._d = new Date(input._d.getTime());
    } else if (input instanceof Date) {
      this._d = new Date(input.getTime());
    } else if (input === undefined || input === null) {
      this._d = new Date();
    } else {
      this._d = new Date(input);
    }
  }

  DayjsWrapper.prototype.valueOf = function() {
    return this._d.getTime();
  };
  DayjsWrapper.prototype.unix = function() {
    return Math.floor(this._d.getTime() / 1000);
  };
  DayjsWrapper.prototype.toISOString = function() {
    return this._d.toISOString();
  };
  DayjsWrapper.prototype.toDate = function() {
    return new Date(this._d.getTime());
  };
  DayjsWrapper.prototype.format = function(fmt) {
    if (!fmt) return this._d.toISOString();
    const d = this._d;
    const Y = d.getFullYear();
    const M = d.getMonth() + 1;
    const D = d.getDate();
    const H = d.getHours();
    const h = H % 12 || 12;
    const m = d.getMinutes();
    const s = d.getSeconds();
    const ampm = H >= 12 ? "PM" : "AM";
    return String(fmt).replace(/YYYY|YY|MM|M|DD|D|HH|H|hh|h|mm|m|ss|s|A|a/g, function(tok) {
      switch (tok) {
        case "YYYY": return String(Y);
        case "YY": return String(Y).slice(-2);
        case "MM": return pad2(M);
        case "M": return String(M);
        case "DD": return pad2(D);
        case "D": return String(D);
        case "HH": return pad2(H);
        case "H": return String(H);
        case "hh": return pad2(h);
        case "h": return String(h);
        case "mm": return pad2(m);
        case "m": return String(m);
        case "ss": return pad2(s);
        case "s": return String(s);
        case "A": return ampm;
        case "a": return ampm.toLowerCase();
        default: return tok;
      }
    });
  };
  DayjsWrapper.prototype._shift = function(amount, unit, sign) {
    const n = Number(amount) * sign;
    const next = new Date(this._d.getTime());
    const u = String(unit || "ms").toLowerCase();
    if (u === "y" || u === "year" || u === "years") {
      next.setFullYear(next.getFullYear() + n);
    } else if (u === "m" || u === "minute" || u === "minutes") {
      next.setMinutes(next.getMinutes() + n);
    } else if (String(unit) === "M" || u === "month" || u === "months") {
      next.setMonth(next.getMonth() + n);
    } else if (u === "w" || u === "week" || u === "weeks") {
      next.setDate(next.getDate() + n * 7);
    } else if (u === "d" || u === "day" || u === "days") {
      next.setDate(next.getDate() + n);
    } else if (u === "h" || u === "hour" || u === "hours") {
      next.setHours(next.getHours() + n);
    } else if (u === "s" || u === "second" || u === "seconds") {
      next.setSeconds(next.getSeconds() + n);
    } else {
      next.setMilliseconds(next.getMilliseconds() + n);
    }
    return new DayjsWrapper(next);
  };
  DayjsWrapper.prototype.add = function(amount, unit) {
    return this._shift(amount, unit, 1);
  };
  DayjsWrapper.prototype.subtract = function(amount, unit) {
    return this._shift(amount, unit, -1);
  };

  function dayjs(input) {
    return new DayjsWrapper(input);
  }
  dayjs.extend = function() { return dayjs; };
  dayjs.unix = function(ts) { return new DayjsWrapper(Number(ts) * 1000); };
  dayjs.default = dayjs;

  function HtmlParser2Parser(cbs) {
    this._cbs = cbs || {};
    this._buf = "";
  }
  HtmlParser2Parser.prototype._walk = function(node) {
    if (!node) return;
    if (node.type === "text") {
      if (typeof this._cbs.ontext === "function") {
        this._cbs.ontext(node.data);
      }
      return;
    }
    if (node.type === "element") {
      if (typeof this._cbs.onopentag === "function") {
        this._cbs.onopentag(node.tag, node.attrs || {});
      }
      for (let i = 0; i < node.children.length; i++) {
        this._walk(node.children[i]);
      }
      if (typeof this._cbs.onclosetag === "function") {
        this._cbs.onclosetag(node.tag);
      }
      return;
    }
    if (node.children) {
      for (let i = 0; i < node.children.length; i++) {
        this._walk(node.children[i]);
      }
    }
  };
  HtmlParser2Parser.prototype.write = function(chunk) {
    this._buf += String(chunk || "");
  };
  HtmlParser2Parser.prototype.end = function(chunk) {
    if (chunk !== undefined) this.write(chunk);
    const root = parseHtml(this._buf);
    this._walk(root);
    this._buf = "";
    if (typeof this._cbs.onend === "function") {
      this._cbs.onend();
    }
  };
  HtmlParser2Parser.prototype.parseComplete = function(html) {
    this._buf = String(html || "");
    this.end();
  };

  function encodeHTML(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }
  function decodeHTML(str) {
    return decodeEntities(String(str || ""));
  }

  function qsStringify(obj) {
    if (!obj || typeof obj !== "object") return "";
    const parts = [];
    const keys = Object.keys(obj);
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      const v = obj[k];
      if (v === undefined) continue;
      if (Array.isArray(v)) {
        for (let j = 0; j < v.length; j++) {
          parts.push(encodeURIComponent(k) + "=" + encodeURIComponent(String(v[j])));
        }
      } else {
        parts.push(encodeURIComponent(k) + "=" + encodeURIComponent(String(v)));
      }
    }
    return parts.join("&");
  }

  function qsParse(str) {
    const out = {};
    const q = String(str || "").replace(/^\?/, "");
    if (!q) return out;
    const pairs = q.split("&");
    for (let i = 0; i < pairs.length; i++) {
      const p = pairs[i];
      if (!p) continue;
      const eq = p.indexOf("=");
      const k = decodeURIComponent((eq === -1 ? p : p.slice(0, eq)).replace(/\+/g, " "));
      const v = decodeURIComponent((eq === -1 ? "" : p.slice(eq + 1)).replace(/\+/g, " "));
      if (Object.prototype.hasOwnProperty.call(out, k)) {
        if (Array.isArray(out[k])) out[k].push(v);
        else out[k] = [out[k], v];
      } else {
        out[k] = v;
      }
    }
    return out;
  }

  // ---------------------------------------------------------------------------
  // Register CommonJS require() built-ins
  // ---------------------------------------------------------------------------
  const __origRequire = global.require;
  const __builtins = {
    "@libs/fetch": {
      fetchApi: fetchApi,
      fetchText: fetchText,
      fetchProto: fetchProto,
      fetchFile: fetchApi,
      default: {
        fetchApi: fetchApi,
        fetchText: fetchText,
        fetchProto: fetchProto,
        fetchFile: fetchApi
      }
    },
    "@libs/storage": {
      storage: storage,
      default: storage
    },
    "@libs/novelStatus": {
      NovelStatus: NovelStatus,
      default: NovelStatus
    },
    "@libs/filterInputs": {
      FilterTypes: FilterTypes,
      default: FilterTypes
    },
    "@libs/isAbsoluteUrl": {
      isUrlAbsolute: isUrlAbsolute,
      default: isUrlAbsolute
    },
    "@libs/defaultCover": {
      defaultCover: "",
      default: ""
    },
    "@libs/pluginError": {
      PluginError: {
        Captcha: "Captcha error, please open in webview",
        Cloudflare: "Cloudflare is blocking requests. Try again later.",
        RateLimited: "Too many requests (429). Please try again later.",
        NotFound: "Content not found (404), it may have been removed from this source.",
        NovelNotFound: "Novel not found (404), it may have been removed from this source.",
        ChapterNotFound: "Chapter not found (404), it may have been removed from this source.",
        AuthRequired: "Authentication required. Please log in via WebView.",
        EmptyContent: "No readable content was found.",
        InvalidResponse: "Invalid response from source.",
        NetworkError: "Could not reach site, please try to open in webview."
      },
      createPluginError: function(msg) { return new Error(String(msg || "PluginError")); },
      httpError: function(status, msg) { return new Error("HTTP " + status + (msg ? ": " + msg : "")); },
      checkResponse: function(res) {
        if (res && !res.ok) throw new Error("HTTP " + res.status);
        return res;
      },
      isChallengeHtml: function(html) {
        const s = String(html || "");
        return s.indexOf("Just a moment") !== -1 || s.indexOf("cf-browser-verification") !== -1;
      },
      assertNoChallenge: function(html) {
        const s = String(html || "");
        if (s.indexOf("Just a moment") !== -1 || s.indexOf("cf-browser-verification") !== -1) {
          throw new Error("Cloudflare is blocking requests. Try again later.");
        }
      },
      isPluginError: function(err) { return err instanceof Error; }
    },
    "@libs/utils": {
      utf8ToBytes: function(str) { return new global.TextEncoder().encode(String(str || "")); },
      bytesToUtf8: function(bytes) { return new global.TextDecoder().decode(bytes); }
    },
    "cheerio": {
      load: cheerioLoad,
      default: { load: cheerioLoad }
    },
    "dayjs": dayjs,
    "htmlparser2": {
      Parser: HtmlParser2Parser,
      default: { Parser: HtmlParser2Parser }
    },
    "entities": {
      decodeHTML: decodeHTML,
      decodeXML: decodeHTML,
      encodeHTML: encodeHTML,
      default: {
        decodeHTML: decodeHTML,
        decodeXML: decodeHTML,
        encodeHTML: encodeHTML
      }
    },
    "qs": {
      stringify: qsStringify,
      parse: qsParse,
      default: {
        stringify: qsStringify,
        parse: qsParse
      }
    },
    "url": {
      URL: global.URL,
      URLSearchParams: global.URLSearchParams
    },
    "buffer": {
      Buffer: global.Buffer
    }
  };
  __builtins["querystring"] = __builtins["qs"];

  global.require = function(specifier) {
    if (Object.prototype.hasOwnProperty.call(__builtins, specifier)) {
      return __builtins[specifier];
    }
    if (typeof specifier === "string" && specifier.indexOf("dayjs/plugin/") === 0) {
      return function() {};
    }
    return __origRequire(specifier);
  };
})(globalThis);
