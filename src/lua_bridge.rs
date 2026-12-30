//! Determining which DFHack-side Lua bridge is actually running.
//!
//! The Companion ships a distribution of Lua files and also talks to whatever
//! copy of those files DFHack happens to have loaded. Those are not the same
//! thing in two important situations:
//!
//! * The installed copy on disk is older than the copy embedded in the running
//!   executable, so the bridge the game loaded does not match this build.
//! * The installed copy was just updated, but DFHack is still executing the
//!   previous version that it loaded earlier, because reloading is not
//!   guaranteed to happen.
//!
//! Both are detected here. The bridge reports its protocol version, the file it
//! was loaded from, and whether it registered its lifecycle callback. The
//! Companion compares those against its own embedded distribution.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::lua_dist;

/// Bridge protocol version this build expects. Must match the
/// `BRIDGE_PROTOCOL_VERSION` constant in the embedded `rpc.dfcompanion.lua`;
/// `should_agree_with_the_embedded_bridge_protocol_version` guards that.
pub(crate) const EXPECTED_BRIDGE_PROTOCOL_VERSION: u32 = 2;

/// Delimiters around the probe's JSON payload, which shares the DFHack console
/// with unrelated output.
const PROBE_BEGIN: &str = "DFC_BRIDGE_BEGIN";
const PROBE_END: &str = "DFC_BRIDGE_END";

/// Identity of the bridge implementation that answered a probe.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct BridgeInfo {
    pub(crate) protocol_version: u32,
    #[serde(default)]
    pub(crate) module_path: String,
    #[serde(default)]
    pub(crate) lifecycle_registered: bool,
    #[serde(default)]
    pub(crate) mod_version: Option<String>,
    /// The installation record's set hash as read when this bridge module was
    /// loaded. `None` when the module was loaded outside an installation that
    /// has a record (for example a development source tree).
    #[serde(default)]
    pub(crate) loaded_set_hash: Option<String>,
}

/// What a probe learned about the bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BridgeAnswer {
    /// No `rpc.dfcompanion` module is loaded; the bridge is not active.
    Absent,
    /// The module exists but could not describe itself, which happens with
    /// bridges predating `bridge_info` and with broken installations.
    Failed(String),
    /// The module described itself.
    Answered(Box<BridgeInfo>),
}

/// Whether the running bridge can be used by this build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BridgeCompatibility {
    /// The bridge answered, matches the expected protocol, and was loaded from
    /// a copy identical to the embedded distribution.
    Compatible,
    /// Something is loaded and reachable, but it is not the bridge this build
    /// was written against. `detail` explains what did not match.
    Incompatible { detail: String },
    /// Nothing is loaded to talk to.
    Missing,
    /// Compatibility has not been established, such as when DFHack is not
    /// connected or the check has not run yet. Never treated as usable.
    Unknown,
}

impl BridgeCompatibility {
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Compatible => "bridge active",
            Self::Incompatible { .. } => "bridge incompatible",
            Self::Missing => "bridge not loaded",
            Self::Unknown => "bridge not checked",
        }
    }
}

/// The Lua probe. It never raises, reports absence explicitly rather than
/// relying on an RPC error message, and prints a single JSON object.
pub(crate) const PROBE_LUA: &str = r#"
local parts = {}
local mod = package.loaded['rpc.dfcompanion']
if type(mod) ~= 'table' then
    parts[#parts + 1] = '"present":false'
else
    parts[#parts + 1] = '"present":true'
    local ok, value = pcall(function() return mod.bridge_info() end)
    if ok and type(value) == 'string' then
        parts[#parts + 1] = '"info":' .. value
    else
        local message = ok and 'bridge_info returned no data' or tostring(value)
        message = message:gsub('\\', '\\\\'):gsub('"', '\\"'):gsub('%c', ' ')
        parts[#parts + 1] = '"error":"' .. message .. '"'
    end
end
print('DFC_BRIDGE_BEGIN{' .. table.concat(parts, ',') .. '}DFC_BRIDGE_END')
"#;

#[derive(Deserialize)]
struct ProbePayload {
    present: bool,
    #[serde(default)]
    info: Option<serde_json::Value>,
    #[serde(default)]
    error: Option<String>,
}

/// Extracts the probe result from raw DFHack console output, which may contain
/// unrelated lines before and after the payload.
pub(crate) fn parse_probe_output(output: &str) -> Result<BridgeAnswer, String> {
    let start = output
        .find(PROBE_BEGIN)
        .ok_or("the DFHack console did not report a bridge probe result")?;
    let rest = &output[start + PROBE_BEGIN.len()..];
    let end = rest
        .find(PROBE_END)
        .ok_or("the bridge probe result was truncated")?;
    let json = &rest[..end];
    let payload: ProbePayload = serde_json::from_str(json)
        .map_err(|error| format!("unreadable bridge probe result: {error}"))?;
    if !payload.present {
        return Ok(BridgeAnswer::Absent);
    }
    if let Some(value) = payload.info {
        let info: BridgeInfo = serde_json::from_value(value).map_err(|error| {
            format!("the running bridge reported an unusable identity: {error}")
        })?;
        return Ok(BridgeAnswer::Answered(Box::new(info)));
    }
    Ok(BridgeAnswer::Failed(payload.error.unwrap_or_else(|| {
        "the running bridge did not report its identity".to_owned()
    })))
}

/// The facade file, relative to a DFHack script directory. DFHack adds a
/// discovered mod's `scripts_modinstalled` directory to its Lua search path, so
/// that prefix is dropped here.
fn facade_script_relative_path() -> &'static str {
    lua_dist::FACADE_PATH
        .strip_prefix(lua_dist::SCRIPTS_DIR)
        .expect("the facade lives under the mod's script directory")
        .trim_start_matches('/')
}

/// Locates the copy of the facade that DFHack would load, using the reported
/// script search order.
pub(crate) fn resolve_running_facade(script_paths: &[String]) -> Option<PathBuf> {
    script_paths.iter().find_map(|directory| {
        let candidate = Path::new(directory).join(facade_script_relative_path());
        candidate.is_file().then_some(candidate)
    })
}

/// Whether the copy of the bridge that DFHack loaded has the same bytes as the
/// embedded distribution.
pub(crate) fn source_matches_bundled(path: Option<&Path>) -> Option<bool> {
    let bytes = std::fs::read(path?).ok()?;
    let facade = lua_dist::find(lua_dist::FACADE_PATH)?;
    Some(lua_dist::sha256_hex(&bytes) == facade.sha256())
}

/// Compares the answering bridge against the embedded distribution.
///
/// `source_matches_bundled` is `None` when the loaded copy could not be located
/// on disk. That is treated as inconclusive rather than as a mismatch, because
/// refusing to use a bridge in that case would break otherwise working setups;
/// the checks that do not need the file are still enforced.
pub(crate) fn evaluate(
    answer: &BridgeAnswer,
    source_matches_bundled: Option<bool>,
) -> BridgeCompatibility {
    match answer {
        BridgeAnswer::Absent => BridgeCompatibility::Missing,
        BridgeAnswer::Failed(detail) => BridgeCompatibility::Incompatible {
            detail: detail.clone(),
        },
        BridgeAnswer::Answered(info) => {
            if info.protocol_version != EXPECTED_BRIDGE_PROTOCOL_VERSION {
                return BridgeCompatibility::Incompatible {
                    detail: format!(
                        "the running bridge speaks protocol version {} but this build requires {}",
                        info.protocol_version, EXPECTED_BRIDGE_PROTOCOL_VERSION
                    ),
                };
            }
            if !info.lifecycle_registered {
                return BridgeCompatibility::Incompatible {
                    detail: "the running bridge did not register its lifecycle callback".to_owned(),
                };
            }
            if let Some(loaded) = &info.loaded_set_hash {
                if loaded != &lua_dist::bundled_set_hash() {
                    return BridgeCompatibility::Incompatible {
                        detail: "the running bridge was loaded from an earlier script set; \
                                 Dwarf Fortress must be restarted to load the installed scripts"
                            .to_owned(),
                    };
                }
            }
            if source_matches_bundled == Some(false) {
                let where_ = if info.module_path.is_empty() {
                    "an unidentified file".to_owned()
                } else {
                    info.module_path.clone()
                };
                return BridgeCompatibility::Incompatible {
                    detail: format!(
                        "the running bridge was loaded from {where_}, which differs from this build"
                    ),
                };
            }
            BridgeCompatibility::Compatible
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answered(protocol: u32, lifecycle: bool) -> BridgeAnswer {
        BridgeAnswer::Answered(Box::new(BridgeInfo {
            protocol_version: protocol,
            module_path: "E:/Dwarf Fortress/mods/dfcompanion/rpc.dfcompanion.lua".to_owned(),
            lifecycle_registered: lifecycle,
            mod_version: Some("0.1.0".to_owned()),
            loaded_set_hash: None,
        }))
    }

    #[test]
    fn should_agree_with_the_embedded_bridge_protocol_version() {
        let facade = lua_dist::find(lua_dist::FACADE_PATH).expect("the facade is embedded");
        let source = std::str::from_utf8(facade.bytes()).expect("the facade is UTF-8");
        let declared = source
            .lines()
            .find_map(|line| line.trim().strip_prefix("local BRIDGE_PROTOCOL_VERSION ="))
            .expect("the facade declares a bridge protocol version")
            .trim()
            .parse::<u32>()
            .expect("the bridge protocol version is a number");
        assert_eq!(declared, EXPECTED_BRIDGE_PROTOCOL_VERSION);
    }

    #[test]
    fn should_parse_a_successful_probe_through_console_noise() {
        let output = "noise\nDFC_BRIDGE_BEGIN{\"present\":true,\"info\":{\
            \"protocol_version\":2,\"module_path\":\"C:/x.lua\",\
            \"lifecycle_registered\":true,\"mod_version\":\"0.1.0\",\
            \"loaded_set_hash\":\"abc123\"}}DFC_BRIDGE_END\nmore\n";
        let answer = parse_probe_output(output).expect("parses");
        match answer {
            BridgeAnswer::Answered(info) => {
                assert_eq!(info.protocol_version, 2);
                assert_eq!(info.module_path, "C:/x.lua");
                assert!(info.lifecycle_registered);
                assert_eq!(info.mod_version.as_deref(), Some("0.1.0"));
                assert_eq!(info.loaded_set_hash.as_deref(), Some("abc123"));
            }
            other => panic!("expected an answer, got {other:?}"),
        }
    }

    #[test]
    fn should_report_an_absent_bridge() {
        let output = "DFC_BRIDGE_BEGIN{\"present\":false}DFC_BRIDGE_END";
        assert_eq!(parse_probe_output(output), Ok(BridgeAnswer::Absent));
    }

    #[test]
    fn should_report_a_bridge_that_cannot_describe_itself() {
        let output = "DFC_BRIDGE_BEGIN{\"present\":true,\"error\":\"attempt to call a nil value\"}\
            DFC_BRIDGE_END";
        assert_eq!(
            parse_probe_output(output),
            Ok(BridgeAnswer::Failed(
                "attempt to call a nil value".to_owned()
            ))
        );
    }

    #[test]
    fn should_reject_output_without_a_probe_result() {
        assert!(parse_probe_output("").is_err());
        assert!(parse_probe_output("DFC_BRIDGE_BEGIN{\"present\":false}").is_err());
    }

    #[test]
    fn should_reject_a_probe_result_missing_required_identity_fields() {
        let output = "DFC_BRIDGE_BEGIN{\"present\":true,\"info\":{\"module_path\":\"C:/x.lua\"}}\
            DFC_BRIDGE_END";
        assert!(parse_probe_output(output).is_err());
    }

    #[test]
    fn should_report_an_incompatible_bridge_when_the_protocol_version_differs() {
        let compatibility = evaluate(
            &answered(EXPECTED_BRIDGE_PROTOCOL_VERSION + 1, true),
            Some(true),
        );
        assert!(matches!(
            compatibility,
            BridgeCompatibility::Incompatible { .. }
        ));
    }

    #[test]
    fn should_report_an_incompatible_bridge_when_the_lifecycle_callback_is_missing() {
        let compatibility = evaluate(
            &answered(EXPECTED_BRIDGE_PROTOCOL_VERSION, false),
            Some(true),
        );
        assert!(matches!(
            compatibility,
            BridgeCompatibility::Incompatible { .. }
        ));
    }

    #[test]
    fn should_report_an_incompatible_bridge_loaded_from_an_earlier_script_set() {
        let mut answer = answered(EXPECTED_BRIDGE_PROTOCOL_VERSION, true);
        if let BridgeAnswer::Answered(info) = &mut answer {
            info.loaded_set_hash = Some("an older set".to_owned());
        }
        let compatibility = evaluate(&answer, Some(true));
        match compatibility {
            BridgeCompatibility::Incompatible { detail } => {
                assert!(detail.contains("earlier script set"), "{detail}");
            }
            other => panic!("expected an incompatible bridge, got {other:?}"),
        }
    }

    #[test]
    fn should_accept_a_bridge_loaded_from_the_current_script_set() {
        let mut answer = answered(EXPECTED_BRIDGE_PROTOCOL_VERSION, true);
        if let BridgeAnswer::Answered(info) = &mut answer {
            info.loaded_set_hash = Some(lua_dist::bundled_set_hash());
        }
        assert_eq!(
            evaluate(&answer, Some(true)),
            BridgeCompatibility::Compatible
        );
    }

    #[test]
    fn should_report_an_incompatible_bridge_when_the_loaded_copy_is_stale() {
        let compatibility = evaluate(
            &answered(EXPECTED_BRIDGE_PROTOCOL_VERSION, true),
            Some(false),
        );
        match compatibility {
            BridgeCompatibility::Incompatible { detail } => {
                assert!(detail.contains("differs from this build"), "{detail}");
            }
            other => panic!("expected an incompatible bridge, got {other:?}"),
        }
    }

    #[test]
    fn should_accept_a_matching_bridge_when_the_loaded_copy_cannot_be_located() {
        let compatibility = evaluate(&answered(EXPECTED_BRIDGE_PROTOCOL_VERSION, true), None);
        assert_eq!(compatibility, BridgeCompatibility::Compatible);
    }

    #[test]
    fn should_report_a_missing_bridge_when_no_module_is_loaded() {
        assert_eq!(
            evaluate(&BridgeAnswer::Absent, None),
            BridgeCompatibility::Missing
        );
    }

    #[test]
    fn should_report_a_failed_bridge_as_incompatible() {
        let compatibility = evaluate(&BridgeAnswer::Failed("boom".to_owned()), None);
        assert_eq!(
            compatibility,
            BridgeCompatibility::Incompatible {
                detail: "boom".to_owned()
            }
        );
    }
}
