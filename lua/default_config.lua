-- loopfetch config  ·  ~/.config/loopfetch/config.lua
--
-- Saved changes reload live. `loopfetch --check` validates this file, `loopfetch --once`
-- prints one frame and exits, `loopfetch --print-config` prints this default again.
--
-- Globals (read-only, so you can't break them by accident):
--   fetch.*   system info. Reading `fetch.cpu` is what makes loopfetch fetch the CPU: modules
--             you never read are never probed. `loopfetch --list modules` shows them all,
--             `loopfetch --json cpu,memory` shows their fields.
--   lf.*      formatting, layout, mouse and control helpers (reference at the bottom).
--   mpris.*   media controls: play_pause, next, previous, seek(s), set_position(s), ...
--   konfig.*  generic helpers: clamp, lerp, round, merge, map, split, truncate, fmt,
--             color.mix / sample / gradient / lighten / darken / rainbow, ...
--   state     a table for your own state; it survives reloads.
--
-- Formatting in one minute:
--   "plain text"                         a line
--   "{key}os{/} {red bold}hot{/}"        markup: {style} ... {/}. A style is a name from
--                                         `styles`, a color (theme name like red/purple,
--                                         or "#hex"), fg:/bg:<color>, bold/b,
--                                         italic/i, underline/u, dim, reverse, strike/s,
--                                         rainbow, gradient:<c1>:<c2>... ; {{ is a literal {
--   lf.f("${cpu.usage|percent|heat}")    templates: fetch data (or vars) through filters;
--                                         heat colors it good/warn/bad by value
--   { text = "x", fg = "red", on_click = fn, hover = "accent", tooltip = "hi" }
--                                         a span: exact text, any style, mouse handlers
--   lf.spark(fetch.history("cpu.usage", 20), 20)   a sparkline of the last 20 readings
--   lf.button("⏭", mpris.next)           a clickable button
--   lf.canvas(w, h, function(c) ... end) draw cell by cell; draw(c) does it on the screen

---------------------------------------------------------------- settings

fps = 30           -- redraws per second
tps = 10           -- panels() calls per second
background = ""    -- whole-screen background color ("" = terminal's own)

layout = {
   direction = "horizontal", -- how the panels returned by panels() are placed: horizontal | vertical
   gap = 4,                  -- cells between them
   align = "center",         -- where the whole thing sits: left | center | right
   valign = "center",        -- top | center | bottom
   cross = "center",         -- how panels line up with each other
   margin = 1,
   reverse = false,          -- reverse the panel order
}

logo = {
   name = "auto",   -- "auto" (your distro), a built-in (`loopfetch --list logos`), or "none"
   colors = {},     -- override the logo colors ($1, $2, ... in logo lines)
   lines = {},      -- or draw your own: { "$1/\\", "$2\\/" }
   file = "",       -- or load one from a file
   bold = true,
}

-- The theme names the colors bg fg surface overlay muted red orange yellow green cyan blue
-- purple pink, and every built-in style is made of them. `loopfetch --list themes`:
-- catppuccin catppuccin-latte gruvbox nord tokyonight dracula rose-pine everforest mono.
theme = "catppuccin"

-- Change a theme color or add your own; usable anywhere a color goes ("{brand}x{/}").
colors = {
   -- cyan = "#7fe0d0",
   -- brand = "#ff8800",
}

-- Named styles, usable in markup ("{title}...{/}") and anywhere a style goes. A style is a
-- color or { fg, bg, bold, italic, underline, dim, reverse, strike, style = "base" }.
-- Built-ins: title key value dim accent good warn bad border button button_hover link
-- tooltip tooltip_border. This config keeps to the cool end of the theme.
styles = {
   title = { fg = "cyan", bold = true },
   key = { fg = "cyan", bold = true },
   accent = "cyan",
   button = { fg = "fg", bg = "surface" },
   button_hover = { fg = "bg", bg = "cyan", bold = true },
   tooltip_border = "cyan",
}

-- Seconds between refreshes, per module (false = fetch once). Defaults are sensible.
refresh = {
   -- cpu = 0.5,
}

-- Keys: an action name (`loopfetch --list actions`), false to unbind, or a function.
keys = {
   -- m = "play_pause",
   -- t = function() lf.set("logo.name", "arch") end,
}

notifications = { enabled = true, duration = 3 }

---------------------------------------------------------------- panels

-- One box, centered on the screen: its border and row keys fade down this gradient, and
-- usage shows as text that fills up like a bar.
local GRADIENT = { "green", "cyan", "blue" }
local WIDTH = 46 -- the info column, in cells
local logos = lf.logo_names()

-- Row `i` of `n`'s color along the gradient.
local function shade(i, n)
   return konfig.color.sample(lf.colors(GRADIENT), (i - 1) / math.max(1, n - 1))
end

local function lower(s) return s and s ~= "" and string.lower(s) or nil end

-- "1d 03h 21m 10s", ticking between uptime reads.
local function uptime()
   local s = fetch.uptime.seconds
   if not s then return nil end
   s = math.floor(s + (fetch.age("uptime") or 0))
   local hms = string.format("%02dh %02dm %02ds", s % 86400 // 3600, s % 3600 // 60, s % 60)
   return s >= 86400 and (s // 86400 .. "d " .. hms) or hms
end

-- "[4.3 GiB / 7.7 GiB] (55%)": the text fills with color as usage grows.
local function usage(t, lo, hi, opts)
   if type(t) ~= "table" or not t.total or t.total == 0 then return nil end
   local pct = t.percent or t.used / t.total * 100
   local o = { lo = lo, hi = hi }
   for k, v in pairs(opts or {}) do o[k] = v end
   return lf.line(
      lf.textbar(lf.f("[${u|bytes} / ${t|bytes}]", { u = t.used, t = t.total }), pct / 100, o),
      " ",
      lf.m(lf.f("(${p|percent|heat:" .. lo .. ":" .. hi .. "})", { p = pct }))
   )
end

-- Hover the cpu row: per-core usage and a minute of history.
local function cpu_tooltip()
   local lines = { "{title}cpu{/} {dim}last minute{/}" }
   for _, l in ipairs(lf.graph(fetch.history("cpu.usage", 60), 30, 3, { min = 0, max = 100, colors = GRADIENT })) do
      lines[#lines + 1] = l
   end
   for i, u in ipairs(fetch.cpu.per_core or {}) do
      lines[#lines + 1] = lf.line(lf.f("{key}${i|lpad:2}{/} ", { i = i }), lf.textbar(lf.f("${u|percent|lpad:4}", { u = u }) .. string.rep(" ", 16), u / 100))
   end
   return lines
end

-- Now playing: scrolling title, a seek bar you can click, drag or scroll, and controls.
local function media(color)
   local m = fetch.media
   if not m.available or m.title == "" then
      return { { text = "♪ ", fg = color, bold = true }, { text = "nothing playing", style = "dim" } }
   end
   local about = lf.join({ m.artist, m.title }, " — ") .. (m.album ~= "" and (" [" .. m.album .. "]") or "")
   local seek = m.length > 0 and lf.textbar(lf.f(" ${p} / ${l} ", { p = m.position_text, l = m.length_text }), m.progress, {
      color = color,
      on_click = function(e) mpris.set_position(e.fx * m.length) end,
      on_scroll = function(e) mpris.seek(5 * e.delta) end,
      tooltip = "click or drag to seek · scroll ±5 s",
   }) or nil
   return {
      lf.line({ text = "♪ ", fg = color, bold = true }, lf.marquee(string.lower(about), WIDTH - 2, { style = "value" })),
      lf.line(
         "  ",
         lf.button("⏮", mpris.previous), " ",
         lf.button(m.playing and "⏸" or "▶", mpris.play_pause), " ",
         lf.button("⏭", mpris.next), "  ",
         seek
      ),
   }
end

-- Called `tps` times a second. Returns panels: lists of lines, logos, groups
-- (lf.row/lf.column) or canvases. Any panel takes box options: border, border_gradient,
-- title, padding, margin, width/height (cells or "50%"), align, style, wrap,
-- overflow = "ellipsis", and mouse handlers (on_click, on_scroll, hover, tooltip).
-- Misspelled keys are reported.
function panels(ctx)
   local f = fetch
   local spin = lf.spinner()

   -- Each row is a function of its color, added only when there's something to show.
   local rows = {}
   local function add(build) rows[#rows + 1] = build end
   -- "key value ~ key value", keys in the row's color.
   local function pairs_row(items)
      local any = false
      for _, kv in ipairs(items) do if kv[2] ~= nil and kv[2] ~= "" then any = true end end
      if not any then return end
      add(function(color)
         local line = {}
         for _, kv in ipairs(items) do
            if kv[2] ~= nil and kv[2] ~= "" then
               if #line > 0 then line[#line + 1] = { text = " ~ ", fg = color } end
               line[#line + 1] = { text = kv[1] .. " ", fg = color, bold = true }
               line[#line + 1] = { text = tostring(kv[2]), style = "value", bold = #line == 1 }
            end
         end
         return line
      end)
   end
   local function bar_row(value)
      if value then add(function(color) return lf.line({ text = " > ", fg = color, bold = true }, value) end) end
   end

   local d = f.desktop
   local board = f.machine.model and (f.machine.model .. (f.machine.bios and f.machine.bios.firmware and (" (" .. f.machine.bios.firmware .. ")") or ""))
   pairs_row({ { "os", lower(f.os.pretty) }, { "kr", f.kernel.release and f.kernel.release:gsub("%-%a+$", "") } })
   pairs_row({ { "lm", lower(d.display_manager) }, { "mb", lower(board) } })
   if d.de then
      pairs_row({ { "de", lower(d.de) }, { "wm", lower(d.wm) } })
   else
      pairs_row({ { "wm", lower(d.wm) }, { "cm", d.compositor and (lower(d.compositor) .. (d.session and (" (" .. d.session .. ")") or "")) } })
   end
   pairs_row({ { "tm", lower(f.terminal.name) }, { "sh", lower(lf.versioned(f.shell)) }, { "pk", f.packages.total } })

   local cpu = f.cpu
   if cpu.name then
      add(function(color)
         return {
            { text = "cpu ", fg = color, bold = true },
            { text = lf.f("${n|lower} (${c}) ", { n = cpu.name, c = cpu.cores }), style = "value", bold = true },
            { text = spin, fg = color },
            cpu.temp and lf.m(lf.f(" (${t|temp|heat:70:85})", { t = cpu.temp })) or nil,
            tooltip = cpu_tooltip,
         }
      end)
   end
   bar_row(usage(f.memory, 50, 80))

   local gpu = f.gpu
   if gpu.name then
      local name = gpu.name:gsub("^NVIDIA ", ""):gsub("^AMD ", ""):gsub("^Intel ", "")
      add(function(color)
         return {
            { text = "gpu ", fg = color, bold = true },
            { text = string.lower(name) .. (gpu.freq and lf.f(" (${f|freq})", { f = gpu.freq }) or "") .. " ", style = "value", bold = true },
            { text = spin, fg = color },
            gpu.temp and lf.m(lf.f(" (${t|temp|heat:80:90})", { t = gpu.temp })) or nil,
         }
      end)
      bar_row(usage(gpu.vram, 50, 80))
   end
   if f.disks.total then
      add(function(color) return lf.line({ text = "dk  ", fg = color, bold = true }, usage(f.disks, 60, 85)) end)
   end
   local net = f.network
   if net.ip then
      add(function(color)
         return lf.line({ text = "net ", fg = color, bold = true }, { text = net.ip, style = "value" },
            lf.m(lf.f("  {good}↓${rx|rate}{/}  {warn}↑${tx|rate}{/}", { rx = net.rx_rate, tx = net.tx_rate })))
      end)
   end
   if f.battery.present then
      pairs_row({ { "bt", lf.f("${percent|percent} ${status|lower}", f.battery) } })
   end
   -- Recent cpu usage as a gradient area chart (once there's some history).
   local history = f.history("cpu.usage", WIDTH * 2)
   if #history > 1 then
      add(function() return "" end)
      for _, l in ipairs(lf.graph(history, WIDTH, 3, { min = 0, max = 100, colors = GRADIENT })) do
         add(function() return l end)
      end
   end
   add(function() return "" end)
   add(function(color) return media(color)[1] end)
   if f.media.available and f.media.title ~= "" then add(function(color) return media(color)[2] end) end

   local info = {}
   for i, build in ipairs(rows) do info[#info + 1] = build(shade(i, #rows)) end

   -- Click the logo to cycle through the built-in logos (state survives reloads).
   local logo = lf.logo({
      name = state.logo or "auto",
      on_click = function()
         state.i = ((state.i or 0) % #logos) + 1
         state.logo = logos[state.i]
      end,
      tooltip = "click for the next logo",
   })

   return {
      {
         border = true,
         border_gradient = GRADIENT,
         title = lf.segments({
            { lower(f.user.name), "fg" },
            { lower(f.host.name), "cyan" },
            { uptime(), "blue" },
         }),
         padding = { 1, 2 },
         direction = "horizontal",
         gap = 4,
         cross = "center",
         children = {
            { width = WIDTH, overflow = "ellipsis", lines = info },
            logo,
         },
      },
   }
end

-- Optional hooks:
--
-- function on_key(key)                 -- return true to stop the default action
--    if key == "g" then lf.notify("hello!") return true end
-- end
--
-- function on_mouse(e)                 -- every mouse event: e.kind, e.x, e.y, e.button
-- end
--
-- function draw(c)                     -- paint over the finished screen, cell by cell
--    local m = lf.mouse()
--    if m.x then c:paint(m.x, m.y, 1, 1, { reverse = true }) end
-- end

---------------------------------------------------------------- lf reference
-- text        f(template, vars) filter(name, fn) m(markup) raw(text) span(text, style)
--             line(...) chars(text, fn(i, ch, n)) escape(text)
--   filters   bytes si rate percent round int fmt temp freq clock duration upper lower
--             title trim trunc pad lpad center sep join len yesno bar default raw
--             heat:lo:hi style:name
-- color       color(name) colors(list) theme(name?) themes() heat(n, lo, hi)
-- charts      spark(values, width, opts) graph(values, width, height, opts)
-- effects     textbar(text, fraction, opts) segments(list, opts) marquee(text, w, opts)
--             spinner(frames, speed)
-- widgets     kv(key, value, opts) kvs(rows, opts) bar(fraction, width, opts)
--             gradient(text, colors, shift) rainbow(text) palette(opts) sep(w, ch, style)
--             columns(rows, opts) button(label, on_click, opts) link(label, fn) toggle(key)
-- panels      panel(opts) logo(opts) row(children, opts) column(children, opts)
--             canvas(w, h, fn, opts) at(x, y, node, anchor)
-- formatting  bytes rate usage percent freq temp clock duration join versioned when
--             num(v) (a number, or nil for nil/NaN/inf)
-- mouse       mouse() hovered(id) rect(id); handlers: on_click(e) on_scroll(e) hover id
--             tooltip (text, lines, or a function returning them)
--             e = { kind, x, y, rx, ry, w, h, fx, fy, button, delta, id }; dragging after
--             a click calls the same on_click with e.kind == "drag"
-- control     set(path, v) get(path) reset(path) apply(t) notify(text) warn(text)
--             action(name) quit() reload() toggle_debug()
-- runtime     time() frame() tick() fps() size() width(text) version logo_names() icons.*
-- fetch       fetch.<module> ready(name) refresh(name) age(name) interval(name, s)
--             history("module.path", n) pause(on) paused() modules() all()
-- canvas c    c.width c.height set get print fill paint box line clear draw region each
