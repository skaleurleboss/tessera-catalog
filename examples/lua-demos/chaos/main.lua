-- chaos: every 2 seconds, a random weather and a random hour. Story mode only.
--   tessera send chaos stop    -- puts the weather back and calms down
--
-- Timers (tessera.every) cannot call natives: they only set what to do next, and
-- on_frame does it. on_unload cannot call natives either (the mod is already stopping),
-- so putting the game back is a command, run at a frame.

local ok, gta5 = pcall(tessera.lib, "gta5-lib")
if not ok then
    tessera.log("chaos: gta5-lib is not here (stand-in game?): " .. tostring(gta5))
    return
end

local WEATHER = { "EXTRASUNNY", "CLOUDS", "RAIN", "THUNDER", "FOGGY", "SMOG", "XMAS", "BLIZZARD", "HALLOWEEN" }

local on, next_weather, next_hour, calm_down = true, nil, nil, false

tessera.every(2000, function()
    if on then
        next_weather = WEATHER[math.random(#WEATHER)]
        next_hour = math.random(0, 23)
    end
end)

tessera.serve(function(line)
    if line == "stop" then
        on, calm_down = false, true
        return "chaos off"
    elseif line == "start" then
        on = true
        return "chaos on"
    end
    return "commands: stop, start"
end)

gta5.on_frame(function()
    if calm_down then
        gta5.native("CLEAR_OVERRIDE_WEATHER")
        gta5.native("CLEAR_WEATHER_TYPE_PERSIST")
        gta5.native("SET_WEATHER_TYPE_NOW", "EXTRASUNNY")
        calm_down, next_weather, next_hour = false, nil, nil
    end
    if next_weather then
        gta5.native("SET_WEATHER_TYPE_NOW_PERSIST", next_weather)
        gta5.native("SET_CLOCK_TIME", next_hour, 0, 0)
        next_weather, next_hour = nil, nil
    end
end)
