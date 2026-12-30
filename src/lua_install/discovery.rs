//! Learning where the connected Dwarf Fortress installation lives.
//!
//! DFCompanion is independent of its own file system location, so it never
//! guesses an installation directory from its executable path, from a Steam
//! library layout, or by scanning the disk. It asks the connected DFHack
//! instance instead, using only core RPC facilities that are available whether
//! or not DFCompanion's own Lua scripts have been installed yet.
//!
//! Discovery also reports the Lua script search path. That matters because the
//! bridge the game is executing may have been loaded from a development tree
//! rather than from an installed mod, and the search order is how that is
//! resolved later.

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

/// Delimiters around the discovery payload, which shares the DFHack console
/// with unrelated output.
const DISCOVERY_BEGIN: &str = "DFC_DISCOVERY_BEGIN";
const DISCOVERY_END: &str = "DFC_DISCOVERY_END";

/// The Lua probe.
///
/// Every lookup is individually protected, so a DFHack build that lacks one of
/// these functions, or a game with no world loaded, still produces a usable
/// partial report instead of an error. Unavailable values become JSON `null`,
/// which keeps "absent" distinguishable from "empty string".
pub(crate) const DISCOVERY_LUA: &str = r#"
local function esc(value)
    local text = tostring(value)
    text = text:gsub('\\', '\\\\')
    text = text:gsub('"', '\\"')
    text = text:gsub('%c', ' ')
    return text
end

local function string_or_null(get)
    local ok, value = pcall(get)
    if ok and type(value) == 'string' and value ~= '' then
        return '"' .. esc(value) .. '"'
    end
    return 'null'
end

local function boolean_or_null(get)
    local ok, value = pcall(get)
    if ok and type(value) == 'boolean' then
        return tostring(value)
    end
    return 'null'
end

local parts = {}
parts[#parts + 1] = '"df_path":' .. string_or_null(function() return dfhack.getDFPath() end)
parts[#parts + 1] = '"hack_path":' .. string_or_null(function() return dfhack.getHackPath() end)
parts[#parts + 1] = '"config_path":' .. string_or_null(function() return dfhack.getConfigPath() end)
parts[#parts + 1] = '"save_path":' .. string_or_null(function() return dfhack.getSavePath() end)
parts[#parts + 1] = '"dfhack_version":' .. string_or_null(function() return dfhack.VERSION end)
parts[#parts + 1] = '"df_version":' .. string_or_null(function() return dfhack.DF_VERSION end)
parts[#parts + 1] = '"fortress_mode":' .. boolean_or_null(function() return dfhack.world.isFortressMode() end)
parts[#parts + 1] = '"site_loaded":' .. boolean_or_null(function() return dfhack.isSiteLoaded() end)

local paths = {}
local ok, value = pcall(function() return dfhack.internal.getScriptPaths() end)
if ok and type(value) == 'table' then
    for _, entry in ipairs(value) do
        if type(entry) == 'string' and entry ~= '' then
            paths[#paths + 1] = '"' .. esc(entry) .. '"'
        end
    end
end
parts[#parts + 1] = '"script_paths":[' .. table.concat(paths, ',') .. ']'

print('DFC_DISCOVERY_BEGIN{' .. table.concat(parts, ',') .. '}DFC_DISCOVERY_END')
"#;

/// Raw report from the discovery probe.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
pub(crate) struct EnvironmentReport {
    #[serde(default)]
    pub(crate) df_path: Option<String>,
    #[serde(default)]
    pub(crate) hack_path: Option<String>,
    #[serde(default)]
    pub(crate) config_path: Option<String>,
    #[serde(default)]
    pub(crate) save_path: Option<String>,
    #[serde(default)]
    pub(crate) dfhack_version: Option<String>,
    #[serde(default)]
    pub(crate) df_version: Option<String>,
    #[serde(default)]
    pub(crate) fortress_mode: Option<bool>,
    #[serde(default)]
    pub(crate) site_loaded: Option<bool>,
    #[serde(default)]
    pub(crate) script_paths: Vec<String>,
}

/// A validated view of the connected game, used by the rest of the application.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct GameEnvironment {
    /// The Dwarf Fortress installation directory, once validated.
    pub(crate) install_dir: Option<PathBuf>,
    /// Why the reported directory was rejected, for display to the user.
    pub(crate) install_dir_problem: Option<String>,
    /// Where DFHack looks for scripts, in search order.
    pub(crate) script_paths: Vec<String>,
    pub(crate) dfhack_version: Option<String>,
    pub(crate) df_version: Option<String>,
    pub(crate) fortress_mode: Option<bool>,
    pub(crate) site_loaded: Option<bool>,
}

impl GameEnvironment {
    /// The directory that receives DFCompanion's mod, when the installation
    /// directory is known and valid.
    pub(crate) fn mod_dir(&self) -> Option<PathBuf> {
        self.install_dir.as_deref().map(mod_dir_for)
    }
}

/// Extracts the discovery report from raw DFHack console output.
pub(crate) fn parse_report(output: &str) -> Result<EnvironmentReport, String> {
    let start = output
        .find(DISCOVERY_BEGIN)
        .ok_or("the connected DFHack instance did not report its environment")?;
    let rest = &output[start + DISCOVERY_BEGIN.len()..];
    let end = rest
        .find(DISCOVERY_END)
        .ok_or("the environment report from DFHack was truncated")?;
    serde_json::from_str(&rest[..end])
        .map_err(|error| format!("unreadable environment report from DFHack: {error}"))
}

/// Validates the reported directory and turns it into a usable environment.
pub(crate) fn interpret(report: EnvironmentReport) -> GameEnvironment {
    let (install_dir, install_dir_problem) = match report.df_path.as_deref() {
        Some(path) => match validate_install_dir(Path::new(path)) {
            Ok(path) => (Some(path), None),
            Err(problem) => (None, Some(problem)),
        },
        None => (
            None,
            Some("DFHack did not report the Dwarf Fortress installation directory.".to_owned()),
        ),
    };
    GameEnvironment {
        install_dir,
        install_dir_problem,
        script_paths: report.script_paths,
        dfhack_version: report.dfhack_version,
        df_version: report.df_version,
        fortress_mode: report.fortress_mode,
        site_loaded: report.site_loaded,
    }
}

/// The mod directory inside a Dwarf Fortress installation.
pub(crate) fn mod_dir_for(install_dir: &Path) -> PathBuf {
    install_dir.join("mods").join("dfcompanion")
}

/// Checks that `path` really is a Dwarf Fortress installation before anything
/// is written into it.
///
/// DFHack reports the directory itself, so this is a guard against acting on a
/// surprising answer rather than a search. The markers are deliberately loose:
/// Dwarf Fortress ships `data/` and `save/` next to the executable, but a
/// minimal or unusual installation may lack either.
pub(crate) fn validate_install_dir(path: &Path) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!(
            "DFHack reported '{}' as the Dwarf Fortress directory, which is not an absolute path.",
            path.display()
        ));
    }
    if !path.is_dir() {
        return Err(format!(
            "DFHack reported '{}' as the Dwarf Fortress directory, which is not a readable directory.",
            path.display()
        ));
    }
    let has_data = path.join("data").is_dir();
    let has_executable = path.join("Dwarf Fortress.exe").is_file();
    let has_saves = path.join("save").is_dir();
    if !has_data || !(has_executable || has_saves) {
        return Err(format!(
            "DFHack reported '{}' as the Dwarf Fortress directory, but it does not look like one.",
            path.display()
        ));
    }
    Ok(path.to_path_buf())
}

/// Rejects any relative path that could escape the mod directory.
///
/// Only ordinary path components are accepted, which excludes absolute paths,
/// drive prefixes, `..`, and `.`. The embedded distribution is compiled in, so
/// a failure here means a bug in the distribution table, but the check is
/// enforced at installation time regardless.
pub(crate) fn validate_relative_path(relative_path: &str) -> Result<PathBuf, String> {
    if relative_path.is_empty() {
        return Err("an embedded distribution file has an empty path".to_owned());
    }
    let mut safe = PathBuf::new();
    for component in Path::new(relative_path).components() {
        match component {
            Component::Normal(part) => safe.push(part),
            _ => {
                return Err(format!(
                    "'{relative_path}' is not a safe path inside the mod directory"
                ))
            }
        }
    }
    if safe.as_os_str().is_empty() {
        return Err(format!(
            "'{relative_path}' is not a safe path inside the mod directory"
        ));
    }
    Ok(safe)
}

#[cfg(test)]
mod tests;
