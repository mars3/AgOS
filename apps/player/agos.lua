-- Панель проигрывателя в стиле AgOS. Цвета берутся из style/agos.css, чисел цвета здесь нет.
local mp = require "mp"
local assdraw = require "mp.assdraw"

local color = {}
for line in io.lines("/usr/share/agos/style/agos.css") do
    local name, r, g, b = line:match("%-%-agos%-([%a-]+):%s*#(%x%x)(%x%x)(%x%x);")
    if name then color[name] = "&H" .. b .. g .. r .. "&" end
end

local BAR, BUTTON, ICON, PAD = 72, 44, 20, 16
local HIDE_AFTER = 2.5
local overlay = mp.create_osd_overlay("ass-events")
local prop = {}
local areas = {}
local shown_until, dragging, failed = 0, nil, false
local W, H, S = 0, 0, 1
local render

local function clock(t)
    t = math.max(0, math.floor(t or 0))
    if t >= 3600 then return ("%d:%02d:%02d"):format(t / 3600, t / 60 % 60, t % 60) end
    return ("%d:%02d"):format(t / 60, t % 60)
end

-- Имя файла не должно стать командой разметки.
local function plain(s)
    return (s or ""):gsub("\\", "\\\239\187\191"):gsub("{", "\\{"):gsub("\n", " ")
end

local function box(ass, x0, y0, x1, y1, fill, r)
    ass:new_event()
    ass:append(("{\\pos(0,0)\\an7\\bord0\\shad0\\1c%s}"):format(fill))
    ass:draw_start()
    if r and x1 - x0 > 2 * r then ass:round_rect_cw(x0, y0, x1, y1, r) else ass:rect_cw(x0, y0, x1, y1) end
    ass:draw_stop()
end

local function label(ass, x, y, align, size, fill, text, weight, clip)
    ass:new_event()
    ass:append(("{\\pos(%f,%f)\\an%d\\bord0\\shad0\\q2\\fnInter\\fs%f\\b%d\\1c%s%s}%s"):format(
        x, y, align, size * 1.21, weight or 400, fill, clip or "", text))
end

-- Значки на сетке 24, как в style/icons, но залитые: так они читаются поверх видео.
local ICONS = {
    play = "m 7 4 l 20 12 l 7 20",
    pause = "m 6 4 l 10 4 l 10 20 l 6 20 m 14 4 l 18 4 l 18 20 l 14 20",
    prev = "m 19 5 l 8 12 l 19 19 m 5 5 l 7 5 l 7 19 l 5 19",
    next = "m 5 5 l 16 12 l 5 19 m 17 5 l 19 5 l 19 19 l 17 19",
    sound = "m 3 9 l 7 9 l 12 4 l 12 20 l 7 15 l 3 15 m 15 8 l 17 8 l 17 16 l 15 16 m 19 5 l 21 5 l 21 19 l 19 19",
    mute = "m 3 9 l 7 9 l 12 4 l 12 20 l 7 15 l 3 15",
    full = "m 4 4 l 10 4 l 10 6 l 6 6 l 6 10 l 4 10 m 14 4 l 20 4 l 20 10 l 18 10 l 18 6 l 14 6 "
        .. "m 4 14 l 6 14 l 6 18 l 10 18 l 10 20 l 4 20 m 18 14 l 20 14 l 20 20 l 14 20 l 14 18 l 18 18",
}
local function icon(ass, name, cx, cy, fill)
    ass:new_event()
    ass:append(("{\\pos(%f,%f)\\an7\\bord0\\shad0\\1c%s\\fscx%f\\fscy%f\\p1}%s{\\p0}"):format(
        cx - ICON / 2, cy - ICON / 2, fill, ICON / 24 * 100, ICON / 24 * 100, ICONS[name]))
end

local function mouse()
    local x, y = mp.get_mouse_pos()
    return x / S, y / S
end

local function inside(a, x, y)
    return a and x >= a[1] and x <= a[3] and y >= a[2] and y <= a[4]
end

local function button(ass, name, x, action)
    local cy = H - BAR / 2
    local a = { x, cy - BUTTON / 2, x + BUTTON, cy + BUTTON / 2, action }
    local mx, my = mouse()
    if inside(a, mx, my) and prop["mouse-pos"] and prop["mouse-pos"].hover then
        box(ass, a[1], a[2], a[3], a[4], color["surface-hover"], BUTTON / 2)
    end
    icon(ass, name, x + BUTTON / 2, cy, color.text)
    areas[#areas + 1] = a
    return a[3]
end

local function word(ass, text, x, action)
    local wide = 100
    local a = { x - wide, H - BAR / 2 - BUTTON / 2, x, H - BAR / 2 + BUTTON / 2, action }
    label(ass, x - wide / 2, H - BAR / 2, 5, 14, color.muted, text, 500)
    areas[#areas + 1] = a
    return a[1]
end

local function count(kind)
    local n = 0
    for _, t in ipairs(prop["track-list"] or {}) do
        if t.type == kind then n = n + 1 end
    end
    return n
end

local function has_picture()
    for _, t in ipairs(prop["track-list"] or {}) do
        if t.type == "video" and t.selected then return true, t.albumart end
    end
    return false
end

local function always_shown()
    local picture, cover = has_picture()
    return prop.pause or prop["idle-active"] or not picture or cover or dragging
end

local function track_line(ass, x0, x1, part)
    local cy = H - BAR / 2
    box(ass, x0, cy - 2, x1, cy + 2, color["surface-selected"], 2)
    local at = x0 + (x1 - x0) * math.min(1, math.max(0, part or 0))
    if at > x0 then box(ass, x0, cy - 2, at, cy + 2, color.accent, 2) end
    box(ass, at - 7, cy - 7, at + 7, cy + 7, color.accent, 6.9)
end

function render()
    local w, h = mp.get_osd_size()
    if not w or w == 0 then return end
    S = prop["display-hidpi-scale"] or 1
    W, H = w / S, h / S
    areas = {}
    local ass = assdraw.ass_new()
    local picture = has_picture()

    if failed then
        label(ass, W / 2, (H - BAR) / 2 - 16, 5, 26, color.text, "Не получилось открыть", 600)
        label(ass, W / 2, (H - BAR) / 2 + 20, 5, 16, color.muted, plain(failed))
    elseif not picture and not prop["idle-active"] then
        label(ass, W / 2, (H - BAR) / 2 - 16, 5, 26, color.text, plain(prop["media-title"]), 600)
        label(ass, W / 2, (H - BAR) / 2 + 20, 5, 16, color.muted, plain(prop["metadata/by-key/Artist"]))
    end

    local visible = always_shown() or mp.get_time() < shown_until
    if visible and not failed then
        box(ass, 0, H - BAR, W, H, color.bar)
        box(ass, 0, H - BAR, W, H - BAR + 1, color.line)
        local x = PAD
        local many = (prop["playlist-count"] or 0) > 1
        if many then x = button(ass, "prev", x, function() mp.command("playlist-prev") end) end
        x = button(ass, prop.pause and "play" or "pause", x, function()
            if prop["eof-reached"] then mp.command("seek 0 absolute") end
            mp.command("cycle pause")
        end)
        if many then x = button(ass, "next", x, function() mp.command("playlist-next") end) end

        local r = W - PAD - BUTTON
        button(ass, "full", r, function() mp.command("cycle fullscreen") end)
        local v1 = r - PAD
        local v0 = v1 - 100
        local loud = prop.mute and 0 or (prop.volume or 0) / 100
        track_line(ass, v0, v1, loud)
        areas[#areas + 1] = { v0 - 8, H - BAR, v1 + 8, H, nil, function(px)
            mp.set_property_bool("mute", false)
            mp.set_property_number("volume", math.min(100, math.max(0, (px - v0) / (v1 - v0) * 100)))
        end }
        r = v0 - 8 - BUTTON
        button(ass, loud == 0 and "mute" or "sound", r, function() mp.command("cycle mute") end)
        if count("sub") > 0 then r = word(ass, prop.sid and "Субтитры" or "Без субтитров", r, function() mp.command("cycle sid") end) end
        if count("audio") > 1 then r = word(ass, "Дорожка " .. tostring(prop.aid or 0), r, function() mp.command("cycle audio") end) end

        local dur, pos = prop.duration, prop["time-pos"] or 0
        local at = clock(pos)
        label(ass, x + PAD, H - BAR / 2, 4, 14, color.text, at)
        local t0 = x + PAD + (#at > 5 and 66 or 48)
        if dur and dur > 0 then
            label(ass, r - PAD / 2, H - BAR / 2, 6, 14, color.muted, clock(dur))
            local t1 = r - PAD / 2 - (dur >= 3600 and 66 or 48)
            if t1 - t0 > 60 then
                track_line(ass, t0, t1, pos / dur)
                areas[#areas + 1] = { t0 - 8, H - BAR, t1 + 8, H, nil, function(px)
                    mp.commandv("seek", math.min(1, math.max(0, (px - t0) / (t1 - t0))) * 100, "absolute-percent+exact")
                end }
            end
        end
        -- Имя видео видно вместе с панелью.
        if picture then
            box(ass, 0, 0, W, 44, color.bar)
            label(ass, PAD, 22, 4, 16, color.text, plain(prop["media-title"]), 600)
        end
    end
    overlay.res_x, overlay.res_y = W, H
    overlay.data = ass.text
    overlay:update()
    mp.set_property("cursor-autohide", visible and "no" or "always")
end

local pending = false
local function redraw()
    if pending then return end
    pending = true
    mp.add_timeout(0.03, function() pending = false; render() end)
end

for _, name in ipairs { "pause", "duration", "volume", "mute", "track-list", "media-title", "metadata/by-key/Artist",
    "playlist-count", "idle-active", "eof-reached", "display-hidpi-scale", "osd-dimensions", "sid", "aid" } do
    mp.observe_property(name, "native", function(_, v) prop[name] = v; redraw() end)
end
-- Время рисуем раз в секунду, а не на каждый кадр: ноутбук работает от батареи.
local last
mp.observe_property("time-pos", "native", function(_, v)
    prop["time-pos"] = v
    local now = v and math.floor(v)
    if now ~= last then last = now; redraw() end
end)

local hide = mp.add_timeout(HIDE_AFTER + 0.05, function() redraw() end)
mp.observe_property("mouse-pos", "native", function(_, v)
    prop["mouse-pos"] = v
    if not v or not v.hover then return end
    shown_until = mp.get_time() + HIDE_AFTER
    hide:kill(); hide:resume()
    if dragging then dragging((mouse())) end
    redraw()
end)

mp.add_forced_key_binding("MBTN_LEFT", "agos-click", function(e)
    if e.event == "up" then dragging = nil; redraw(); return end
    if e.event ~= "down" then return end
    local x, y = mouse()
    for _, a in ipairs(areas) do
        if inside(a, x, y) then
            if a[5] then a[5]() else dragging = a[6]; a[6](x) end
            return
        end
    end
    if #areas == 0 or y < H - BAR then mp.command("cycle pause") end
end, { complex = true })
mp.add_forced_key_binding("MBTN_LEFT_DBL", "agos-double", function()
    local _, y = mouse()
    if y < H - BAR then mp.command("cycle fullscreen") end
end)

local opening, asked = "", nil
mp.register_event("start-file", function()
    failed = false
    opening = (mp.get_property("path") or ""):match("[^/]*$")
    asked = asked or opening
    redraw()
end)
mp.register_event("end-file", function(e)
    -- Не открылся файл, который выбрал человек: говорим об этом, а не включаем следующий.
    if e.reason == "error" and opening == asked then
        mp.command("stop keep-playlist")
        failed = opening
        redraw()
    end
end)
