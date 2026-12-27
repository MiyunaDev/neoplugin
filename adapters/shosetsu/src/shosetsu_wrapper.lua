-- UEE Shosetsu Lua 5.4 Compatibility Wrapper
-- Bridges Shosetsu extension scripts onto `miyuna.broker.invoke` (`network.fetch`, `storage.local`).

local function __fetch(url, method, headers, body)
    local h = {}
    if type(headers) == "table" then
        for k, v in pairs(headers) do
            h[tostring(k)] = tostring(v)
        end
    end
    if not h["User-Agent"] and not h["user-agent"] then
        h["User-Agent"] = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36"
    end
    local resp = miyuna.broker.invoke("network.fetch", "fetch", {
        url = url,
        method = method or "GET",
        headers = h,
        body = body,
    })
    if type(resp) ~= "table" then
        error("network.fetch returned non-table response")
    end
    local status = resp.status or 0
    if status < 200 or status >= 300 then
        error("HTTP " .. tostring(status) .. " fetching " .. tostring(url))
    end
    return resp
end

http = {
    get = function(url, headers)
        return __fetch(url, "GET", headers, nil)
    end,
    post = function(url, body, headers)
        return __fetch(url, "POST", headers, body)
    end,
}

function GET(url, headers)
    return __fetch(url, "GET", headers, nil).body
end

function POST(url, body, headers)
    return __fetch(url, "POST", headers, body).body
end

storage = {
    get = function(key)
        local res = miyuna.broker.invoke("storage.local", "getItem", { key = key })
        if type(res) == "table" then
            return res.value
        end
        return res
    end,
    set = function(key, value)
        return miyuna.broker.invoke("storage.local", "setItem", { key = key, value = value })
    end,
    remove = function(key)
        return miyuna.broker.invoke("storage.local", "removeItem", { key = key })
    end,
}

function Listing(name, hasPagination, func)
    return {
        name = name,
        hasPagination = hasPagination == true,
        func = func,
    }
end

NovelStatus = {
    PUBLISHING = "Ongoing",
    COMPLETED = "Completed",
    PAUSED = "Paused",
    UNKNOWN = "Unknown",
}

function _NovelStatus(code)
    if code == 0 or code == "0" then return "Ongoing" end
    if code == 1 or code == "1" then return "Completed" end
    if code == 2 or code == "2" then return "Paused" end
    if type(code) == "string" and code ~= "" then return code end
    return "Unknown"
end

ChapterType = {
    HTML = 0,
    STRING = 1,
    EPUB = 2,
    PDF = 3,
}

function _ChapterType(t)
    return t or 0
end

function _NovelInfo()
    local o = {}
    local function setter(k) return function(self, v) self[k] = v end end
    o.setTitle = setter("title")
    o.setAlternativeTitles = setter("alternativeTitles")
    o.setLink = setter("link")
    o.setImageURL = setter("imageURL")
    o.setLanguage = setter("language")
    o.setDescription = setter("description")
    o.setStatus = setter("status")
    o.setTags = setter("tags")
    o.setGenres = setter("genres")
    o.setAuthors = setter("authors")
    o.setArtists = setter("artists")
    o.setChapters = setter("chapters")
    o.setChapterCount = setter("chapterCount")
    o.setWordCount = setter("wordCount")
    o.setCommentCount = setter("commentCount")
    o.setViewCount = setter("viewCount")
    o.setFavoriteCount = setter("favoriteCount")
    return o
end

function NovelInfo(tbl)
    return tbl or {}
end

function Novel(tbl)
    return tbl or {}
end

function NovelChapter(tbl)
    return tbl or {}
end

function _NovelChapter()
    local o = {}
    local function setter(k) return function(self, v) self[k] = v end end
    o.setRelease = setter("release")
    o.setTitle = setter("title")
    o.setLink = setter("link")
    o.setOrder = setter("order")
    o.setSourceId = setter("sourceId")
    return o
end

function AsList(tbl)
    return tbl or {}
end

function pageOfElem(node, _remove_style, _custom_style, _keep_scripts)
    if not node then return "" end
    if type(node.html) == "function" then return node:html() end
    if type(node.text) == "function" then return node:text() end
    return tostring(node)
end

function ShrinkURL(url, _key)
    return url
end

function ExpandURL(url, _key)
    return url
end

-- OkHttp-style HeadersBuilder & RequestBuilder
function HeadersBuilder()
    local h = {}
    return {
        add = function(self, k, v) h[tostring(k)] = tostring(v); return self end,
        set = function(self, k, v) h[tostring(k)] = tostring(v); return self end,
        build = function(self) return h end,
    }
end

function RequestBuilder()
    local r = { url = "", headers = {}, method = "GET", body = nil }
    return {
        url = function(self, u) r.url = tostring(u); return self end,
        headers = function(self, h) r.headers = h or {}; return self end,
        get = function(self) r.method = "GET"; return self end,
        post = function(self, b) r.method = "POST"; r.body = b; return self end,
        build = function(self) return r end,
    }
end

function Request(req)
    if type(req) == "table" and req.url then
        return __fetch(req.url, req.method or "GET", req.headers, req.body)
    end
    return __fetch(tostring(req), "GET", nil, nil)
end

-- Shosetsu Filter constructors
function HeaderFilter(name) return { type = "Header", name = name } end
function SeparatorFilter() return { type = "Separator" } end
function TextFilter(id, name) return { type = "Text", id = id, name = name } end
function PasswordFilter(id, name) return { type = "Password", id = id, name = name } end
function SwitchFilter(id, name) return { type = "Switch", id = id, name = name } end
function CheckboxFilter(id, name) return { type = "Checkbox", id = id, name = name } end
function TriStateFilter(id, name) return { type = "TriState", id = id, name = name } end
function DropdownFilter(id, name, choices) return { type = "Dropdown", id = id, name = name, choices = choices } end
function RadioGroupFilter(id, name, choices) return { type = "RadioGroup", id = id, name = name, choices = choices } end
function FilterList(name, filters) return { type = "FilterList", name = name, filters = filters } end

-- Lightweight Jsoup-compatible Document / Element / Elements for Shosetsu Lua scripts
local function __decode_entities(s)
    return (tostring(s or "")
        :gsub("&amp;", "&")
        :gsub("&lt;", "<")
        :gsub("&gt;", ">")
        :gsub("&quot;", '"')
        :gsub("&#39;", "'")
        :gsub("&nbsp;", " "))
end

local function __strip_tags(s)
    return __decode_entities((tostring(s or ""):gsub("<[^>]+>", " "):gsub("%s+", " "):gsub("^%s+", ""):gsub("%s+$", "")))
end

local function __parse_attrs(attr_str)
    local attrs = {}
    for k, q, v in tostring(attr_str or ""):gmatch("([%w%-_:]+)%s*=%s*([\"'])(.-)%2") do
        attrs[k:lower()] = __decode_entities(v)
    end
    for k, v in tostring(attr_str or ""):gmatch("([%w%-_:]+)%s*=%s*([^%s\"'>]+)") do
        if attrs[k:lower()] == nil then
            attrs[k:lower()] = __decode_entities(v)
        end
    end
    return attrs
end

local __VOID = { area=1, base=1, br=1, col=1, embed=1, hr=1, img=1, input=1, link=1, meta=1, param=1, source=1, track=1, wbr=1 }

local function __parse_html(html)
    local root = { tag = "#root", attrs = {}, children = {}, raw = tostring(html or "") }
    local stack = { root }
    local pos = 1
    local len = #root.raw
    while pos <= len do
        local lt = root.raw:find("<", pos, true)
        if not lt then
            local txt = root.raw:sub(pos)
            if txt ~= "" then table.insert(stack[#stack].children, { tag = "#text", text = __decode_entities(txt) }) end
            break
        end
        if lt > pos then
            local txt = root.raw:sub(pos, lt - 1)
            table.insert(stack[#stack].children, { tag = "#text", text = __decode_entities(txt) })
        end
        if root.raw:sub(lt, lt + 3) == "<!--" then
            local ce = root.raw:find("-->", lt + 4, true)
            pos = ce and (ce + 3) or (len + 1)
        else
            local gt = root.raw:find(">", lt + 1, true)
            if not gt then break end
            local inner = root.raw:sub(lt + 1, gt - 1)
            local close_tag = inner:match("^%s*/%s*([%w%-:]+)")
            if close_tag then
                close_tag = close_tag:lower()
                for i = #stack, 2, -1 do
                    if stack[i].tag == close_tag then
                        while #stack >= i do table.remove(stack) end
                        break
                    end
                end
            else
                local self_close = inner:sub(-1) == "/"
                if self_close then inner = inner:sub(1, -2) end
                local tag, rest = inner:match("^%s*([%w%-:]+)(.*)$")
                if tag then
                    tag = tag:lower()
                    local node = { tag = tag, attrs = __parse_attrs(rest), children = {}, parent = stack[#stack] }
                    table.insert(stack[#stack].children, node)
                    if not self_close and not __VOID[tag] then
                        table.insert(stack, node)
                    end
                end
            end
            pos = gt + 1
        end
    end
    return root
end

local function __node_text(node)
    if node.tag == "#text" then return node.text or "" end
    local parts = {}
    for _, c in ipairs(node.children or {}) do
        parts[#parts + 1] = __node_text(c)
    end
    return table.concat(parts, "")
end

local function __matches_simple(node, sel)
    if not node or node.tag == "#text" or node.tag == "#root" then return false end
    local s = tostring(sel or ""):gsub("^%s+", ""):gsub("%s+$", "")
    if s == "" then return false end
    local id_req = s:match("#([%w%-_]+)")
    s = s:gsub("#[%w%-_]+", "")
    local classes = {}
    for cls in s:gmatch("%.([%w%-_]+)") do classes[#classes + 1] = cls end
    s = s:gsub("%.[%w%-_]+", "")
    local attr_reqs = {}
    for inner in s:gmatch("%[([^%]]+)%]") do
        local k, v = inner:match("^%s*([^=%s]+)%s*=%s*[\"']?(.-)[\"']?%s*$")
        if k then attr_reqs[#attr_reqs + 1] = { k = k:lower(), v = v }
        else attr_reqs[#attr_reqs + 1] = { k = inner:lower() } end
    end
    s = s:gsub("%[[^%]]+%]", ""):gsub("^%s+", ""):gsub("%s+$", ""):lower()
    if s ~= "" and s ~= "*" and node.tag ~= s then return false end
    if id_req and node.attrs.id ~= id_req then return false end
    if #classes > 0 then
        local nc = " " .. tostring(node.attrs.class or "") .. " "
        for _, c in ipairs(classes) do
            if not nc:find(" " .. c .. " ", 1, true) then return false end
        end
    end
    for _, ar in ipairs(attr_reqs) do
        if node.attrs[ar.k] == nil then return false end
        if ar.v ~= nil and node.attrs[ar.k] ~= ar.v then return false end
    end
    return true
end

local __wrap_element, __wrap_elements

local function __query_all(root, selector)
    local out, seen = {}, {}
    local function collect(node, parts, depth)
        for _, child in ipairs(node.children or {}) do
            if child.tag ~= "#text" then
                if __matches_simple(child, parts[depth]) then
                    if depth == #parts then
                        if not seen[child] then
                            seen[child] = true
                            out[#out + 1] = child
                        end
                    else
                        collect(child, parts, depth + 1)
                    end
                end
                collect(child, parts, depth)
            end
        end
    end
    for grp in tostring(selector or ""):gmatch("[^,]+") do
        local parts = {}
        for p in grp:gmatch("%S+") do
            if p ~= ">" then parts[#parts + 1] = p end
        end
        if #parts > 0 then collect(root, parts, 1) end
    end
    return out
end

__wrap_elements = function(nodes)
    local list = {}
    for i, n in ipairs(nodes) do list[i] = __wrap_element(n) end
    return setmetatable(list, {
        __index = {
            size = function(self) return #self end,
            get = function(self, idx) return self[idx + 1] end,
            text = function(self)
                local p = {}
                for _, el in ipairs(self) do p[#p + 1] = el:text() end
                return table.concat(p, " ")
            end,
            attr = function(self, k) return self[1] and self[1]:attr(k) or "" end,
            select = function(self, q)
                local res = {}
                for _, el in ipairs(self) do
                    for _, n in ipairs(__query_all(el._node, q)) do res[#res + 1] = n end
                end
                return __wrap_elements(res)
            end,
            selectFirst = function(self, q) return self:select(q)[1] end,
        }
    })
end

__wrap_element = function(node)
    return {
        _node = node,
        text = function(self) return __node_text(self._node):gsub("%s+", " "):gsub("^%s+", ""):gsub("%s+$", "") end,
        ownText = function(self)
            local p = {}
            for _, c in ipairs(self._node.children or {}) do
                if c.tag == "#text" then p[#p + 1] = c.text or "" end
            end
            return table.concat(p, " "):gsub("%s+", " "):gsub("^%s+", ""):gsub("%s+$", "")
        end,
        attr = function(self, k) return self._node.attrs[tostring(k):lower()] or "" end,
        id = function(self) return self._node.attrs.id or "" end,
        remove = function(self)
            if self._node and self._node.parent and self._node.parent.children then
                local ch = self._node.parent.children
                for i = #ch, 1, -1 do
                    if ch[i] == self._node then table.remove(ch, i) end
                end
            end
        end,
        html = function(self)
            local function render(n)
                if n.tag == "#text" then return n.text or "" end
                local out = {}
                for _, c in ipairs(n.children or {}) do
                    if c.tag == "#text" then
                        out[#out + 1] = c.text or ""
                    else
                        out[#out + 1] = "<" .. c.tag .. ">" .. render(c) .. "</" .. c.tag .. ">"
                    end
                end
                return table.concat(out, "")
            end
            return render(self._node)
        end,
        select = function(self, q) return __wrap_elements(__query_all(self._node, q)) end,
        selectFirst = function(self, q) return __wrap_elements(__query_all(self._node, q))[1] end,
        children = function(self)
            local kids = {}
            for _, c in ipairs(self._node.children or {}) do
                if c.tag ~= "#text" then kids[#kids + 1] = c end
            end
            return __wrap_elements(kids)
        end,
    }
end

function Document(html)
    return __wrap_element(__parse_html(html))
end

function GETDocument(url, headers)
    return Document(GET(url, headers))
end

-- Shosetsu Kotlin-lib Lua stdlib globals (wrap, map, map2flat, mapNotNil, first, flatten, pipeline, filter)
function wrap(o, f)
    return function(...)
        return f(o, ...)
    end
end

function map(o, f)
    local t = {}
    if type(o) == "table" then
        for k, v in pairs(o) do
            t[k] = f(v, k)
        end
    elseif o and type(o.size) == "function" then
        for i = 0, o:size() - 1 do
            t[i + 1] = f(o:get(i), i)
        end
    end
    return t
end

function flatten(t)
    local n, i = {}, 1
    for _, u in pairs(t) do
        if type(u) == "table" then
            for _, v in pairs(u) do
                n[i] = v
                i = i + 1
            end
        elseif u and type(u.size) == "function" then
            for j = 0, u:size() - 1 do
                n[i] = u:get(j)
                i = i + 1
            end
        end
    end
    return n
end

function map2flat(o, f)
    return flatten(map(o, f))
end

function mapNotNil(o, f)
    local t, i = {}, 1
    for k, v in pairs(o or {}) do
        local r = f(v, k)
        if r ~= nil then
            t[i] = r
            i = i + 1
        end
    end
    return t
end

function first(o, f)
    if type(o) == "table" then
        for _, v in ipairs(o) do
            if f(v) then return v end
        end
    elseif o and type(o.size) == "function" then
        for i = 1, o:size() do
            local v = o:get(i - 1)
            if f(v) then return v end
        end
    end
    return nil
end

function filter(o, f)
    local t, i = {}, 1
    for _, v in ipairs(o or {}) do
        if f(v) then
            t[i] = v
            i = i + 1
        end
    end
    return t
end

function pipeline(o, ...)
    local v = o
    for _, fn in ipairs({ ... }) do
        v = fn(v)
    end
    return v
end

-- Evaluate the Shosetsu extension script in this sandboxed environment.
local __chunk, __load_err = load(__SHOSETSU_SOURCE_CODE, "@" .. tostring(__SHOSETSU_SOURCE_ID) .. ".lua")
if not __chunk then
    error("Failed compiling Shosetsu script: " .. tostring(__load_err))
end

local __source = __chunk()
if type(__source) ~= "table" then
    error("Shosetsu script must return a source table")
end

local function __make_query_data(args)
    local page = args.page or args.PAGE or 1
    local query = args.query or args.searchTerm or args.QUERY or ""
    local data = {
        PAGE = page,
        page = page,
        QUERY = query,
        query = query,
        filters = args.filters or {},
    }
    if type(args.filters) == "table" then
        for k, v in pairs(args.filters) do
            data[k] = v
        end
    end
    return data
end

local function __get_listing(index, args)
    local listings = __source.listings
    if type(listings) ~= "table" or #listings == 0 then
        error("Shosetsu source defines no listings")
    end
    local target = listings[index] or listings[1]
    if type(target) ~= "table" or type(target.func) ~= "function" then
        error("Invalid Shosetsu listing at index " .. tostring(index))
    end
    return target.func(__make_query_data(args))
end

__miyunaHandler = {
    invoke = function(operation, args)
        local a = type(args) == "table" and args or {}

        if operation == "getPopular" then
            return __get_listing(1, a)
        elseif operation == "getLatestUpdates" or operation == "getLatest" then
            return __get_listing(2, a)
        elseif operation == "search" then
            if type(__source.search) ~= "function" then
                error("Shosetsu source does not implement search")
            end
            return __source.search(__make_query_data(a))
        elseif operation == "getDetail" or operation == "getDetails" or operation == "getChapters" then
            if type(__source.parseNovel) ~= "function" then
                error("Shosetsu source does not implement parseNovel")
            end
            local url = a.url or a.novelPath or a.id or ""
            return __source.parseNovel(url, true)
        elseif operation == "getNovelContent" or operation == "getContent" then
            if type(__source.getPassage) ~= "function" then
                error("Shosetsu source does not implement getPassage")
            end
            local url = a.url or a.chapterPath or a.id or ""
            return __source.getPassage(url)
        elseif operation == "getFilterList" or operation == "getFilters" then
            return __source.searchFilters or {}
        elseif operation == "getMetadata" then
            return {
                name = __source.name,
                baseURL = __source.baseURL,
                imageURL = __source.imageURL,
                hasSearch = __source.hasSearch,
                chapterType = __source.chapterType,
                settingsModel = __source.settingsModel or __source.settings or {},
            }
        elseif operation == "shrinkURL" then
            if type(__source.shrinkURL) == "function" then
                return __source.shrinkURL(a.url or "", a.key)
            end
            return ShrinkURL(a.url or "", a.key)
        elseif operation == "expandURL" then
            if type(__source.expandURL) == "function" then
                return __source.expandURL(a.url or "", a.key)
            end
            return ExpandURL(a.url or "", a.key)
        elseif operation == "updateSetting" or operation == "setPreference" then
            if type(__source.updateSetting) == "function" then
                return __source.updateSetting(a.key, a.value)
            end
            return true
        else
            error("Unsupported Shosetsu operation: " .. tostring(operation))
        end
    end
}

return __miyunaHandler
