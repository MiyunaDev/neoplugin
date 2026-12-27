// Built-in UEE Sora Compatibility Polyfills (QuickJS)
// Provides: fetch, fetchv2, soshiki, console, btoa, atob, URL, URLSearchParams.

(function(global) {
  "use strict";

  if (!global.console) {
    global.console = {
      log: function() {},
      info: function() {},
      warn: function() {},
      error: function() {},
      debug: function() {}
    };
  }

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

  function normalizeHeaders(headers) {
    const out = {};
    if (headers && typeof headers === "object") {
      const keys = Object.keys(headers);
      for (let i = 0; i < keys.length; i++) {
        const k = keys[i];
        if (headers[k] !== undefined && headers[k] !== null) {
          out[k] = String(headers[k]);
        }
      }
    }
    return out;
  }

  function performFetch(url, headers, method, body) {
    const reqHeaders = normalizeHeaders(headers);
    if (!reqHeaders["User-Agent"] && !reqHeaders["user-agent"]) {
      reqHeaders["User-Agent"] =
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
    }
    if (!reqHeaders["Accept"] && !reqHeaders["accept"]) {
      reqHeaders["Accept"] = "*/*";
    }

    let bodyStr;
    if (body !== undefined && body !== null) {
      bodyStr = typeof body === "string" ? body : JSON.stringify(body);
    }

    const res = global.miyuna.broker.invoke("network.fetch", "fetch", {
      url: String(url),
      method: method ? String(method).toUpperCase() : "GET",
      headers: reqHeaders,
      body: bodyStr
    });

    const data = res && res.body !== undefined ? String(res.body) : "";
    const status = res && typeof res.status === "number" ? res.status : 0;

    return {
      ok: status >= 200 && status < 300,
      status: status,
      statusText: (res && res.statusText) || "",
      url: (res && res.url) || String(url),
      headers: (res && res.headers) || {},
      _data: data,
      body: data,
      text: function() { return data; },
      json: function() { return JSON.parse(data || "null"); }
    };
  }

  // Standard fetch(url, init)
  global.fetch = function(url, init) {
    const opts = init || {};
    return performFetch(url, opts.headers, opts.method || "GET", opts.body);
  };

  // Sora fetchv2(url, headers, method, body) or fetchv2(url, init)
  global.fetchv2 = function(url, headersOrInit, method, body) {
    if (
      headersOrInit &&
      typeof headersOrInit === "object" &&
      method === undefined &&
      body === undefined &&
      ("method" in headersOrInit || "headers" in headersOrInit || "body" in headersOrInit)
    ) {
      let hdrs = headersOrInit.headers;
      if (!hdrs) {
        hdrs = {};
        const keys = Object.keys(headersOrInit);
        for (let i = 0; i < keys.length; i++) {
          const k = keys[i];
          if (k !== "method" && k !== "body" && k !== "headers") {
            hdrs[k] = headersOrInit[k];
          }
        }
      }
      return performFetch(
        url,
        hdrs,
        headersOrInit.method || "GET",
        headersOrInit.body
      );
    }
    return performFetch(url, headersOrInit, method || "GET", body);
  };

  // Sora / Soshiki compatibility namespace
  if (!global.soshiki) {
    global.soshiki = {
      fetch: global.fetchv2,
      log: function() {
        if (global.console && typeof global.console.log === "function") {
          global.console.log.apply(global.console, arguments);
        }
      }
    };
  }
})(globalThis);
