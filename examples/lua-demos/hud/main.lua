-- hud: speed, clock and position, drawn every frame.

local ok, gta5 = pcall(tessera.lib, "gta5-lib")
if not ok then
    tessera.log("hud: gta5-lib is not here (stand-in game?): " .. tostring(gta5))
    return
end

local function f(x) return x + 0.0 end

-- One line of text at (x, y): the same steps every frame.
local function text(x, y, s, scale)
    gta5.native("SET_TEXT_FONT", 0)
    gta5.native("SET_TEXT_SCALE", f(scale), f(scale))
    gta5.native("SET_TEXT_COLOUR", 255, 255, 255, 255)
    gta5.native("SET_TEXT_OUTLINE")
    gta5.native("BEGIN_TEXT_COMMAND_DISPLAY_TEXT", "STRING")
    gta5.native("ADD_TEXT_COMPONENT_SUBSTRING_PLAYER_NAME", s)
    gta5.native("END_TEXT_COMMAND_DISPLAY_TEXT", f(x), f(y), 0)
end

gta5.on_frame(function()
    local me = gta5.native("PLAYER_PED_ID")
    local car = gta5.native("GET_VEHICLE_PED_IS_IN", me, false)
    local kmh = gta5.native_float("GET_ENTITY_SPEED", car ~= 0 and car or me) * 3.6
    local hour = gta5.native("GET_CLOCK_HOURS")
    local minute = gta5.native("GET_CLOCK_MINUTES")
    local x, y = gta5.native_vector("GET_ENTITY_COORDS", me, true)

    -- A dark panel behind the text: centre x, centre y, width, height, colour, BOOL
    gta5.native("DRAW_RECT", f(0.095), f(0.085), f(0.17), f(0.15), 0, 0, 0, 150, false)

    text(0.02, 0.02, string.format("%d km/h", math.floor(kmh + 0.5)), 0.45)
    text(0.02, 0.06, string.format("%02d:%02d", hour, minute), 0.4)
    text(0.02, 0.10, string.format("X %.1f  Y %.1f", x, y), 0.35)
end)
