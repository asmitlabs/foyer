-- Foyer's player controls for the HDR player (mpv drawing with Direct3D 11 inside Foyer's window).
-- Foyer's own egui controls cannot paint over that video, so this script draws the same bars with mpv's OSD.
-- Foyer passes what only it knows through user-data/foyer/* properties and listens for script-message foyer-*.

local mp = require 'mp'

local AMBER, PAPER, MUTED, DIM, INK, RAISED = '3BA9F2', 'EAF1F4', 'B5ACA9', '7A6F6B', '1D1715', '342A26'
local FONT = 'Space Grotesk'
local HIDE_AFTER = 3

local ov = mp.create_osd_overlay('ass-events')
local hits = {}
local last_active = mp.get_time()
local mouse = { x = -1, y = -1, inside = false }
local drag = nil      -- 'seek' or 'volume' while the left button is held on that control
local drag_frac = 0
local drag_hit = nil
local info_open = false
local last_data = ''
local up_next_at = nil -- when the next episode starts by itself (countdown at the end of an episode)
local UP_NEXT = 5

local function ud(key)
    return mp.get_property('user-data/foyer/' .. key, '') or ''
end

local function esc(s)
    s = tostring(s or '')
    s = s:gsub('\\', '\\\239\187\160'):gsub('{', '\\{'):gsub('}', '\\}'):gsub('\n', '\\N')
    return s
end

local function fmt_time(t)
    if not t or t < 0 then t = 0 end
    t = math.floor(t)
    local h, m, s = math.floor(t / 3600), math.floor(t / 60) % 60, t % 60
    if h > 0 then return string.format('%d:%02d:%02d', h, m, s) end
    return string.format('%d:%02d', m, s)
end

local function shorten(s, n)
    if #s <= n then return s end
    return s:sub(1, n - 3) .. '...'
end

-- Rough width of a line of text: libass gives no metrics to scripts, and Space Grotesk averages about 0.56 em.
local function text_w(s, size)
    return #s * size * 0.56
end

local out = {}

local function rect(x1, y1, x2, y2, color, alpha)
    out[#out + 1] = string.format('{\\an7\\pos(0,0)\\bord0\\shad0\\1c&H%s&\\1a&H%s&\\p1}m %d %d l %d %d %d %d %d %d{\\p0}',
        color, alpha or '00', x1, y1, x2, y1, x2, y2, x1, y2)
end

local function text(x, y, an, size, color, s, bold)
    out[#out + 1] = string.format('{\\an%d\\pos(%d,%d)\\fn%s\\fs%d\\b%d\\bord0\\shad0\\1c&H%s&\\1a&H00&}%s',
        an, x, y, FONT, size, bold and 1 or 0, color, esc(s))
end

local function hit(x1, y1, x2, y2, fn)
    hits[#hits + 1] = { x1 = x1, y1 = y1, x2 = x2, y2 = y2, fn = fn }
end

local function over(x1, y1, x2, y2)
    return mouse.inside and mouse.x >= x1 and mouse.x <= x2 and mouse.y >= y1 and mouse.y <= y2
end

-- A button: amber when primary, grey otherwise, dimmed and inert when disabled. Returns its right edge.
local function button(x, y, h, label, s, fn, primary, enabled)
    if enabled == nil then enabled = true end
    local size = math.floor(14 * s)
    local w = math.floor(text_w(label, size) + 22 * s)
    if primary then w = math.max(w, math.floor(72 * s)) end
    local hover = enabled and over(x, y, x + w, y + h)
    local fill = primary and AMBER or (hover and '443732' or RAISED)
    rect(x, y, x + w, y + h, fill, enabled and '00' or '80')
    text(x + w / 2, y + h / 2, 5, size, primary and INK or (enabled and PAPER or DIM), label, primary)
    if enabled then hit(x, y, x + w, y + h, fn) end
    return x + w
end

local function msg(name, ...)
    mp.commandv('script-message', name, ...)
end

local function controls_visible(top_h, bottom_y)
    if mp.get_property_bool('pause', false) or mp.get_property_bool('idle-active', false) or drag then return true end
    if ud('find') ~= '' or up_next_at then return true end
    if not mp.get_property_bool('vo-configured', false) then return true end
    if mouse.inside and (mouse.y <= top_h or mouse.y >= bottom_y) then return true end
    return mp.get_time() - last_active < HIDE_AFTER
end

local function render()
    local W, H = mp.get_osd_size()
    if not W or W <= 0 or H <= 0 then return end
    local s = mp.get_property_number('display-hidpi-scale', 1) or 1
    out, hits = {}, {}
    local top_h, bottom_h = math.floor(56 * s), math.floor(104 * s)
    local bottom_y = H - bottom_h
    local pad = math.floor(16 * s)

    if not mp.get_property_bool('vo-configured', false) and not mp.get_property_bool('idle-active', false) then
        text(W / 2, H / 2, 5, math.floor(20 * s), PAPER, 'Opening...')
    elseif mp.get_property_bool('paused-for-cache', false) then
        text(W / 2, H / 2, 5, math.floor(20 * s), PAPER, 'Buffering...')
    end

    local visible = controls_visible(top_h, bottom_y)
    if visible then
        -- Top bar: Back, title, HDR badge; Info on the right.
        rect(0, 0, W, top_h, '000000', '55')
        local bh = math.floor(30 * s)
        local by = math.floor((top_h - bh) / 2)
        local x = button(pad, by, bh, 'Back', s, function() mp.command('quit') end)
        local title = mp.get_property('media-title', '') or ''
        local tsize = math.floor(16 * s)
        local title_max = math.max(10, math.floor((W - x - 260 * s) / (tsize * 0.56)))
        title = shorten(title, title_max)
        text(x + 12 * s, top_h / 2, 4, tsize, PAPER, title, true)
        local badge = ud('badge')
        if badge ~= '' then
            local bx = x + 12 * s + text_w(title, tsize) + 12 * s
            local bsize = math.floor(12 * s)
            local bw = text_w(badge, bsize) + 16 * s
            rect(bx, top_h / 2 - 11 * s, bx + bw, top_h / 2 + 11 * s, AMBER)
            text(bx + bw / 2, top_h / 2, 5, bsize, INK, badge, true)
        end
        if ud('info') ~= '' then
            local iw = math.floor(text_w('Info', 14 * s) + 22 * s)
            button(W - pad - iw, by, bh, 'Info', s, function() info_open = not info_open end)
        end

        -- Bottom bar: seek bar, then the buttons.
        rect(0, bottom_y, W, H, '000000', '55')
        local pos = mp.get_property_number('time-pos', 0) or 0
        local dur = mp.get_property_number('duration', 0) or 0
        local shown = (drag == 'seek' and dur > 0) and drag_frac * dur or pos
        local row1 = bottom_y + math.floor(22 * s)
        local tsz = math.floor(14 * s)
        text(pad, row1, 4, tsz, PAPER, fmt_time(shown))
        local bx1, bx2 = pad + math.floor(70 * s), W - pad - math.floor(70 * s)
        text(W - pad, row1, 6, tsz, PAPER, fmt_time(dur))
        local frac = dur > 0 and math.max(0, math.min(1, shown / dur)) or 0
        local t2 = math.max(1, math.floor(2 * s))
        rect(bx1, row1 - t2, bx2, row1 + t2, 'FFFFFF', 'CD')
        rect(bx1, row1 - t2, bx1 + (bx2 - bx1) * frac, row1 + t2, AMBER)
        local knob = (over(bx1, row1 - 10 * s, bx2, row1 + 10 * s) or drag == 'seek') and 7 or 5
        local kx = bx1 + (bx2 - bx1) * frac
        rect(kx - knob * s, row1 - knob * s, kx + knob * s, row1 + knob * s, AMBER)
        hits[#hits + 1] = { x1 = bx1, y1 = row1 - 10 * s, x2 = bx2, y2 = row1 + 10 * s, drag = 'seek', from = bx1, to = bx2 }

        local row2 = bottom_y + math.floor(54 * s)
        local h2 = math.floor(30 * s)
        local gap = math.floor(6 * s)
        local paused = mp.get_property_bool('pause', false)
        local ppos = mp.get_property_number('playlist-pos', 0) or 0
        local pcount = mp.get_property_number('playlist-count', 1) or 1
        x = button(pad, row2, h2, paused and 'Play' or 'Pause', s, function() mp.command('cycle pause') end, true) + gap
        x = button(x, row2, h2, '|< Prev', s, function() mp.command('playlist-prev') end, false, ppos > 0) + gap
        x = button(x, row2, h2, 'Next >|', s, function() mp.command('playlist-next') end, false, ppos + 1 < pcount) + gap
        x = button(x, row2, h2, '-5s', s, function() mp.command('seek -5') end) + gap
        x = button(x, row2, h2, '+5s', s, function() mp.command('seek 5') end) + gap
        local muted = mp.get_property_bool('mute', false)
        x = button(x, row2, h2, muted and 'Unmute' or 'Mute', s, function() mp.command('cycle mute') end) + gap

        -- Volume slider, 0 to 130 like the built-in player.
        local vol = mp.get_property_number('volume', 100) or 100
        local vw = math.floor(100 * s)
        local vy = row2 + h2 / 2
        rect(x, vy - t2, x + vw, vy + t2, 'FFFFFF', 'CD')
        rect(x, vy - t2, x + vw * math.min(1, vol / 130), vy + t2, AMBER)
        hits[#hits + 1] = { x1 = x, y1 = row2, x2 = x + vw, y2 = row2 + h2, drag = 'volume', from = x, to = x + vw }
        x = x + vw + gap
        text(x, vy, 4, tsz, MUTED, string.format('%d%%', math.floor(vol + 0.5)))
        x = x + math.floor(46 * s)

        local audio = ud('audio')
        if audio == '' then audio = 'Off' end
        text(x, vy, 4, tsz, MUTED, 'Audio')
        x = x + text_w('Audio', tsz) + gap
        x = button(x, row2, h2, shorten(audio, 22), s, function() mp.command('cycle audio'); msg('foyer-picked') end) + gap * 2
        local sub = ud('sub')
        if sub == '' then sub = 'Off' end
        text(x, vy, 4, tsz, MUTED, 'Subtitles')
        x = x + text_w('Subtitles', tsz) + gap
        x = button(x, row2, h2, shorten(sub, 22), s, function() mp.command('cycle sub'); msg('foyer-picked') end) + gap
        if ud('can-find') == 'yes' then
            x = button(x, row2, h2, 'Find', s, function() msg('foyer-find') end) + gap
        end
        x = x + gap
        x = button(x, row2, h2, 'A-', s, function() mp.command('add sub-scale -0.1') end) + gap
        local scale = mp.get_property_number('sub-scale', 1) or 1
        text(x, vy, 4, tsz, MUTED, string.format('%d%%', math.floor(scale * 100 + 0.5)))
        x = x + math.floor(44 * s)
        button(x, row2, h2, 'A+', s, function() mp.command('add sub-scale 0.1') end)

        local fl = ud('fullscreen') == 'yes' and 'Exit full screen' or 'Full screen'
        local fw = math.floor(text_w(fl, 14 * s) + 22 * s)
        button(W - pad - fw, row2, h2, fl, s, function() msg('foyer-fullscreen') end)
    end

    -- Next episode countdown.
    if up_next_at then
        local left = math.ceil(up_next_at - mp.get_time())
        if left <= 0 then
            up_next_at = nil
            mp.command('playlist-next')
        else
            local nw, nh = math.floor(320 * s), math.floor(84 * s)
            local nx, ny = W - pad - nw, bottom_y - math.floor(8 * s) - nh
            rect(nx, ny, nx + nw, ny + nh, INK, '0C')
            hit(nx, ny, nx + nw, ny + nh, function() end)
            text(nx + 14 * s, ny + 20 * s, 4, math.floor(15 * s), PAPER, 'Next episode in ' .. left, true)
            local bx = button(nx + 14 * s, ny + 40 * s, math.floor(30 * s), 'Play now', s, function() up_next_at = nil; mp.command('playlist-next') end, true)
            button(bx + 8 * s, ny + 40 * s, math.floor(30 * s), 'Cancel', s, function() up_next_at = nil end)
        end
    end

    -- Find subtitles: Foyer searches and sends "busy or not", a note, then one line per result.
    local find = ud('find')
    if find ~= '' then
        local lines = {}
        for line in (find .. '\n'):gmatch('([^\n]*)\n') do lines[#lines + 1] = line end
        local busy, note = lines[1] == 'busy', lines[2] or ''
        local rows = {}
        for i = 3, math.min(#lines, 14) do
            if lines[i] ~= '' then rows[#rows + 1] = lines[i] end
        end
        local lh = math.floor(26 * s)
        local fw = math.min(math.floor(640 * s), W - 2 * pad)
        local fh = math.floor(70 * s) + #rows * lh
        local fx, fy = pad, bottom_y - math.floor(8 * s) - fh
        rect(fx, fy, fx + fw, fy + fh, INK, '0C')
        hit(fx, fy, fx + fw, fy + fh, function() end)
        text(fx + 14 * s, fy + 20 * s, 4, math.floor(15 * s), AMBER, busy and 'Find subtitles - searching...' or 'Find subtitles', true)
        local cw = math.floor(text_w('Close', 14 * s) + 22 * s)
        button(fx + fw - cw - 10 * s, fy + 6 * s, math.floor(28 * s), 'Close', s, function() msg('foyer-find-close') end)
        if note ~= '' then text(fx + 14 * s, fy + 46 * s, 4, math.floor(12 * s), MUTED, shorten(note, 100)) end
        for i, r in ipairs(rows) do
            local ry = fy + math.floor(60 * s) + (i - 1) * lh
            local hover = over(fx, ry, fx + fw, ry + lh)
            if hover and not busy then rect(fx + 4 * s, ry, fx + fw - 4 * s, ry + lh, RAISED, '00') end
            text(fx + 14 * s, ry + lh / 2, 4, math.floor(13 * s), busy and DIM or PAPER, shorten(r, 90))
            if not busy then
                local n = i - 1
                hit(fx, ry, fx + fw, ry + lh, function() msg('foyer-find-pick', tostring(n)) end)
            end
        end
    end

    if info_open and ud('info') ~= '' then
        local lines = {}
        for line in (ud('info') .. '\n'):gmatch('([^\n]*)\n') do
            if line ~= '' then lines[#lines + 1] = line end
        end
        local isz = math.floor(13 * s)
        local lh = math.floor(20 * s)
        local iw = math.floor(380 * s)
        local ih = (#lines + 1) * lh + math.floor(24 * s)
        local ix, iy = W - pad - iw, top_h + math.floor(8 * s)
        rect(ix, iy, ix + iw, iy + ih, INK, '18')
        text(ix + 14 * s, iy + 12 * s + lh / 2, 4, math.floor(15 * s), AMBER, 'Info', true)
        for i, line in ipairs(lines) do
            local k, v = line:match('^([^:]+):%s*(.*)$')
            local ly = iy + 12 * s + lh * i + lh / 2
            if k then
                text(ix + 14 * s, ly, 4, isz, MUTED, k)
                text(ix + 120 * s, ly, 4, isz, PAPER, shorten(v, 40))
            else
                text(ix + 14 * s, ly, 4, isz, PAPER, line)
            end
        end
        hit(ix, iy, ix + iw, iy + ih, function() info_open = false end)
    end

    local data = table.concat(out, '\n')
    if data ~= last_data or ov.res_x ~= W or ov.res_y ~= H then
        last_data = data
        ov.res_x, ov.res_y, ov.data = W, H, data
        ov:update()
    end
end

local function drag_to(h)
    local f = (mouse.x - h.from) / math.max(1, h.to - h.from)
    f = math.max(0, math.min(1, f))
    if h.drag == 'seek' then
        drag_frac = f
    else
        mp.set_property_number('volume', math.floor(f * 130 + 0.5))
    end
end

local function on_click(e)
    last_active = mp.get_time()
    if e.event == 'down' then
        for i = #hits, 1, -1 do
            local h = hits[i]
            if mouse.x >= h.x1 and mouse.x <= h.x2 and mouse.y >= h.y1 and mouse.y <= h.y2 then
                if h.drag then
                    drag = h.drag
                    drag_to(h)
                    drag_hit = h
                else
                    h.fn()
                end
                render()
                return
            end
        end
        -- A click on the picture itself pauses or plays, like the built-in player.
        mp.command('cycle pause')
    elseif e.event == 'up' then
        if drag == 'seek' then
            mp.commandv('seek', tostring(drag_frac * 100), 'absolute-percent')
        end
        drag, drag_hit = nil, nil
    end
    render()
end

mp.add_forced_key_binding('MBTN_LEFT', 'foyer-click', on_click, { complex = true })

mp.observe_property('mouse-pos', 'native', function(_, p)
    if not p then return end
    mouse.x, mouse.y, mouse.inside = p.x or -1, p.y or -1, p.hover ~= false
    last_active = mp.get_time()
    if drag and drag_hit then drag_to(drag_hit) end
    render()
end)

mp.observe_property('eof-reached', 'bool', function(_, v)
    local pos = mp.get_property_number('playlist-pos', 0) or 0
    local count = mp.get_property_number('playlist-count', 1) or 1
    if v and pos + 1 < count then
        up_next_at = mp.get_time() + UP_NEXT
    else
        up_next_at = nil
    end
    render()
end)

mp.register_script_message('foyer-info', function()
    info_open = not info_open
    render()
end)

for _, p in ipairs({ 'pause', 'volume', 'mute', 'sub-scale', 'media-title', 'osd-dimensions', 'vo-configured',
    'user-data/foyer/badge', 'user-data/foyer/info', 'user-data/foyer/audio', 'user-data/foyer/sub', 'user-data/foyer/fullscreen', 'user-data/foyer/find', 'user-data/foyer/can-find' }) do
    mp.observe_property(p, 'native', function() render() end)
end

-- Hides the bars after a few seconds without the mouse moving.
mp.add_periodic_timer(0.25, render)
