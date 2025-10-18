--========== LOOPFETCH SETTINGS ==========--
SETTINGS = {
    fps = 60, -- frames aka render calls (per second)
    tps = 30, -- ticks aka logical updates (per second)
    rps = 5, -- rate of fetch refreshes (per second)
    order = { "info", "ascii" }, -- order of boxes: info, ascii (a, i also works)
    layout = "horizontal", -- stacking of boxes: horizontal, vertical (or h, v)
    vars = { comp = "idk" }, -- hardcode unfetchables (e.g. comp = 'picom')
}

--========== LOOPFETCH COLORS ==========-- define ur own colors here
COLORS = {
    PASTEL_PINK = "#FFB6C1",
    PASTEL_GREEN = "#77DD77",
    PASTEL_BLUE = "#AEC6CF",
    PASTEL_ORANGE = "#FFCC99",
    PASTEL_CYAN = "#B2FFFF",
    PASTEL_LIME = "#CCFF99",
    PASTEL_PURPLE = "#CDA4DE",
    PASTEL_GOLD = "#FFD700",
    PASTEL_TEAL = "#99EEDD",
    PASTEL_MAGENTA = "#FF99CC",
    PASTEL_SILVER = "#C0C0C0",
    PASTEL_ORANGE2 = "#FFB347",
    PASTEL_YELLOW = "#FFFF99",
}

--========== LOOPFETCH STYLES ==========-- define ur own ansi styles using those colors
STYLES = {
    pastel1 = { fg = COLORS.PASTEL_PINK, bold = true, italic = true },
    pastel2 = { fg = COLORS.PASTEL_GREEN, bold = true },
    pastel3 = { fg = COLORS.PASTEL_BLUE, italic = true },
    pastel4 = { fg = COLORS.PASTEL_ORANGE, bold = true },
    pastel5 = { fg = COLORS.PASTEL_CYAN },
    pastel6 = { fg = COLORS.PASTEL_LIME, italic = true },
    pastel7 = { fg = COLORS.PASTEL_PURPLE, bold = true },
    pastel8 = { fg = COLORS.PASTEL_GOLD },
    pastel9 = { fg = COLORS.PASTEL_TEAL, italic = true },
    pastel10 = { fg = COLORS.PASTEL_MAGENTA, bold = true, italic = true },
    pastel11 = { fg = COLORS.PASTEL_SILVER },
    pastel12 = { fg = COLORS.PASTEL_ORANGE, bold = true },

    border = { fg = "#FFFFFF", bold = true },
}

function tick()
    -- helper functions
    local function span(text, style_name)
        return { text = text, style = STYLES[style_name] }
    end

    local function line(...)
        local spans = { ... }
        table.insert(spans, 1, span("|", "pastel2"))
        table.insert(spans, span("|", "pastel2"))
        return spans
    end

    -- regenerate info lines
    FETCH_LINES = {
        line(span("fps: ", "pastel1"), span(TUI.fps, "pastel2"), span(TUI.frame, "pastel2")),
        line(span("tps: ", "pastel1"), span(TUI.tps, "pastel2"), span(TUI.tick, "pastel2")),
        line(span("elapsed: ", "pastel1"), span(TUI.elapsed, "pastel2")),

        line(span("User: ", "pastel1"), span(FETCH.user, "pastel2")),
        line(span("Host: ", "pastel3"), span(FETCH.host, "pastel4")),
        line(span("Device: ", "pastel5"), span(FETCH.device, "pastel6")),
        line(span("BIOS: ", "pastel7"), span(FETCH.bios.name .. " " .. FETCH.bios.version, "pastel8")),
        line(span("Uptime: ", "pastel9"), span(FETCH.uptime, "pastel10")),
        line(span("OS: ", "pastel1"), span(FETCH.os.name .. " " .. FETCH.os.version, "pastel11")),
        line(span("Arch: ", "pastel2"), span(FETCH.arch, "pastel12")),
        line(span("Kernel: ", "pastel3"), span(FETCH.kern, "pastel4")),
        line(span("Desktop Env: ", "pastel5"), span(FETCH.desk_e or "<none>", "pastel6")),
        line(span("Window Manager: ", "pastel7"), span(FETCH.win_m or "<none>", "pastel8")),
        line(span("Terminal: ", "pastel9"), span(FETCH.term.name .. " " .. FETCH.term.version, "pastel10")),
        line(span("Shell: ", "pastel1"), span(FETCH.shell.name .. " " .. FETCH.shell.version, "pastel2")),
        line(span("Resolution: ", "pastel3"), span(FETCH.resolution, "pastel4")),
        line(span("Processes: ", "pastel5"), span(FETCH.procs, "pastel6")),
        line(span("Packages (total): ", "pastel7"), span(FETCH.pkgs.total, "pastel8")),
    }

    -- Loop: individual package managers
    if FETCH.pkgs then
        for i, pkg in ipairs(FETCH.pkgs) do
            if pkg.name and pkg.count then
                table.insert(FETCH_LINES,
                        line(span("  " .. pkg.name .. ": ", "pastel9"), span(pkg.count, "pastel10"))
                )
            end
        end
    end

    -- CPU
    table.insert(FETCH_LINES, line(span("CPU: ", "pastel1"),
            span(FETCH.cpu.name .. " (" .. FETCH.cpu.cores .. " cores)" .. " (" .. FETCH.cpu.real_cores .. " hardware cores)", "pastel2")))
    table.insert(FETCH_LINES, line(span("CPU Freq: ", "pastel3"), span(FETCH.cpu.freq .. "GHz", "pastel4")))
    table.insert(FETCH_LINES, line(span("CPU Usage: ", "pastel5"), span(FETCH.cpu.usage .. "%", "pastel6")))
    table.insert(FETCH_LINES, line(span("CPU Temp: ", "pastel7"), span(FETCH.cpu.temp .. "°C", "pastel8")))
    table.insert(FETCH_LINES, line(span("RAM: ", "pastel9"),
            span(FETCH.ram.avail .. "/" .. FETCH.ram.total, "pastel10")))
    table.insert(FETCH_LINES, line(span("swap: ", "pastel9"),
            span(FETCH.swap.avail .. "/" .. FETCH.swap.total, "pastel10")))

    -- GPU
    table.insert(FETCH_LINES, line(span("GPU: ", "pastel1"), span(FETCH.gpu.name, "pastel2"),
            span(FETCH.cpu.name .. " (" .. FETCH.gpu.cores .. " cores)", "pastel2")))
    table.insert(FETCH_LINES, line(span("GPU Freq: ", "pastel3"), span(FETCH.gpu.freq .. "GHz", "pastel4")))
    table.insert(FETCH_LINES, line(span("GPU Usage: ", "pastel5"), span(FETCH.gpu.usage .. "%", "pastel6")))
    table.insert(FETCH_LINES, line(span("GPU Temp: ", "pastel5"), span(FETCH.gpu.temp .. "°C", "pastel6")))
    table.insert(FETCH_LINES, line(span("VRAM: ", "pastel7"),
            span(FETCH.vram.avail .. "/" .. FETCH.vram.total, "pastel8")))

    -- Loop: Disks
    if FETCH.disks then
        table.insert(FETCH_LINES, line(span("Disks: ", "pastel9"), span("", "pastel10")))
        for i, disk in ipairs(FETCH.disks) do
            local removable = disk.removable and " (removable)" or ""
            local kind = disk.kind and ("[" .. disk.kind .. "] ") or ""
            local fmt = disk.format and ("<" .. disk.format .. "> ") or ""
            table.insert(FETCH_LINES,
                    line(
                            span("  " .. (disk.name or "disk") .. ": ", "pastel1"),
                            span(kind .. fmt .. disk.avail .. "/" .. disk.total .. removable, "pastel2")
                    )
            )
        end
    end

    -- Loop: Media players
    if FETCH.media then
        table.insert(FETCH_LINES, line(span("Media Players: ", "pastel3"), span("", "pastel4")))
        for i, m in ipairs(FETCH.media) do
            local status = m.paused and " (paused)" or " (playing)"
            local elapsed = string.format("%ds / %ds", m.elapsed or 0, m.length or 0)

            table.insert(FETCH_LINES,
                    line(span("  " .. (m.player or "unknown"), "pastel5"), span(status, "pastel6"))
            )

            if m.song and m.song ~= "" then
                table.insert(FETCH_LINES,
                        line(span("    Song: ", "pastel7"), span(m.song, "pastel8"))
                )
            end

            if m.artist and m.artist ~= "" then
                table.insert(FETCH_LINES,
                        line(span("    Artist: ", "pastel9"), span(m.artist, "pastel10"))
                )
            end

            if m.album and m.album ~= "" then
                table.insert(FETCH_LINES,
                        line(span("    Album: ", "pastel1"), span(m.album, "pastel2"))
                )
            end

            if m.art and m.art ~= "" and m.art ~= DEFAULT then
                table.insert(FETCH_LINES,
                        line(span("    Art URL: ", "pastel3"), span(m.art, "pastel4"))
                )
            end

            table.insert(FETCH_LINES,
                    line(span("    Progress: ", "pastel5"), span(elapsed, "pastel6"))
            )

            table.insert(FETCH_LINES, line(span("", "pastel5"), span("", "pastel6"))) -- spacer line
        end
    end
end
