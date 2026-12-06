-- console: drive the game from a terminal.
--   tessera send console weather snow
--   tessera send console time 0
--   tessera send console heal
--
-- tessera.serve answers on a thread of its own, where natives cannot be called.
-- So it only queues the command; on_frame runs it at the next frame.

local ok, gta5 = pcall(tessera.lib, "gta5-lib")
if not ok then
    tessera.log("console: gta5-lib is not here (stand-in game?): " .. tostring(gta5))
    return
end

local WEATHER = {
    sun = "EXTRASUNNY", clear = "CLEAR", clouds = "CLOUDS", rain = "RAIN", thunder = "THUNDER",
    fog = "FOGGY", smog = "SMOG", snow = "XMAS", blizzard = "BLIZZARD", halloween = "HALLOWEEN",
}

local queue = {}

tessera.serve(function(line)
    local word, arg = line:lower():match("^%s*(%S+)%s*(%S*)")
    if word == "weather" and WEATHER[arg] then
        table.insert(queue, { "weather", WEATHER[arg] })
        return "weather: " .. arg
    elseif word == "time" and tonumber(arg) then
        local hour = math.floor(tonumber(arg)) % 24
        table.insert(queue, { "time", hour })
        return "time: " .. hour .. ":00"
    elseif word == "heal" then
        table.insert(queue, { "heal" })
        return "healed"
    end
    return "commands: weather <sun|clear|clouds|rain|thunder|fog|smog|snow|blizzard|halloween>, time <hour>, heal"
end)

gta5.on_frame(function()
    while #queue > 0 do
        local c = table.remove(queue, 1)
        if c[1] == "weather" then
            gta5.native("CLEAR_WEATHER_TYPE_PERSIST")
            gta5.native("SET_WEATHER_TYPE_NOW_PERSIST", c[2])
        elseif c[1] == "time" then
            gta5.native("SET_CLOCK_TIME", c[2], 0, 0)
        elseif c[1] == "heal" then
            local me = gta5.native("PLAYER_PED_ID")
            gta5.native("SET_ENTITY_HEALTH", me, gta5.native("GET_ENTITY_MAX_HEALTH", me), 0, 0)
        end
    end
end)
