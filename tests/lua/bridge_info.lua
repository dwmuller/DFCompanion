-- Regression fixture for the lifecycle report in rpc.dfcompanion's bridge_info().
--
-- DFHack exposes dfhack.onStateChange as a proxy object: userdata with
-- metamethods, not a table. An earlier implementation only read the
-- registration when type(dfhack.onStateChange) == 'table', which can never be
-- true against the live game, so a correctly loaded bridge always reported
-- lifecycle_registered = false and every live bridge was judged incompatible.
-- The registries below are real userdata (via debug.setmetatable), the same
-- shape DFHack uses, so that guard cannot come back without failing here.
--
-- Run with dfhack-run (see BUILDING.md): the fixture loads the real facade with
-- faked game modules.
local root = assert(...)
local directory = root .. '\\lua\\scripts_modinstalled\\internal\\dfcompanion\\'
local facade_path = directory .. 'rpc.dfcompanion.lua'
local json = require('json')

-- Stands in for a game module: any member resolves to a callable.
local function stub_module()
    return setmetatable({}, {__index = function() return function() end end})
end

-- Loads the real facade with a fake dfhack and returns its environment, whose
-- globals are the facade's exported functions.
local function load_facade(dfhack)
    local env = {
        dfhack = dfhack,
        reqscript = function() return stub_module() end,
        require = function(name)
            if name == 'json' then return json end
            return stub_module()
        end,
    }
    assert(loadfile(facade_path, 't', setmetatable(env, {__index = _G})))()
    return env
end

local function report(dfhack)
    local text = load_facade(dfhack).bridge_info()
    assert(type(text) == 'string', 'bridge_info must return a JSON string')
    return json.decode(text)
end

-- A stand-in for dfhack.onStateChange: indexing and assignment go through
-- metamethods into a backing table, exactly as the live proxy behaves.
local function proxy_registry(backing)
    local handle = assert(io.tmpfile())
    debug.setmetatable(handle, {
        __index = backing,
        __newindex = function(_, key, value) backing[key] = value end,
    })
    assert(type(handle) ~= 'table', 'the proxy must not be a table')
    return handle
end

-- A proxy that rejects every key, so the lookup itself raises.
local function rejecting_registry()
    local handle = assert(io.tmpfile())
    debug.setmetatable(handle, {__index = function() error('proxy rejected the key') end})
    return handle
end

-- Baseline shape of the report.
local baseline = report({onStateChange = proxy_registry({})})
assert(baseline.protocol_version == 2, 'unexpected protocol version')
assert(baseline.lifecycle_registered == false, 'an unregistered bridge must report false')
assert(type(baseline.mod_version) == 'string' and baseline.mod_version ~= '',
    'mod_version must be a non-empty string')
assert(type(baseline.module_path) == 'string'
        and baseline.module_path:sub(-#('rpc.dfcompanion.lua')) == 'rpc.dfcompanion.lua',
    'module_path must name the loaded facade')

-- The plugin registers its callback by assigning through the proxy. The report
-- must see it; this is the case the type() == 'table' guard got wrong.
local proxy = proxy_registry({})
local registered = {onStateChange = proxy}
proxy.dfcompanion_lifecycle = function() end
assert(report(registered).lifecycle_registered == true,
    'a callback registered through the proxy must report true')

-- A proxy that raises on lookup is reported as unregistered rather than
-- failing the probe.
assert(report({onStateChange = rejecting_registry()}).lifecycle_registered == false,
    'a rejecting proxy must report false, not raise')

-- A plain-table registry keeps working, so existing fakes and any DFHack build
-- that exposes a real table stay supported.
local table_registry = {}
local via_table = {onStateChange = table_registry}
assert(report(via_table).lifecycle_registered == false)
table_registry.dfcompanion_lifecycle = function() end
assert(report(via_table).lifecycle_registered == true,
    'a callback registered through a table must report true')

-- No registry at all is reported as unregistered rather than raising.
assert(report({}).lifecycle_registered == false, 'a missing registry must report false')

print('Bridge info tests passed.')
