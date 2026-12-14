# loopfetch

A live system fetch for the terminal. It looks like neofetch, but it keeps running: CPU,
memory, network, media and everything else update in place, and the whole layout is a Lua
script you can change while it runs.

Built on [katatui](https://github.com/Kono-o/katatui) (TUI loop),
[konfig](https://github.com/Kono-o/konfig) (Lua config + helpers) and
[kolor](https://github.com/Kono-o/kolor) (colors).

```
loopfetch            # live view; q quits, h shows the keys
loopfetch --once     # print once and exit, like a classic fetch
loopfetch --json     # every fetch module as JSON (or: --json cpu,memory)
```

## How fetching works

Every piece of info is a **module** (`loopfetch --list modules`): `user host os kernel
machine uptime load cpu memory swap gpu disks network battery packages shell terminal
desktop display theme locale media`.

* **Demand-driven.** A module is only probed while the config reads it. Don't show the GPU
  and NVML is never loaded; don't show packages and the package databases are never read.
* **Off the UI thread.** Probes run on background lanes: fast procfs/sysfs reads share one,
  while NVML, subprocesses (`rpm -qa`, `xrandr`, `gsettings`) and D-Bus (MPRIS) each get
  their own, so a slow probe never stalls the display.
* **Right refresh rate per module.** Static facts (OS, kernel, CPU model) are read once;
  live ones refresh on their own interval (CPU 1 s, disks 5 s, packages 5 min, ...), which
  the config can change.
* **Direct reads.** Info comes straight from `/proc`, `/sys`, `os-release`, DMI, `pci.ids`,
  package databases and the process tree, without shelling out where a file will do. The
  running shell and terminal are found by walking up the process tree, not guessed from
  `$SHELL`. Rates (CPU usage, network and disk traffic) are real deltas, and the media
  position is extrapolated between polls.
* **History.** `fetch.history("cpu.usage", 60)` returns the last 60 readings of any number
  (`"cpu.per_core.3"`, `"network.rx_rate"`, ...). Readings are recorded on every probe, so
  nothing is lost between frames, and they survive config reloads.

`loopfetch --once` takes about 0.2 s.

## Config

`~/.config/loopfetch/config.lua` is written on first run (`loopfetch --print-config`
shows the default). Saving it reloads loopfetch; a broken edit keeps the last good config
and shows the error. `loopfetch --check` validates a config, and `-c PATH` uses another.

`panels()` returns what to show. The simple things are one-liners; every layer below them
is there when you need it.

```lua
function panels()
   return {
      lf.logo(),
      {
         "{title}hello{/} {dim}from loopfetch{/}",                -- markup
         lf.f("{key}cpu{/}  ${cpu.name} ${cpu.usage|percent|heat}"),  -- templates
         lf.spark(fetch.history("cpu.usage", 30), 30),            -- charts
         lf.line(lf.button("⏮", mpris.previous, { tooltip = "previous" }), " ",
                 lf.button("⏭", mpris.next, { tooltip = "next" })),
      },
   }
end
```

### Themes and colors

`theme = "gruvbox"` picks one of `catppuccin catppuccin-latte gruvbox nord tokyonight
dracula rose-pine everforest mono` (`loopfetch --list themes` shows swatches). A theme names
13 colors (`bg fg surface overlay muted red orange yellow green cyan blue purple pink`), and
the built-in styles (`title key value dim accent good warn bad border button button_hover
link tooltip tooltip_border`) are made of them. So `{red}`, `fg = "purple"` and gradients
follow the theme. `colors = { purple = "#c4a7e7", brand = "#f80" }` changes or adds colors,
`styles = { ... }` changes or adds styles, and `lf.set("theme", "nord")` switches live.
`lf.color("red")` gives the hex value (style names work too: `lf.color("warn")`), and
`lf.theme()` / `lf.themes()` describe them.

### Text

* **Markup** in any line string: `{style}...{/}`. A style is a name from `styles`, a color
  (`#f80`, `crimson`), `fg:`/`bg:<color>`, `bold`/`b`, `italic`/`i`, `underline`/`u`, `dim`,
  `reverse`, `strike`/`s`, or a per-character effect: `rainbow`, `rainbow:<speed>`,
  `gradient:<c1>:<c2>...`. `{{` is a literal `{`; tags that don't parse show as text.
* **Templates**: `lf.f("${memory.used|bytes} of ${memory.total|bytes}")` reads fetch data
  (or a vars table, `state`, `mouse`, `time`) through filters: `bytes si rate percent round
  int fmt temp freq clock duration upper lower title trim trunc pad lpad center sep join len
  yesno bar default raw`, plus your own via `lf.filter(name, fn)`. Inserted values are
  escaped, so data can't inject markup. `heat:lo:hi` colors a value `good`/`warn`/`bad` by
  thresholds (`${cpu.temp|temp|heat:60:80}`; with `lo > hi` lower is worse, as for a
  battery), and `style:name` wraps it in any style. `lf.heat(n, lo, hi)` gives the style
  name.
* **Spans**: `{ text = "exact", fg = "#fff", bg = ..., bold = true, style = "key" }`, or
  `{ markup = "..." }`. A line is a list of these; `nil` lines are skipped.
* **Per character**: `lf.chars(text, function(i, ch, n) return style end)`.
* **Charts**: `lf.spark(values, width, opts)` is a one-line `▁▂▄█` sparkline.
  `lf.graph(values, width, height, opts)` returns lines for a braille area or line chart
  (`fill = false`), or a block chart (`blocks = true`). Both take `min`, `max`, `colors`
  (low → high) and `style`.
* **Effects**: `lf.textbar("[4.1 GiB / 7.7 GiB]", 0.53)` is text that fills with color
  like a progress bar (colored good → bad by value unless given a `color`).
  `lf.segments({ { "kono", "fg" }, { "host", "cyan" } })` makes a title bar of colored
  blocks with blended joins. `lf.marquee(text, width)` scrolls text that doesn't fit, and
  `lf.spinner()` is an animated spinner.
* **Long text**: `wrap = true` on a panel word-wraps its lines to its `width` (or
  `max_width`), and `overflow = "ellipsis"` cuts them with `…` instead. Styles and handlers
  survive the reflow.
* **Typos are errors.** An unknown key in a panel or span (`bordr = true`) is reported with
  a suggestion (`did you mean "border"?`). Keys starting with `_` are yours to use.

### Boxes and layout

Any panel can have `border` (with `border_gradient = { "green", "blue" }` to fade it from
top to bottom), `title` (text or spans, such as `lf.segments`), `padding`, `margin`, `width`/`height` (cells or
`"50%"`), `min_`/`max_` sizes, `align`/`valign` and a fill `style`. Groups (`lf.row`,
`lf.column`) take `gap`, `justify` (start, center, end, between, around, evenly), `cross`
(start, center, end, stretch), and children with `grow = n` share leftover space.
`lf.at(x, y, node, "bottom_right")` takes a panel out of the flow and pins it to the screen.

### Mouse

Any panel, line or span can have `on_click = function(e)`, `on_scroll = function(e)`,
`hover = <style>`, an `id` and a `tooltip`: text, lines (charts too), or a function that
returns them, called only while the tooltip is showing. The tooltip box follows the mouse
and stays on screen. The event `e` has `kind`, `x, y`, the position inside the element
(`rx, ry`, `w, h`, and `fx, fy`, 0..1 across it, for seek bars and sliders), `button` and
`delta`. Holding the button and dragging keeps calling the `on_click` it went down on, with
`e.kind == "drag"`, so a slider can be scrubbed. `lf.mouse()`, `lf.hovered(id)` and `lf.rect(id)` read the mouse and the last
frame's layout; `on_mouse(e)` sees every mouse event. `--no-mouse` turns capture off.

### Canvases

`lf.canvas(w, h, function(c) ... end)` is a panel you draw cell by cell, and
`function draw(c)` gets the whole finished screen to paint over:

| `c.width`, `c.height` | size |
|---|---|
| `c:set(x, y, ch, style)` / `c:get(x, y)` | one cell |
| `c:print(x, y, text, style)` | markup or spans; returns the x after it |
| `c:fill(x, y, w, h, ch, style)` / `c:paint(x, y, w, h, style)` | fill, or restyle keeping the text |
| `c:box(x, y, w, h, { border, style, title, fill })`, `c:line(x1, y1, x2, y2, ch, style)` | shapes |
| `c:draw(x, y, node)` | lay out any panel at a spot |
| `c:region(x, y, w, h, fn or { on_click, on_scroll, hover, id })` | clickable area |
| `c:each(function(x, y, ch) return ch2, style end)`, `c:clear()` | every cell |

### State and settings

`state` is your table; it survives reloads (`state.clicks = (state.clicks or 0) + 1`).
`lf.set("layout.direction", "vertical")` changes any setting live.

### Lua globals

All of these are read-only, so a config can't break them by accident.

| global | what |
|---|---|
| `fetch.<module>` | system info (`loopfetch --json <module>` shows the fields); `fetch.history/ready/refresh/age/interval/pause/modules/all` |
| `lf` | everything above, plus `kv kvs bar spark graph gradient rainbow palette sep columns link toggle`, `bytes rate usage percent freq temp clock duration join versioned heat`, `color colors theme themes`, `set get reset apply notify warn action quit reload toggle_debug`, `time frame fps size width`, `icons` |
| `mpris` | media controls: `play_pause play pause stop next previous seek set_position set_volume set_shuffle set_loop select` |
| `konfig` | generic helpers from konfig: math, tables, strings, `konfig.color.*` |

Hooks: `panels(ctx)`, `draw(c)`, `on_key(key)` and `on_mouse(e)` (return `true` to swallow
the event), and katatui's `init(rt)` / `tick(rt)`.

### Keys

`q`/`esc` quit · `r` reload · `h`/`?` keys · `d`/`f12` debug bar · `l`/`↑`/`↓` stack
horizontally/vertically · `o`/`←`/`→` reverse order · `f5` refresh · `space` pause.
Media actions (`play_pause`, `next_track`, ...) are available but unbound by default.
`loopfetch --list actions` lists them all.

## Install

```
cargo install --git https://github.com/Kono-o/loopfetch
```

Linux only (it reads procfs/sysfs). NVIDIA stats need the driver's NVML library; AMD and
Intel stats come from sysfs.
