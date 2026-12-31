---
applyTo: "lua/**"
---

# Using dfhack-run

The project's `dfcompanion-dev` MCP server is configured in `opencode.json` for
OpenCode and in `.mcp.json` for other MCP clients, and is launched via
`tools/dfcompanion-mcp.ps1`. It provides the `dfhack_run` tool to run
dfhack-run commands through the MCP protocol. This enables you to execute Lua
fragments, reload scripts, and interact with the game without directly
modifying the running instance. `dfhack_run` takes a `command` string and an
optional `args` array; arguments are tokenized like PowerShell command lines
before being passed to `dfhack-run.exe`. Arguments are generally interpreted as
if typed directly into the DFHack console in the game. One exception is the
command `lua` (in the console the user must give it as `:lua`).

To execute a Lua fragment, pass the `lua` command with the fragment as one
argument, for example `command: 'lua "print(df.global.cur_year)"'` or
`command: 'lua', args: ['print(df.global.cur_year)']`. The fragment runs in the
game's Lua environment and has access to all global variables and functions
available there, including `df`, `dfhack`, and any installed modules.

`dfhack_run` requires a running game but can run commands at the main menu.
Commands that inspect fortress data or use fortress-scoped DFCompanion RPCs
require a loaded fortress. It does not start the game.


# Probing DFHack behavior

Before writing code that depends on a DFHack structure, probe the live data
first. Print the actual fields rather than guessing at names or index bases.

Probe templates:

```lua
-- Print a table's keys and values
local u = df.global.world.units.active[0]
for k, v in pairs(u) do print(k, v) end
```

```lua
-- df.global.world.jobs.list and df.global.world.projectiles.list are unusual
-- in that they're linked lists. Use utils.listpairs() to traverse:
for i, item in utils.listpairs(df.global.world.jobs.list) do
    print(i, item.id, item.job_type)
end
```

```lua
-- Inspect a specific job's requirements and attached items
local job = nil
local i_wanted = 2
for i, item in utils.listpairs(df.global.world.jobs.list) do
    if i == i_wanted then
        job = item
        break
    end
end
for i, element in ipairs(job.job_items.elements) do
    print('element', i, element.quantity)
end
for i, ref in ipairs(job.items) do
    print('ref', i, ref.job_item_idx)
end
```

Important: DFHack's vectors are 0-based because they originate from C++ code,
not 1-based as is more common in Lua. When matching a vector index against a
stored index field (such as `job_item_idx`), do not subtract one. Confirm the
base with a probe when in doubt.  

Important: df.global.world.jobs.list and df.global.world.projectiles.list are
linked lists, not standard Lua tables. Use `utils.listpairs()` to traverse them
rather than `ipairs()`. You also cannot index directly into
`df.global.world.jobs.list` or `df.global.world.projectiles.list` using square
brackets.

# Testing Lua fragments

To test a fragment in isolation without modifying the installed modules, run it
directly using `dfhack_run`'s `lua` argument. Use this to validate an
expression, a field name, or a small algorithm before wiring it into a module. 

Keep fragment tests read-only. Do not call functions that mutate game state
during a probe unless the user has explicitly asked for that behavior.

After a fragment works, move the logic into the module, install it, reload the
module, and re-run the same probe through the installed path to confirm the
packaged version behaves identically.

# Making updated Lua files available in the running game

The Lua sources live under `lua/scripts_modinstalled`, which mirrors the
installed `mods/dfcompanion/scripts_modinstalled` directory. During development
DFHack can load them directly from the project by registering the directory in
`dfhack-config/script-paths.txt`:

```text
.\tools\Update-DFHackScriptPaths.ps1 -Add
```

DFHack reads that file only at startup, so restart Dwarf Fortress/DFHack after
adding or removing the path. Alternatively, let DFCompanion install its embedded
copy of the mod tree under `<df-root>/mods/dfcompanion` through its install
dialog (**Settings → Check mod health…** re-checks).

All modules are DFHack scripts loaded with `reqscript('internal/dfcompanion/<name>')`,
not Lua modules loaded with `require()`. They export globals into the script
environment rather than returning a table.

## Reload changed plugin scripts in the running game

DFHack caches scripts by path and re-runs a script when its file's mtime
changes. To reload the plugin after editing it:

```text
lua "reqscript('dfcompanion')"
```

If a fortress is loaded, reloading the plugin re-registers its state-change
callback and preserves the cached lifecycle module's current session state.

## Reload changed Lua script modules in the running game

Calling `reqscript` again re-runs a changed script in its existing environment,
but modules that cached a dependency's functions at load time will not pick up
changes until they are re-run too. To force all query modules to reload (and
preserve the lifecycle session state), drop their entries from DFHack's script
cache and reload the RPC facade:

```text
lua "local scripts = dfhack.internal.scripts; for path in pairs(scripts) do if path:match('internal[\\\\/]dfcompanion[\\\\/]') and not path:match('lifecycle%.lua$') then scripts[path] = nil end end; package.loaded['rpc.dfcompanion'] = reqscript('internal/dfcompanion/rpc.dfcompanion')"
```

Reloading discards module-local state, so account for any state still in use.


# Verification order

1. Edit the Lua source.
2. Ensure DFHack sees the project tree (`Update-DFHackScriptPaths.ps1 -Add` and
   a restart, or an installed copy) and reload changed modules with `reqscript`.
3. Probe the module through `dfhack-run`.
4. Run the isolated Lua fixtures in `tests/lua/` (see `BUILDING.md`), then live
   Rust tests from the repository root with the game running and a fortress
   loaded: `cargo test --test live_game_tests -- --ignored`.
