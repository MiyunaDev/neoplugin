// Built-in UEE Mangayomi JS Compatibility Polyfills (QuickJS)
// Provides: MProvider, Client, Document, Element, SharedPreferences, console, btoa, atob.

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

  // ---------------------------------------------------------------------------
  // Client (Mangayomi HTTP bridge -> network.fetch)
  // ---------------------------------------------------------------------------
  function Client() {}

  Client.prototype._request = function(method, url, headersOrInit, bodyArg) {
    let headers = undefined;
    let body = bodyArg;
    if (headersOrInit && typeof headersOrInit === "object") {
      if ("headers" in headersOrInit || "body" in headersOrInit) {
        headers = headersOrInit.headers;
        if (body === undefined) body = headersOrInit.body;
      } else {
        headers = headersOrInit;
      }
    }
    let bodyStr;
    if (body !== undefined && body !== null) {
      bodyStr = typeof body === "string" ? body : JSON.stringify(body);
    }
    const res = global.miyuna.broker.invoke("network.fetch", "fetch", {
      url: String(url),
      method: method,
      headers: headers,
      body: bodyStr
    });
    const textBody = res && res.body !== undefined ? String(res.body) : "";
    const status = res && typeof res.status === "number" ? res.status : 0;
    return {
      statusCode: status,
      status: status,
      ok: status >= 200 && status < 300,
      headers: (res && res.headers) || {},
      body: textBody,
      request: { url: String(url), method: method },
      text: function() { return textBody; },
      json: function() { return JSON.parse(textBody || "null"); }
    };
  };

  Client.prototype.get = function(url, headers) { return this._request("GET", url, headers); };
  Client.prototype.head = function(url, headers) { return this._request("HEAD", url, headers); };
  Client.prototype.post = function(url, headers, body) { return this._request("POST", url, headers, body); };
  Client.prototype.put = function(url, headers, body) { return this._request("PUT", url, headers, body); };
  Client.prototype.delete = function(url, headers, body) { return this._request("DELETE", url, headers, body); };
  Client.prototype.patch = function(url, headers, body) { return this._request("PATCH", url, headers, body); };

  global.Client = Client;

  // ---------------------------------------------------------------------------
  // SharedPreferences (Mangayomi KV bridge -> storage.local, sourcePrefs_<id>)
  // ---------------------------------------------------------------------------
  function SharedPreferences(sourceId) {
    const fallbackId = (global.__mangayomiSource && global.__mangayomiSource.id) || "default";
    this._prefix = "sourcePrefs_" + String(sourceId || fallbackId) + ":";
  }

  SharedPreferences.prototype.get = function(key) {
    try {
      const out = global.miyuna.broker.invoke("storage.local", "getItem", {
        key: this._prefix + String(key)
      });
      return out && out.value !== undefined ? out.value : null;
    } catch (_) {
      return null;
    }
  };

  SharedPreferences.prototype.getString = function(key, defaultValue) {
    const val = this.get(key);
    return val !== null && val !== undefined ? String(val) : (defaultValue !== undefined ? String(defaultValue) : "");
  };

  SharedPreferences.prototype.setString = function(key, value) {
    global.miyuna.broker.invoke("storage.local", "setItem", {
      key: this._prefix + String(key),
      value: String(value)
    });
  };

  SharedPreferences.prototype.getBool = function(key, defaultValue) {
    const val = this.get(key);
    return typeof val === "boolean" ? val : Boolean(defaultValue);
  };

  SharedPreferences.prototype.setBool = function(key, value) {
    global.miyuna.broker.invoke("storage.local", "setItem", {
      key: this._prefix + String(key),
      value: Boolean(value)
    });
  };

  global.SharedPreferences = SharedPreferences;

  // ---------------------------------------------------------------------------
  // Lightweight Document / Element DOM Selector (Mangayomi JsDomSelector)
  // ---------------------------------------------------------------------------
  const VOID_TAGS = {
    area: 1, base: 1, br: 1, col: 1, embed: 1, hr: 1, img: 1, input: 1,
    link: 1, meta: 1, param: 1, source: 1, track: 1, wbr: 1
  };

  function decodeEntities(str) {
    return String(str || "")
      .replace(/&amp;/g, "&")
      .replace(/&lt;/g, "<")
      .replace(/&gt;/g, ">")
      .replace(/&quot;/g, "\"")
      .replace(/&#39;/g, "'")
      .replace(/&nbsp;/g, " ");
  }

  function parseAttrs(attrStr) {
    const attrs = {};
    const re = /([^\s=/>"']+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;
    let m;
    while ((m = re.exec(attrStr)) !== null) {
      const k = m[1].toLowerCase();
      const v = m[2] !== undefined ? m[2] : (m[3] !== undefined ? m[3] : (m[4] !== undefined ? m[4] : ""));
      attrs[k] = decodeEntities(v);
    }
    return attrs;
  }

  function parseHtml(html) {
    const root = { tag: "#root", attrs: {}, children: [], textContent: "" };
    const stack = [root];
    const tokenRe = /<!--[\s\S]*?-->|<\/([a-zA-Z0-9:-]+)\s*>|<([a-zA-Z0-9:-]+)((?:\s+[^<>]*?)?)(\/?)\s*>|([^<]+)/g;
    let m;
    while ((m = tokenRe.exec(String(html || ""))) !== null) {
      if (m[1]) {
        const closeTag = m[1].toLowerCase();
        for (let i = stack.length - 1; i > 0; i--) {
          if (stack[i].tag === closeTag) {
            stack.length = i;
            break;
          }
        }
      } else if (m[2]) {
        const tag = m[2].toLowerCase();
        const attrs = parseAttrs(m[3] || "");
        const selfClose = Boolean(m[4]) || Boolean(VOID_TAGS[tag]);
        const node = { tag: tag, attrs: attrs, children: [], textContent: "" };
        stack[stack.length - 1].children.push(node);
        if (!selfClose) {
          stack.push(node);
        }
      } else if (m[5]) {
        const textNode = { tag: "#text", attrs: {}, children: [], textContent: decodeEntities(m[5]) };
        stack[stack.length - 1].children.push(textNode);
      }
    }
    return root;
  }

  function nodeText(node) {
    if (node.tag === "#text") return node.textContent;
    let out = "";
    for (let i = 0; i < node.children.length; i++) {
      out += nodeText(node.children[i]);
    }
    return out;
  }

  function matchesSimpleSelector(node, sel) {
    if (!node || node.tag === "#text" || node.tag === "#root") return false;
    let rest = sel.trim();
    if (!rest) return false;

    const hasMatches = [];
    rest = rest.replace(/:has\(([^)]+)\)/g, function(_, inner) {
      hasMatches.push(inner.trim());
      return "";
    });
    rest = rest.replace(/:[a-zA-Z0-9_-]+(?:\([^)]*\))?/g, "");

    const attrMatches = [];
    rest = rest.replace(/\[([^\]]+)\]/g, function(_, inner) {
      const eq = inner.indexOf("=");
      if (eq === -1) {
        attrMatches.push({ name: inner.trim().toLowerCase(), val: null });
      } else {
        const name = inner.slice(0, eq).trim().toLowerCase();
        const val = inner.slice(eq + 1).trim().replace(/^["']|["']$/g, "");
        attrMatches.push({ name: name, val: val });
      }
      return "";
    });

    let idMatch = null;
    rest = rest.replace(/#([a-zA-Z0-9_-]+)/g, function(_, id) {
      idMatch = id;
      return "";
    });

    const classMatches = [];
    rest = rest.replace(/\.([a-zA-Z0-9_-]+)/g, function(_, cls) {
      classMatches.push(cls);
      return "";
    });

    const tagMatch = rest.trim().toLowerCase();
    if (tagMatch && tagMatch !== "*" && node.tag !== tagMatch) return false;
    if (idMatch && node.attrs.id !== idMatch) return false;

    if (classMatches.length > 0) {
      const nodeClasses = String(node.attrs.class || "").split(/\s+/);
      for (let i = 0; i < classMatches.length; i++) {
        if (nodeClasses.indexOf(classMatches[i]) === -1) return false;
      }
    }

    for (let i = 0; i < attrMatches.length; i++) {
      const am = attrMatches[i];
      if (!(am.name in node.attrs)) return false;
      if (am.val !== null && node.attrs[am.name] !== am.val) return false;
    }

    for (let i = 0; i < hasMatches.length; i++) {
      if (queryAll(node, hasMatches[i]).length === 0) return false;
    }

    return true;
  }

  function queryAll(root, selector) {
    const groups = String(selector || "").split(",");
    const results = [];
    function parseCombinators(group) {
      const raw = group.trim().replace(/\s*>\s*/g, " > ").split(/\s+/).filter(Boolean);
      const steps = [];
      let direct = false;
      for (let i = 0; i < raw.length; i++) {
        if (raw[i] === ">") {
          direct = true;
        } else {
          steps.push({ sel: raw[i], direct: direct });
          direct = false;
        }
      }
      return steps;
    }
    function collectDesc(node, steps, depth, out) {
      for (let i = 0; i < node.children.length; i++) {
        const child = node.children[i];
        if (child.tag === "#text") continue;
        if (matchesSimpleSelector(child, steps[depth].sel)) {
          if (depth === steps.length - 1) {
            if (out.indexOf(child) === -1) out.push(child);
          } else {
            collectDesc(child, steps, depth + 1, out);
          }
        }
        if (!steps[depth].direct) {
          collectDesc(child, steps, depth, out);
        }
      }
    }
    for (let g = 0; g < groups.length; g++) {
      const steps = parseCombinators(groups[g]);
      if (steps.length > 0) {
        collectDesc(root, steps, 0, results);
      }
    }
    return results;
  }

  function Element(node) {
    this._node = node;
    this.text = nodeText(node).trim();
  }

  Element.prototype.select = function(selector) {
    return queryAll(this._node, selector).map(function(n) { return new Element(n); });
  };
  Element.prototype.selectFirst = function(selector) {
    const list = this.select(selector);
    return list.length > 0 ? list[0] : new Element({ tag: "#empty", attrs: {}, children: [] });
  };
  Element.prototype.attr = function(name) {
    const v = this._node.attrs[String(name).toLowerCase()];
    return v !== undefined ? v : "";
  };
  Object.defineProperty(Element.prototype, "getHref", {
    get: function() { return this.attr("href"); },
    configurable: true
  });
  Object.defineProperty(Element.prototype, "getImg", {
    get: function() { return this.attr("src") || this.attr("data-src"); },
    configurable: true
  });
  Object.defineProperty(Element.prototype, "getSrc", {
    get: function() { return this.attr("src"); },
    configurable: true
  });

  function Document(html) {
    this._node = parseHtml(html);
    this.text = nodeText(this._node).trim();
  }
  Document.prototype.select = Element.prototype.select;
  Document.prototype.selectFirst = Element.prototype.selectFirst;

  global.Element = Element;
  global.Document = Document;

  // ---------------------------------------------------------------------------
  // MProvider base class
  // ---------------------------------------------------------------------------
  function MProvider() {
    this.source = global.__mangayomiSource || {};
  }
  MProvider.prototype.getHeaders = function() { return {}; };
  MProvider.prototype.getPopular = function() { return { list: [], hasNextPage: false }; };
  MProvider.prototype.getLatestUpdates = function() { return { list: [], hasNextPage: false }; };
  MProvider.prototype.search = function() { return { list: [], hasNextPage: false }; };
  MProvider.prototype.getDetail = function() { return {}; };
  MProvider.prototype.getPageList = function() { return []; };
  MProvider.prototype.getVideoList = function() { return []; };
  MProvider.prototype.getHtmlContent = function() { return ""; };
  MProvider.prototype.getFilterList = function() { return []; };

  global.MProvider = MProvider;
})(globalThis);
