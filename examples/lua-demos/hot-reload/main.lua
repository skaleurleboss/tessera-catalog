-- hot-reload: a banner across the top of the screen.
-- Run `tessera dev`, change a value below, save: the game updates without a restart.

local TEXT   = "Mod any Windows game. Live."   -- <- try another text
local COLOR  = { 20, 120, 255, 220 }            -- <- red, green, blue, opacity (0-255)
local HEIGHT = 0.09                             -- <- banner height (0.0 to 1.0 of the screen)

-- Natives tell floats from integers: `+ 0.0` makes 1 into 1.0, so any number works here.
local function f(x) return x + 0.0 end

local ok, gta5 = pcall(tessera.lib, "gta5-lib")
if not ok then
    tessera.log("hot-reload: gta5-lib is not here (stand-in game?): " .. tostring(gta5))
    return
end

gta5.on_frame(function()
    -- The banner: centre x, centre y, width, height, colour, and a BOOL
    gta5.native("DRAW_RECT", f(0.5), f(HEIGHT / 2), f(1.0), f(HEIGHT),
        COLOR[1], COLOR[2], COLOR[3], COLOR[4], false)

    -- The text, drawn again every frame
    gta5.native("SET_TEXT_FONT", 0)
    gta5.native("SET_TEXT_SCALE", f(0.55), f(0.55))
    gta5.native("SET_TEXT_COLOUR", 255, 255, 255, 255)
    gta5.native("SET_TEXT_CENTRE", true)
    gta5.native("SET_TEXT_OUTLINE")
    gta5.native("BEGIN_TEXT_COMMAND_DISPLAY_TEXT", "STRING")
    gta5.native("ADD_TEXT_COMPONENT_SUBSTRING_PLAYER_NAME", TEXT)
    gta5.native("END_TEXT_COMMAND_DISPLAY_TEXT", f(0.5), f(HEIGHT / 2 - 0.022), 0)
end)

tessera.log("hot-reload: " .. TEXT)
