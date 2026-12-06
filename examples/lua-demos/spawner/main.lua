-- spawner: press E and the vehicle from the settings appears in front of you.
-- A model loads over several frames, so this is a small state machine, never a blocking loop:
--   idle -> loading (REQUEST_MODEL until HAS_MODEL_LOADED) -> spawn -> idle

local ok, gta5 = pcall(tessera.lib, "gta5-lib")
if not ok then
    tessera.log("spawner: gta5-lib is not here (stand-in game?): " .. tostring(gta5))
    return
end

local function f(x) return x + 0.0 end

local KEY_E = 51          -- INPUT_CONTEXT, in control group 0 (the player)
local GIVE_UP = 600       -- frames to wait for the model (about 10 s)

local state, model, frames = "idle", 0, 0

gta5.on_frame(function()
    if state == "idle" and gta5.native_bool("IS_CONTROL_JUST_PRESSED", 0, KEY_E) then
        local name = tessera.setting("vehicle")
        model = gta5.joaat(name)
        if not gta5.native_bool("IS_MODEL_IN_CDIMAGE", model) or not gta5.native_bool("IS_MODEL_A_VEHICLE", model) then
            tessera.log("spawner: no vehicle called " .. name)
            return
        end
        gta5.native("REQUEST_MODEL", model)
        state, frames = "loading", 0

    elseif state == "loading" then
        frames = frames + 1
        if gta5.native_bool("HAS_MODEL_LOADED", model) then
            local me = gta5.native("PLAYER_PED_ID")
            local x, y, z = gta5.native_vector("GET_OFFSET_FROM_ENTITY_IN_WORLD_COORDS", me, f(0), f(6), f(0))
            local heading = gta5.native_float("GET_ENTITY_HEADING", me)
            local car = gta5.native("CREATE_VEHICLE", model, x, y, z, heading, false, false, false)
            gta5.native("SET_VEHICLE_ON_GROUND_PROPERLY", car, f(5))
            gta5.native("SET_MODEL_AS_NO_LONGER_NEEDED", model)
            state = "idle"
        elseif frames > GIVE_UP then
            tessera.log("spawner: the model did not load in 10 s")
            gta5.native("SET_MODEL_AS_NO_LONGER_NEEDED", model)
            state = "idle"
        end
    end
end)
