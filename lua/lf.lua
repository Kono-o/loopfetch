-- loopfetch's Lua library: the `lf` global. Built into loopfetch and read-only; configs
-- call these but never need (or get) to edit them. The generic helpers live in `konfig.*`.
local raw = ...
local L = {}
for k, v in pairs(raw) do L[k] = v end

local function K() return konfig end

local huge = math.huge
--- A real number from `v` (numbers and numeric strings), or nil for nil, NaN and ±inf, so
--- a bad reading shows as missing instead of as "nan%" or a full bar.
local function num(v)
   v = tonumber(v)
   if v == nil or v ~= v or v == huge or v == -huge then return nil end
   return v
end
L.num = num

---------------------------------------------------------------- theme

local colors_cache, styles_cache, colors_tick
local function theme_tables()
   local t = L.tick()
   if colors_tick ~= t then
      colors_cache, styles_cache, colors_tick = L.get("colors") or {}, L.get("styles") or {}, t
   end
   return colors_cache, styles_cache
end
local function theme_colors() return (theme_tables()) end

--- A color as hex: theme colors ("purple" → "#cba6f7") and style names (their foreground,
--- so lf.color(lf.heat(n)) works) are looked up; anything else is returned as is.
function L.color(c)
   if type(c) ~= "string" then return c end
   local colors, styles = theme_tables()
   for _ = 1, 8 do -- styles may name styles; stop on loops
      local found = colors[c] or colors[c:lower()]
      if found then return found end
      local st = styles[c]
      if type(st) == "table" then st = st.fg or st.color end
      if type(st) ~= "string" then return c end
      c = st
   end
   return c
end

--- Map lf.color over a list of colors.
function L.colors(list)
   local out = {}
   for i, c in ipairs(list) do out[i] = L.color(c) end
   return out
end

--- The current theme { name, colors }, or another one by name. lf.themes() lists them.
function L.theme(name)
   if name == nil then return { name = L.get("theme"), colors = theme_colors() } end
   local c = L.theme_colors(name)
   return c and { name = name, colors = c }
end

---------------------------------------------------------------- formatting

local BIN = { "B", "KiB", "MiB", "GiB", "TiB", "PiB" }
local SI = { "B", "kB", "MB", "GB", "TB", "PB" }

--- 3435973836 → "3.2 GiB". opts: { si = true, decimals = n, short = true ("3.2G") }
function L.bytes(n, opts)
   n = num(n)
   if n == nil then return nil end
   opts = opts or {}
   local base, units = 1024, BIN
   if opts.si then base, units = 1000, SI end
   local v, i = n, 1
   while math.abs(v) >= base and i < #units do
      v = v / base
      i = i + 1
   end
   local d = opts.decimals or (i == 1 and 0 or 1)
   local unit = units[i]
   if opts.short then return string.format("%." .. d .. "f%s", v, unit:sub(1, 1)) end
   return string.format("%." .. d .. "f %s", v, unit)
end

--- Bytes per second → "1.2 MiB/s".
function L.rate(n, opts)
   local b = L.bytes(n, opts)
   return b and (b .. "/s")
end

--- "used / total" for anything with `used` and `total` (memory, swap, disks, vram).
function L.usage(t, opts)
   if type(t) ~= "table" or not t.total then return nil end
   return L.bytes(t.used, opts) .. " / " .. L.bytes(t.total, opts)
end

--- 42.37 → "42%"; decimals optional.
function L.percent(x, decimals)
   x = num(x)
   if x == nil then return nil end
   return string.format("%." .. (decimals or 0) .. "f%%", x)
end

--- MHz → "3.60 GHz" / "800 MHz".
function L.freq(mhz)
   mhz = num(mhz)
   if mhz == nil then return nil end
   if mhz >= 1000 then return string.format("%.2f GHz", mhz / 1000) end
   return string.format("%d MHz", math.floor(mhz + 0.5))
end

--- °C → "62°C", or "144°F" with unit = "F".
function L.temp(c, unit)
   c = num(c)
   if c == nil then return nil end
   if unit == "F" or unit == "f" then return string.format("%d°F", math.floor(c * 9 / 5 + 32 + 0.5)) end
   return string.format("%d°C", math.floor(c + 0.5))
end

--- Seconds → "3:05" / "1:02:05".
function L.clock(secs)
   secs = num(secs)
   if secs == nil then return nil end
   secs = math.max(0, math.floor(secs))
   local h, m, s = secs // 3600, secs % 3600 // 60, secs % 60
   if h > 0 then return string.format("%d:%02d:%02d", h, m, s) end
   return string.format("%d:%02d", m, s)
end

--- Seconds → "3d 4h 12m".
function L.duration(secs)
   secs = num(secs)
   if secs == nil then return nil end
   local d, h, m = secs // 86400, secs % 86400 // 3600, secs % 3600 // 60
   if d > 0 then return string.format("%dd %dh %dm", d, h, m) end
   if h > 0 then return string.format("%dh %dm", h, m) end
   if m > 0 then return string.format("%dm", m) end
   return string.format("%ds", secs // 1)
end

--- Join the non-empty values with `sep` (default " "): lf.join({ os.name, os.version }).
function L.join(list, sep)
   -- The list may have holes (nil values), so walk its keys instead of using `#`.
   local idx = {}
   for k in pairs(list) do
      if math.type(k) == "integer" then idx[#idx + 1] = k end
   end
   table.sort(idx)
   local out = {}
   for _, i in ipairs(idx) do
      local v = list[i]
      if v ~= "" and v ~= false then out[#out + 1] = tostring(v) end
   end
   if #out == 0 then return nil end
   return table.concat(out, sep or " ")
end

--- Name + version: lf.versioned(fetch.shell) → "zsh 5.8.1".
function L.versioned(t)
   if type(t) ~= "table" or t.name == nil then return nil end
   return L.join({ t.name, t.version })
end

---------------------------------------------------------------- spans and lines

--- A span: text plus a style (a style name, a color, or a style table).
function L.span(text, style)
   if text == nil then return nil end
   local s = { text = tostring(text) }
   if type(style) == "table" then
      for k, v in pairs(style) do s[k] = v end
      s.text = tostring(text)
   elseif style ~= nil then
      s.style = style
   end
   return s
end

--- A line from spans and strings (nils are skipped).
function L.line(...)
   return table.pack(...)
end

--- Key/value line, or nil when the value is nil/empty (so missing info disappears).
--- opts: { key = style, value = style, sep = ": ", sep_style = style, icon = "", width = n
---         (pad the key), icon_style = style }
function L.kv(key, value, opts)
   if value == nil or value == "" or value == false then return nil end
   opts = opts or {}
   local line = {}
   if opts.icon and opts.icon ~= "" then
      line[#line + 1] = L.span(opts.icon .. " ", opts.icon_style or opts.key or "key")
   end
   local k = tostring(key)
   if opts.width then k = k .. string.rep(" ", math.max(0, opts.width - L.width(k))) end
   line[#line + 1] = L.span(k, opts.key or "key")
   line[#line + 1] = L.span(opts.sep or ": ", opts.sep_style or opts.key or "key")
   if type(value) == "table" then
      line[#line + 1] = value
   else
      line[#line + 1] = L.span(value, opts.value or "value")
   end
   -- Handler options cover the whole line.
   line.on_click, line.on_scroll, line.hover, line.id, line.tooltip =
      opts.on_click, opts.on_scroll, opts.hover, opts.id, opts.tooltip
   return line
end

local EIGHTHS = { "▏", "▎", "▍", "▌", "▋", "▊", "▉" }

--- A progress bar as a list of spans. `fraction` is 0..1 (or 0..100 with opts.percent).
--- opts: { fill = "█", empty = "░", colors = { ... } (gradient along the bar), style = fill
---         style, empty_style = style, smooth = true (eighth blocks), color_by_value = true
---         (whole bar colored by the value instead of a gradient) }
function L.bar(fraction, width, opts)
   opts = opts or {}
   width = math.max(1, math.floor(width or 10))
   local f = num(fraction) or 0
   if opts.percent or f > 1.0001 then f = f / 100 end
   f = math.max(0, math.min(1, f))
   local fill, empty = opts.fill or "█", opts.empty or "░"
   local exact = f * width
   local full = math.floor(exact)
   local part = (opts.smooth ~= false and fill == "█") and math.floor((exact - full) * 8) or 0
   local spans = {}
   local colors = opts.colors and L.colors(opts.colors)
   local function color_at(i)
      if not colors then return nil end
      local c = K().color
      if opts.color_by_value then return c.sample(colors, f) end
      return c.sample(colors, (i - 1) / math.max(1, width - 1))
   end
   for i = 1, full do
      local c = color_at(i)
      spans[#spans + 1] = c and { text = fill, fg = c, style = opts.style } or L.span(fill, opts.style)
   end
   local used = full
   if part > 0 and used < width then
      local c = color_at(used + 1)
      spans[#spans + 1] = c and { text = EIGHTHS[part], fg = c, style = opts.style } or L.span(EIGHTHS[part], opts.style)
      used = used + 1
   end
   if used < width then
      spans[#spans + 1] = L.span(string.rep(empty, width - used), opts.empty_style or "dim")
   end
   -- A handler on the bar covers all of it: e.fx in on_click is where along it you clicked.
   spans.on_click, spans.on_scroll, spans.hover, spans.id, spans.tooltip =
      opts.on_click, opts.on_scroll, opts.hover, opts.id, opts.tooltip
   return spans
end

-- The range of a series: opts.min/opts.max win; the minimum defaults to 0 unless a value
-- is negative.
local function range(values, opts)
   local lo, hi = opts.min, opts.max
   if lo == nil or hi == nil then
      local mn, mx = math.huge, -math.huge
      for i = 1, #values do
         local v = num(values[i])
         if v then
            if v < mn then mn = v end
            if v > mx then mx = v end
         end
      end
      if mn == math.huge then mn, mx = 0, 1 end
      lo = lo or math.min(0, mn)
      hi = hi or mx
   end
   if hi <= lo then hi = lo + 1 end
   return lo, hi
end

-- The last `n` values, padded on the left with nil (as are values that aren't numbers).
local function tail(values, n)
   local out, len = {}, #values
   for i = 1, n do out[i] = num(values[len - n + i]) end
   return out
end

local function series_style(opts, frac)
   if opts.colors then
      return { fg = K().color.sample(L.colors(opts.colors), math.max(0, math.min(1, frac))), style = opts.style }
   end
   return opts.style or "accent"
end

local SPARK = { "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█" }

--- A one-line chart of the last `width` values: lf.spark(fetch.history("cpu.usage", 30), 30).
--- opts: { min, max (auto by default), colors = { low → high }, style, empty = " " }
function L.spark(values, width, opts)
   opts = opts or {}
   values = values or {}
   width = math.max(1, math.floor(width or #values))
   local lo, hi = range(values, opts)
   local spans = {}
   local pts = tail(values, width)
   for i = 1, width do
      local v = pts[i]
      if v == nil then
         spans[#spans + 1] = opts.empty or " "
      else
         local f = math.max(0, math.min(1, (v - lo) / (hi - lo)))
         spans[#spans + 1] = L.span(SPARK[math.max(1, math.ceil(f * 8))], series_style(opts, f))
      end
   end
   spans.on_click, spans.on_scroll, spans.hover, spans.id, spans.tooltip =
      opts.on_click, opts.on_scroll, opts.hover, opts.id, opts.tooltip
   return spans
end

local BRAILLE_L = { 0x40, 0x04, 0x02, 0x01 } -- left column, bottom → top
local BRAILLE_R = { 0x80, 0x20, 0x10, 0x08 }

--- A multi-line chart, `width` × `height` cells; returns lines for a panel.
--- Braille packs 2 values per cell and 4 steps per row; `blocks = true` draws one value per
--- cell with block characters instead. opts: { min, max, colors = { bottom → top },
--- style, blocks = false, fill = true (area; false draws only the line) }
function L.graph(values, width, height, opts)
   opts = opts or {}
   values = values or {}
   width = math.max(1, math.floor(width or 20))
   height = math.max(1, math.floor(height or 4))
   local lo, hi = range(values, opts)
   local fill = opts.fill ~= false
   local per = opts.blocks and 1 or 2
   local steps = opts.blocks and 8 or 4
   local pts = tail(values, width * per)
   -- Each value as a level in 0..height*steps.
   local levels = {}
   for i = 1, width * per do
      local v = pts[i]
      if v ~= nil then
         local f = math.max(0, math.min(1, (v - lo) / (hi - lo)))
         levels[i] = math.floor(f * height * steps + 0.5)
         if levels[i] == 0 and v > lo then levels[i] = 1 end
      end
   end
   local lines = {}
   for row = height, 1, -1 do
      local base = (row - 1) * steps -- levels below this row
      local line = {}
      local st = series_style(opts, (row - 0.5) / height)
      local text = {}
      for c = 1, width do
         if opts.blocks then
            local lv = levels[c]
            local n = lv and math.max(0, math.min(steps, lv - base)) or 0
            if not fill and lv and lv - base > steps then n = 0 end
            text[c] = n == 0 and " " or SPARK[n]
         else
            local bits = 0
            for k = 0, 1 do
               local i = (c - 1) * 2 + k + 1
               local lv = levels[i]
               if lv then
                  local dots = k == 0 and BRAILLE_L or BRAILLE_R
                  -- A line joins each point to the previous one, so steep slopes stay connected.
                  local from, to = 1, lv
                  if not fill then
                     local prev = levels[i - 1] or lv
                     from, to = math.min(lv, prev + 1), math.max(lv, prev - 1)
                  end
                  for d = 1, 4 do
                     if base + d >= from and base + d <= to then bits = bits | dots[d] end
                  end
               end
            end
            text[c] = bits == 0 and " " or utf8.char(0x2800 + bits)
         end
      end
      line[1] = L.span(table.concat(text), st)
      lines[#lines + 1] = line
   end
   return lines
end

--- Color each character of `text` along a gradient. `shift` moves it (animate with lf.time()).
function L.gradient(text, colors, shift)
   local spans = {}
   local n = utf8.len(text) or #text
   local i = 0
   colors = L.colors(colors)
   for _, cp in utf8.codes(text) do
      local t = (n > 1) and (i / (n - 1)) or 0
      spans[#spans + 1] = { text = utf8.char(cp), fg = K().color.sample(colors, t + (shift or 0), "oklab", "pingpong") }
      i = i + 1
   end
   return spans
end

--- Animated rainbow text.
function L.rainbow(text, speed)
   return L.gradient(text, { "red", "orange", "yellow", "green", "blue", "purple" }, L.time() * (speed or 0.25))
end

--- A row of color swatches. opts: { colors = {...}, char = "███", gap = "" }
function L.palette(opts)
   opts = opts or {}
   local colors = opts.colors or { "overlay", "red", "green", "yellow", "blue", "pink", "cyan", "fg" }
   local line = {}
   for i, c in ipairs(colors) do
      line[#line + 1] = { text = opts.char or "███", fg = c }
      if opts.gap and i < #colors then line[#line + 1] = opts.gap end
   end
   return line
end

--- A horizontal rule.
function L.sep(width, ch, style)
   return { L.span(string.rep(ch or "─", width or 20), style or "dim") }
end

--- Lay rows of cells out in aligned columns. A cell is a string, a span or a list of
--- spans. opts: { gap = 1, align = { "left", "right", ... } per column }
function L.columns(rows, opts)
   opts = opts or {}
   local gap = opts.gap or 1
   local function width_of(cell)
      if cell == nil then return 0 end
      if type(cell) ~= "table" then return L.width(tostring(cell)) end
      if cell.text then return L.width(tostring(cell.text)) end
      local w = 0
      for i = 1, #cell do w = w + width_of(cell[i]) end
      return w
   end
   local widths = {}
   for _, row in ipairs(rows) do
      for c = 1, #row do widths[c] = math.max(widths[c] or 0, width_of(row[c])) end
   end
   local lines = {}
   for _, row in ipairs(rows) do
      local line = {}
      for c = 1, #widths do
         local cell, pad = row[c], widths[c] - width_of(row[c])
         local right = opts.align and (opts.align[c] == "right")
         if right and pad > 0 then line[#line + 1] = string.rep(" ", pad) end
         if cell ~= nil then line[#line + 1] = cell end
         if c < #widths then
            line[#line + 1] = string.rep(" ", (right and 0 or pad) + gap)
         end
      end
      lines[#lines + 1] = line
   end
   return lines
end

--- Key/value rows with the keys padded to one width. rows = { { key, value, opts? }, ... };
--- rows with a nil value are dropped.
function L.kvs(rows, opts)
   opts = opts or {}
   local w = 0
   for _, r in ipairs(rows) do
      if r[2] ~= nil and r[2] ~= "" then w = math.max(w, L.width(tostring(r[1]))) end
   end
   local out = {}
   for _, r in ipairs(rows) do
      local o = {}
      for k, v in pairs(opts) do o[k] = v end
      for k, v in pairs(r[3] or {}) do o[k] = v end
      o.width = w
      local line = L.kv(r[1], r[2], o)
      if line then out[#out + 1] = line end
   end
   return out
end

--- The style for a number by thresholds: "good" below `lo`, "warn" below `hi`, else "bad"
--- (defaults 50/80). With lo > hi lower is worse: lf.heat(battery, 30, 15).
function L.heat(n, lo, hi)
   n = num(n)
   if n == nil then return nil end
   lo, hi = lo or 50, hi or 80
   if lo > hi then
      if n > lo then return "good" elseif n > hi then return "warn" else return "bad" end
   end
   if n < lo then return "good" elseif n < hi then return "warn" else return "bad" end
end

--- `value` if `cond`, else nil.
function L.when(cond, value)
   if cond then return value end
   return nil
end

---------------------------------------------------------------- markup and templates

--- A span whose text is shown exactly as given (no markup).
function L.raw(text, style) return L.span(text, style) end

--- A span whose text is markup: lf.m("{b}bold{/} plain").
function L.m(markup, style)
   if markup == nil then return nil end
   local s = { markup = tostring(markup) }
   if type(style) == "table" then
      for k, v in pairs(style) do s[k] = v end
   elseif style ~= nil then
      s.style = style
   end
   return s
end

local function num_str(v)
   if math.type(v) == "float" and v == math.floor(v) and math.abs(v) < 1e15 then
      return string.format("%d", v)
   end
   return tostring(v)
end

local function pad_to(s, n, left)
   local gap = (tonumber(n) or 0) - L.width(s)
   if gap <= 0 then return s end
   return left and (string.rep(" ", gap) .. s) or (s .. string.rep(" ", gap))
end

--- Template filters: ${value|name:arg:arg}. Add your own with lf.filter(name, fn).
local filters = {
   bytes = function(v, d) return L.bytes(v, { decimals = tonumber(d) }) end,
   si = function(v, d) return L.bytes(v, { si = true, decimals = tonumber(d) }) end,
   rate = function(v, d) return L.rate(v, { decimals = tonumber(d) }) end,
   percent = function(v, d) return L.percent(v, tonumber(d)) end,
   round = function(v, d) return string.format("%." .. (tonumber(d) or 0) .. "f", v) end,
   int = function(v) return string.format("%d", math.floor(v + 0.5)) end,
   fmt = function(v, f) return string.format("%" .. (f or "s"), v) end,
   temp = function(v, u) return L.temp(v, u) end,
   freq = function(v) return L.freq(v) end,
   clock = function(v) return L.clock(v) end,
   duration = function(v) return L.duration(v) end,
   upper = function(v) return string.upper(tostring(v)) end,
   lower = function(v) return string.lower(tostring(v)) end,
   title = function(v) return (tostring(v):gsub("(%a)([%w]*)", function(a, b) return a:upper() .. b end)) end,
   trim = function(v) return (tostring(v):gsub("^%s+", ""):gsub("%s+$", "")) end,
   trunc = function(v, n, ell)
      local s, n = tostring(v), tonumber(n) or 20
      if L.width(s) <= n then return s end
      local out, w = {}, 0
      for _, cp in utf8.codes(s) do
         local ch = utf8.char(cp)
         w = w + L.width(ch)
         if w > n - 1 then break end
         out[#out + 1] = ch
      end
      return table.concat(out) .. (ell or "…")
   end,
   pad = function(v, n) return pad_to(tostring(v), n, false) end,
   lpad = function(v, n) return pad_to(tostring(v), n, true) end,
   center = function(v, n)
      local s = tostring(v)
      local gap = (tonumber(n) or 0) - L.width(s)
      if gap <= 0 then return s end
      return string.rep(" ", gap // 2) .. s .. string.rep(" ", gap - gap // 2)
   end,
   sep = function(v, ch)
      ch = ch or ","
      local s = string.format("%d", math.floor(v))
      local sign = s:sub(1, 1) == "-" and "-" or ""
      if sign ~= "" then s = s:sub(2) end
      local out = s:reverse():gsub("(%d%d%d)", "%1" .. ch):reverse()
      if out:sub(1, #ch) == ch then out = out:sub(#ch + 1) end
      return sign .. out
   end,
   join = function(v, sep) return type(v) == "table" and table.concat(v, sep or ", ") or tostring(v) end,
   len = function(v) return type(v) == "table" and #v or (utf8.len(tostring(v)) or #tostring(v)) end,
   yesno = function(v, a, b) if v then return a or "yes" end return b or "no" end,
   bar = function(v, w, fill, empty)
      w = tonumber(w) or 10
      local f = math.max(0, math.min(1, (v > 1.0001) and v / 100 or v))
      local n = math.floor(f * w + 0.5)
      return string.rep(fill or "█", n) .. string.rep(empty or "░", w - n)
   end,
}
local user_filters = {}

--- Add a template filter: lf.filter("shout", function(v) return v:upper() .. "!" end).
function L.filter(name, fn) user_filters[name] = fn end

local module_names
local function is_module(name)
   if not module_names then
      module_names = {}
      for _, m in ipairs(fetch.modules()) do module_names[m] = true end
   end
   return module_names[name]
end

--- The value at a dotted path: vars first, then fetch modules, state, mouse, time.
local function resolve(path, vars)
   local segs = {}
   for seg in path:gmatch("[^%.]+") do segs[#segs + 1] = seg end
   local first = segs[1]
   if first == nil then return nil end
   local v
   if vars and vars[first] ~= nil then v = vars[first]
   elseif is_module(first) then v = fetch[first]
   elseif first == "state" then v = state
   elseif first == "mouse" then v = L.mouse()
   elseif first == "time" then v = L.time()
   elseif first == "fps" then v = L.fps()
   else return nil end
   for i = 2, #segs do
      if type(v) ~= "table" then return nil end
      local k = segs[i]
      v = v[tonumber(k) or k]
   end
   if type(v) == "table" and v.pending then return nil end
   return v
end

--- Fill a template: "${path|filter:arg|filter}" is replaced by the value, the rest is
--- markup. lf.f("{key}cpu{/} ${cpu.name} {dim}${cpu.usage|percent}{/}").
--- Missing values become "" (or the `default:<text>` filter's text). Inserted values are
--- escaped, so data can't inject markup; add `|raw` to insert markup on purpose.
function L.f(template, vars)
   if template == nil then return nil end
   return (tostring(template):gsub("%${(.-)}", function(expr)
      local parts = {}
      for p in expr:gmatch("[^|]+") do parts[#parts + 1] = p:match("^%s*(.-)%s*$") end
      local v = resolve(parts[1] or "", vars)
      if type(v) == "number" and num(v) == nil then v = nil end
      local first = v
      local raw, wrap = false, nil
      for i = 2, #parts do
         local name, rest = parts[i]:match("^([%w_]+):?(.*)$")
         local args = {}
         if rest and rest ~= "" then for a in (rest .. ":"):gmatch("(.-):") do args[#args + 1] = a end end
         if name == "default" or name == "or" then
            if v == nil or v == "" then v = table.concat(args, ":") end
         elseif name == "raw" then
            raw = true
         elseif name == "heat" then
            -- Colors the output by the number (now, or as first resolved if since formatted).
            local n = tonumber(v) or tonumber(first)
            if n then wrap = L.heat(n, tonumber(args[1]), tonumber(args[2])) end
         elseif name == "style" or name == "color" then
            wrap = args[1]
         elseif name == "yesno" then
            v = filters.yesno(v, args[1], args[2])
         elseif v ~= nil then
            local f = user_filters[name] or filters[name]
            if not f then error("unknown template filter '" .. tostring(name) .. "' in ${" .. expr .. "}", 2) end
            local ok, r = pcall(f, v, table.unpack(args))
            v = ok and r or nil
         end
      end
      if v == nil then return "" end
      local s = type(v) == "number" and num_str(v) or tostring(v)
      if not raw then s = L.escape(s) end
      if wrap then s = "{" .. wrap .. "}" .. s .. "{/}" end
      return s
   end))
end

--- Per-character control: fn(i, ch, n) returns a style (name, color or table) or a span
--- table ({ text = "x", fg = ... }) for each character.
function L.chars(text, fn)
   local spans = {}
   local n = utf8.len(text) or #text
   local i = 0
   for _, cp in utf8.codes(tostring(text)) do
      i = i + 1
      local ch = utf8.char(cp)
      local r = fn(i, ch, n)
      if type(r) == "table" and (r.text ~= nil or r.markup ~= nil) then
         spans[#spans + 1] = r
      elseif type(r) == "table" then
         local s = { text = ch }
         for k, v in pairs(r) do s[k] = v end
         spans[#spans + 1] = s
      else
         spans[#spans + 1] = L.span(ch, r)
      end
   end
   return spans
end

---------------------------------------------------------------- effects

-- Characters of `text` with their cell widths.
local function cells(text)
   local out = {}
   for _, cp in utf8.codes(tostring(text)) do
      local ch = utf8.char(cp)
      out[#out + 1] = { ch, L.width(ch) }
   end
   return out
end

local function handlers(spans, opts)
   spans.on_click, spans.on_scroll, spans.hover, spans.id, spans.tooltip =
      opts.on_click, opts.on_scroll, opts.hover, opts.id, opts.tooltip
   return spans
end

--- Text that is its own progress bar: the first `fraction` of it sits on `color`, the rest
--- on a dimmed `color`. lf.textbar("[4.1 GiB / 7.7 GiB]", 0.53)
--- opts: { color (default: by value, good → warn → bad), lo = 50, hi = 80 (thresholds for
---         that, in percent), fg = "bg" (text on the filled part; the rest is in `color`),
---         dim = 0.7 (how far the rest's background fades toward the theme's), bold = true,
---         plus on_click/on_scroll/hover/id/tooltip }
function L.textbar(text, fraction, opts)
   opts = opts or {}
   local f = num(fraction) or 0
   if f > 1.0001 then f = f / 100 end
   f = math.max(0, math.min(1, f))
   local color = L.color(opts.color or L.heat(f * 100, opts.lo or 50, opts.hi or 80))
   local rest = K().color.mix(color, L.color("bg"), opts.dim or 0.7)
   local fg = L.color(opts.fg or "bg")
   local bold = opts.bold ~= false
   local cs = cells(text)
   local total = 0
   for _, c in ipairs(cs) do total = total + c[2] end
   local split = math.floor(f * total + 0.5)
   local a, b, w = {}, {}, 0
   for _, c in ipairs(cs) do
      if w < split then a[#a + 1] = c[1] else b[#b + 1] = c[1] end
      w = w + c[2]
   end
   local spans = {}
   if #a > 0 then spans[#spans + 1] = { text = table.concat(a), fg = fg, bg = color, bold = bold } end
   if #b > 0 then spans[#spans + 1] = { text = table.concat(b), fg = color, bg = rest, bold = bold } end
   return handlers(spans, opts)
end

--- Colored blocks joined by short blends, for title bars:
--- lf.segments({ { "kono", "fg" }, { "ouroboros", "cyan" }, { "3h 2m", "blue" } })
--- Each segment is { text, background, fg = text color (default "bg"), bold = true }.
--- opts: { blend = 3 (cells of fade between segments), pad = 1 }
function L.segments(list, opts)
   opts = opts or {}
   local blend, pad = opts.blend or 3, string.rep(" ", opts.pad or 1)
   local spans = {}
   local prev
   for _, seg in ipairs(list) do
      if seg[1] ~= nil and seg[1] ~= "" then
         local bg = L.color(seg[2] or "fg")
         if prev then
            for i = 1, blend do
               spans[#spans + 1] = { text = " ", bg = K().color.mix(prev, bg, i / (blend + 1)) }
            end
         end
         spans[#spans + 1] = {
            text = pad .. tostring(seg[1]) .. pad,
            fg = L.color(seg.fg or "bg"),
            bg = bg,
            bold = seg.bold ~= false,
         }
         prev = bg
      end
   end
   return spans
end

--- `text` scrolling through a window `width` cells wide (shown as is when it fits).
--- opts: { speed = 4 (cells per second), gap = "   " (between repeats), style }
function L.marquee(text, width, opts)
   opts = opts or {}
   text = tostring(text or "")
   width = math.max(1, math.floor(width or 20))
   if L.width(text) <= width then
      return L.span(text .. string.rep(" ", width - L.width(text)), opts.style)
   end
   local cs = cells(text .. (opts.gap or "   "))
   local start = math.floor(L.time() * (opts.speed or 4)) % #cs
   local out, w, i = {}, 0, start
   while true do
      local c = cs[i % #cs + 1]
      if w + c[2] > width then break end
      out[#out + 1] = c[1]
      w = w + c[2]
      i = i + 1
   end
   return L.span(table.concat(out) .. string.rep(" ", width - w), opts.style)
end

local SPINNER = { "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }

--- The current frame of a spinner. frames = a list or a string of single characters
--- (default braille dots); speed = frames per second (default 10).
function L.spinner(frames, speed)
   if type(frames) == "string" then
      local list = {}
      for _, cp in utf8.codes(frames) do list[#list + 1] = utf8.char(cp) end
      frames = list
   end
   frames = frames or SPINNER
   return frames[math.floor(L.time() * (speed or 10)) % #frames + 1]
end

---------------------------------------------------------------- interaction

--- A clickable label: lf.button("⏭", mpris.next). opts: { style, hover, id, on_scroll,
--- tooltip, pad = false }. The label is markup.
function L.button(label, on_click, opts)
   opts = opts or {}
   local text = tostring(label)
   if opts.pad ~= false then text = " " .. text .. " " end
   return {
      markup = text,
      style = opts.style or "button",
      hover = opts.hover or "button_hover",
      on_click = on_click,
      on_scroll = opts.on_scroll,
      id = opts.id,
      tooltip = opts.tooltip,
   }
end

--- Text that reacts to the mouse: lf.link("{u}docs{/}", function(e) ... end).
function L.link(label, on_click, opts)
   opts = opts or {}
   return {
      markup = tostring(label),
      style = opts.style or "link",
      hover = opts.hover or { bold = true },
      on_click = on_click,
      id = opts.id,
      tooltip = opts.tooltip,
   }
end

--- A toggle bound to state[key]: shows `on` or `off`, flips on click.
function L.toggle(key, on, off, opts)
   local value = state[key]
   return L.button(value and (on or "on") or (off or "off"), function() state[key] = not state[key] end, opts)
end

---------------------------------------------------------------- nodes

--- A text panel. Same as returning the table itself; reads better.
function L.panel(opts) return opts end

--- A logo panel. opts: { name = "auto"|"arch"|..., colors = {...}, lines = {...},
--- file = "path", bold = true, plus any box option }
function L.logo(opts)
   local n = {}
   for k, v in pairs(opts or {}) do n[k] = v end
   n.logo = n.name or n.logo or true
   n.name = nil
   return n
end

local function group(direction, children, opts)
   local n = {}
   for k, v in pairs(opts or {}) do n[k] = v end
   n.children = children
   n.direction = direction
   return n
end

--- Children side by side.
function L.row(children, opts) return group("horizontal", children, opts) end
--- Children stacked.
function L.column(children, opts) return group("vertical", children, opts) end

--- A canvas panel: fn(c) draws on a w×h grid (see the canvas methods in the README).
function L.canvas(w, h, fn, opts)
   local n = {}
   for k, v in pairs(opts or {}) do n[k] = v end
   n.width, n.height, n.canvas = w, h, fn
   return n
end

--- Take a node out of the flow and put it at (x, y) from `anchor` ("top_left", "top",
--- "top_right", "left", "center", "right", "bottom_left", "bottom", "bottom_right").
function L.at(x, y, node, anchor)
   local n = {}
   if type(node) ~= "table" or (node.lines == nil and node.children == nil and node.logo == nil and node.canvas == nil and node.text == nil) then
      n.lines = type(node) == "table" and node or { node }
   else
      for k, v in pairs(node) do n[k] = v end
   end
   n.x, n.y, n.anchor = x or 0, y or 0, anchor or n.anchor or "top_left"
   return n
end

---------------------------------------------------------------- icons

--- Nerd Font icons (need a Nerd Font in the terminal).
L.icons = {
   user = "", host = "󰒋", os = "", kernel = "", uptime = "󰔟", packages = "󰏖",
   shell = "", terminal = "", de = "󰧨", wm = "", display = "󰍹", theme = "󰉼",
   font = "", cpu = "", gpu = "󰢮", memory = "", swap = "󰓡", disk = "󰋊",
   network = "󰈀", wifi = "󰖩", battery = "󰁹", media = "󰎈", locale = "", load = "󰊚",
   play = "", pause = "", stop = "", machine = "󰇄", ip = "󰩟",
}

---------------------------------------------------------------- default layout

--- What loopfetch shows when the config has no `panels`.
function L.default_panels()
   local f = fetch
   local info = {
      { { text = f.user.name or "?", style = "title" }, { text = "@", style = "dim" }, { text = f.host.name or "?", style = "title" } },
      L.sep(24),
   }
   for _, l in ipairs(L.kvs({
      { "os", f.os.pretty },
      { "kernel", f.kernel.release },
      { "uptime", f.uptime.text },
      { "packages", f.packages.text },
      { "shell", L.versioned(f.shell) },
      { "terminal", L.versioned(f.terminal) },
      { "cpu", f.cpu.name and (f.cpu.name .. " · " .. L.percent(f.cpu.usage)) },
      { "gpu", f.gpu.name },
      { "memory", L.usage(f.memory) },
   })) do info[#info + 1] = l end
   info[#info + 1] = ""
   info[#info + 1] = L.palette()
   return { L.logo(), info }
end

return L
