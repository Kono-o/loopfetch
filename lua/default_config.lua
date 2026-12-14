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
   margin = 2,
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
   -- purple = "#c4a7e7",
   -- brand = "#ff8800",
}

-- Named styles, usable in markup ("{title}...{/}") and anywhere a style goes. A style is a
-- color or { fg, bg, bold, italic, underline, dim, reverse, strike, style = "base" }.
-- Built-ins: title key value dim accent good warn bad border button button_hover link
-- tooltip tooltip_border.
styles = {
   sep = "surface",
}

local palette = { "red", "orange", "yellow", "green", "cyan", "blue", "purple" }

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

local logos = lf.logo_names()

-- A usage bar with its number, colored green → yellow → red by value, and optionally a
-- sparkline of recent readings (`history` = a fetch.history path).
local function meter(pct, history)
   if pct == nil then return nil end
   return lf.line(
      lf.bar(pct / 100, 14, { colors = { "green", "yellow", "red" }, color_by_value = true }),
      lf.f(" ${p|percent|lpad:4}", { p = pct }),
      history and " " or nil,
      history and lf.spark(fetch.history(history, 12), 12, { min = 0, max = 100, colors = { "green", "yellow", "red" } })
   )
end

-- Hover the cpu row: per-core usage and a minute of history.
local function cpu_tooltip()
   local lines = { "{title}cpu{/} {dim}last minute{/}" }
   for _, l in ipairs(lf.graph(fetch.history("cpu.usage", 60), 30, 3, { min = 0, max = 100, colors = { "green", "yellow", "red" } })) do
      lines[#lines + 1] = l
   end
   for i, u in ipairs(fetch.cpu.per_core or {}) do
      lines[#lines + 1] = lf.line(lf.f("{key}${i|lpad:2}{/} ", { i = i }), lf.bar(u / 100, 20, { colors = { "green", "red" }, color_by_value = true }), lf.f(" ${u|percent|lpad:4}", { u = u }))
   end
   return lines
end

-- "key      value", or nothing when the value is missing.
local function row(key, value)
   if value == nil or value == "" then return nil end
   return lf.line(lf.f("{key}${k|pad:10}{/}", { k = key }), value)
end

-- Now playing, with clickable controls and a click-to-seek bar.
local function media_rows(m)
   if not m.available or m.title == "" then return {} end
   local controls = lf.line(
      string.rep(" ", 10),
      lf.button("⏮", mpris.previous), " ",
      lf.button(m.playing and "⏸" or "▶", mpris.play_pause), " ",
      lf.button("⏭", mpris.next)
   )
   local seek = m.length > 0 and lf.line(
      string.rep(" ", 10),
      lf.bar(m.progress, 14, {
         colors = palette,
         hover = { bg = "surface" },
         -- e.fx is where along the bar you clicked (0..1), so you can click or drag to seek;
         -- scrolling seeks by 5 s.
         on_click = function(e) mpris.set_position(e.fx * m.length) end,
         on_scroll = function(e) mpris.seek(5 * e.delta) end,
      }),
      lf.f(" {dim}${p} / ${l}{/}", { p = m.position_text, l = m.length_text })
   ) or nil
   return {
      row("media", lf.f("{accent}${icon}{/} ${t|trunc:34}", {
         icon = m.playing and "▶" or "⏸",
         t = lf.join({ m.artist, m.title }, " – "),
      })),
      seek,
      controls,
   }
end

-- Called `tps` times a second. Returns panels: lists of lines, logos, groups
-- (lf.row/lf.column) or canvases. Any panel takes box options: border, title, padding,
-- margin, width/height (cells or "50%"), align, style, wrap, overflow = "ellipsis", and
-- mouse handlers (on_click, on_scroll, hover, tooltip). Misspelled keys are reported.
function panels(ctx)
   local f = fetch
   local info = {
      -- {gradient:...} colors each character along the gradient.
      lf.f("{gradient:red:purple:blue b}${user.name}{/}{dim}@{/}{gradient:blue:green b}${host.name}{/}"),
      lf.sep(28, "─", "sep"),
      row("os", lf.f("${os.pretty}")),
      row("host", lf.f("${machine.model}")),
      row("kernel", lf.f("${kernel.release}")),
      row("uptime", lf.f("${uptime.text}")),
      row("packages", lf.span(lf.f("${packages.text|trunc:40}"), { tooltip = f.packages.text })),
      row("shell", lf.versioned(f.shell)),
      row("terminal", lf.versioned(f.terminal)),
      row("desktop", f.desktop.de and lf.f("${de} {dim}(${wm}){/}", f.desktop) or f.desktop.wm),
      row("display", lf.f("${display.text}")),
      row("cpu", lf.m(lf.f("${cpu.name} {dim}·{/} ${cpu.temp|temp|heat:65:85}"), { tooltip = cpu_tooltip })),
      row("", meter(f.cpu.usage, "cpu.usage")),
      row("gpu", lf.f("${gpu.name}")),
      row("", meter(f.gpu.usage)),
      row("memory", lf.span(lf.usage(f.memory), {
         tooltip = f.swap.total and f.swap.total > 0 and lf.f("{key}swap{/} ${u}", { u = lf.usage(f.swap) }) or nil,
      })),
      row("", meter(f.memory.percent, "memory.percent")),
      row("disk", lf.usage(f.disks)),
      row("", meter(f.disks.percent)),
      row("network", f.network.ip and lf.f("${ip}  {good}↓${rx|rate}{/}  {warn}↑${tx|rate}{/}",
         { ip = f.network.ip, rx = f.network.rx_rate, tx = f.network.tx_rate })),
      row("battery", f.battery.present and lf.f("${percent|percent|heat:40:20} ${status}", f.battery) or nil),
   }
   for _, line in ipairs(media_rows(f.media)) do info[#info + 1] = line end
   info[#info + 1] = ""
   -- Click the swatches to try the next theme.
   local themes = lf.themes()
   local swatches = lf.palette({ colors = palette, char = "▅▅▅" })
   swatches.on_click = function()
      state.theme = (state.theme or 1) % #themes + 1
      lf.set("theme", themes[state.theme])
   end
   swatches.tooltip = lf.f("theme {accent}${t}{/} {dim}· click for the next{/}", { t = lf.get("theme") })
   info[#info + 1] = swatches

   -- Click the logo to cycle through the built-in logos (state survives reloads).
   local logo = lf.logo({
      name = state.logo or "auto",
      on_click = function()
         state.i = ((state.i or 0) % #logos) + 1
         state.logo = logos[state.i]
      end,
   })

   return { logo, info }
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
