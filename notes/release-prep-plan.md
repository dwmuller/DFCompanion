# Preparing for release

This outlines the steps needed to get DFCompanion release-ready. After
implementation, it will be replaced by documentation of the repeatable release
process.

## ~~Restructure Lua tree~~

The structure under ``<proj-root>/lua`` will mirror the installed target structure
under `<df-root>/mods/dfcompanion/scripts_modinstalled`.

Will refer to that installed location as <dfc-root> henceforth.

## ~~Fix and verify Lua tests~~

Adjust tests that use Lua as needed and verify.

## ~~Add mod metadata~~

Need `info.txt` and `README.md` in <dfc-root>.

I'll do this step manually. The info.txt file *might* be necessary for the next
step to work.

## ~~Configure and verify live testing~~

This allows edited files in a project workspace to be the live files used by the
local DF installation for testing.

~~Change `<proj-root>/tools/setup_workspace` so that it updates
`<df-root>/dfhack-config/script-paths.txt` to have a single line referencing
dfcompanion that points to this project's `<proj-root>/lua` folder. Don't change
any other lines. Note that there should not be a line here for an *installed*
copy of dfcompanion -- that's not needed by DFHack.~~

Use `tools/Update-DFHackScriptPaths.ps1` to manage this.

Also provide a means of *removing* this line.

If a change is made and DF is running, warn the user. A change is only detected on DF startup.

Live-test this to ensure that:
1. plugin is callable from DFHack console and finds internal modules
2. rpc calls work and find internal modules

## Establish release versioning

Implement a process of updating the version number. 

Open questions:
- Use Rust-managed release versions as the mod version?
- Or maintain separate Rust executable and Lua mod versions?
- Could be as simple as manually editng `<proj-root>/lua/info.txt`.

## Packaging

Add a packaging tool, distinct from builds, to:

1. Create a `<proj-root>/target/package/dfcompanion/scripts_modinstalled` staging
   folder, under which is a complete copy of the contents of `<proj-root>/lua`
   plus a release build dfcompanion.exe.
2. Update info.txt in that staging area with the release number.
3. Zip up the staging area, with zipped file paths starting from dfcompanion.
   The resulting zip file is a release package.
4. Optionally, publish the release.

## ~~Local deployment~~

Replace `<proj-root>/tools/install-dfcompanion-lua.ps1` with:
1. `<proj-root>/tools/install-dfcompanion.ps1` - replaces or creates the target dfcompanion
   tree in `<df-root>` with the package tree built by the project.
2. `<proj-root>/tools/uninstall-dfcompanion.ps1` - remove the the dfcompanion tree from
   `<df-root>`

These tools should check if DF is running and warn the user that a restart is
needed.

## Plugin process management

Update role of dfcompanion plugin in process management. In releases, the plugin
usually starts and stops the DFC process. Proposed plugin command set:

| command | what it does |
|-|-|
|`dfcompanion start`| Start DFC process if not running.
|`dfcompanion open` | Start the DFC process if not running, then wait briefly. Open Web app in user's default browser.
|`dfcompanion stop` | Terminate DFC process.
|`dfcompanion restart` | Restart DFC process.
|`dfcompanion [status]` | Update with DFC process status info.

The plugin should also gracefully shut down the DFC process on game exit, if it
was started by the plugin.

Take care to start the DFC process in a manner which does not block DFHack.

## Update user-facing artifacts

Rewrite project README.md for user-friendliness and intro to the mod.

Review role of plugin README.md and adjust content as needed. Consider also
Steam Workshop.

## Establish GitHub CI and releases

Set up automated execution of non-live tests.

Set up release management based on release tags.

## EXE signing

Figure out how to affordably acquire/maintain/secure a developer cert and sign
the executable.

## Steam Workshop

Figure out how to integrate with Steam Workshop