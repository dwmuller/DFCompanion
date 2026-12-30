use std::path::{Path, PathBuf};

use super::*;

/// Every distribution source file, relative to `lua/`, in sorted order.
const EXPECTED_PATHS: &[&str] = &[
    "README.md",
    "info.txt",
    "scripts_modinstalled/dfcompanion.lua",
    "scripts_modinstalled/internal/dfcompanion/automation.lua",
    "scripts_modinstalled/internal/dfcompanion/common.lua",
    "scripts_modinstalled/internal/dfcompanion/creatures.lua",
    "scripts_modinstalled/internal/dfcompanion/items.lua",
    "scripts_modinstalled/internal/dfcompanion/lifecycle.lua",
    "scripts_modinstalled/internal/dfcompanion/moods.lua",
    "scripts_modinstalled/internal/dfcompanion/places.lua",
    "scripts_modinstalled/internal/dfcompanion/reports.lua",
    "scripts_modinstalled/internal/dfcompanion/rpc.dfcompanion.lua",
    "scripts_modinstalled/internal/dfcompanion/squads.lua",
    "scripts_modinstalled/internal/dfcompanion/tile.lua",
    "scripts_modinstalled/internal/dfcompanion/work.lua",
];

fn lua_source_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("lua")
}

/// Recursively collects file paths relative to `root`, using forward slashes.
fn walk_source_files(root: &Path) -> Vec<String> {
    fn visit(dir: &Path, prefix: &str, out: &mut Vec<String>) {
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", dir.display()));
        for entry in entries {
            let entry = entry.expect("directory entry");
            let name = entry.file_name().to_string_lossy().into_owned();
            let relative = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let path = entry.path();
            if path.is_dir() {
                visit(&path, &relative, out);
            } else {
                out.push(relative);
            }
        }
    }

    let mut out = Vec::new();
    visit(root, "", &mut out);
    out.sort();
    out
}

fn read_source(relative_path: &str) -> Vec<u8> {
    let path = lua_source_root().join(relative_path);
    std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

fn is_hex_sha256(value: &str) -> bool {
    value.len() == 64 && value.chars().all(|c| c.is_ascii_hexdigit())
}

#[test]
fn should_embed_every_expected_distribution_file() {
    let embedded: Vec<&str> = files().iter().map(|file| file.relative_path()).collect();
    assert_eq!(embedded, EXPECTED_PATHS);
}

#[test]
fn should_embed_distribution_files_in_sorted_order_without_duplicates() {
    let actual: Vec<&str> = files().iter().map(|file| file.relative_path()).collect();

    let mut sorted = actual.clone();
    sorted.sort_unstable();
    assert_eq!(actual, sorted, "embedded paths must be sorted");

    let mut unique = actual.clone();
    unique.dedup();
    assert_eq!(unique.len(), actual.len(), "embedded paths must be unique");
}

#[test]
fn should_match_source_bytes_when_embedding_distribution_files() {
    for file in files() {
        let source = read_source(file.relative_path());
        assert_eq!(
            file.bytes(),
            source.as_slice(),
            "embedded bytes differ from {}",
            file.relative_path()
        );
    }
}

#[test]
fn should_embed_every_source_file_that_is_not_explicitly_excluded() {
    for relative_path in walk_source_files(&lua_source_root()) {
        if is_excluded_source(&relative_path) {
            continue;
        }
        assert!(
            find(&relative_path).is_some(),
            "{relative_path} exists in lua/ but is not embedded; add it to lua_dist.rs \
             or document it as an exclusion"
        );
    }
}

#[test]
fn should_exclude_development_only_files_from_the_distribution() {
    // Staged executables are development artifacts and are never installed as Lua.
    assert!(is_excluded_source("bin/x64/dfcompanion.exe"));
    assert!(is_excluded_source(
        "scripts_modinstalled/internal/bin/x64/dfcompanion.exe"
    ));
    // DFHack has no per-mod `dfhack.init` support and DFCompanion activates the
    // bridge itself, so a mod-local init file would be inert. It was removed
    // rather than shipped.
    assert!(!is_excluded_source("scripts_modinstalled/dfhack.init"));
    assert!(find("scripts_modinstalled/dfhack.init").is_none());

    for file in files() {
        assert!(
            !is_excluded_source(file.relative_path()),
            "{} should not be part of the embedded distribution",
            file.relative_path()
        );
    }
}

#[test]
fn should_preserve_relative_install_paths() {
    // Mod metadata stays at the mod root.
    assert!(find("info.txt").is_some());
    assert!(find("README.md").is_some());
    // The plugin and its internal modules keep the layout DFHack script paths expect.
    assert!(find("scripts_modinstalled/dfcompanion.lua").is_some());
    assert!(find("scripts_modinstalled/internal/dfcompanion/common.lua").is_some());
    // The RPC facade keeps its module-relative name so the loader and the RPC
    // registration agree.
    assert!(find("scripts_modinstalled/internal/dfcompanion/rpc.dfcompanion.lua").is_some());

    for file in files() {
        let path = file.relative_path();
        assert!(!path.starts_with('/'));
        assert!(!path.contains('\\'));
        assert!(!path.contains(".."));
        assert!(
            path.ends_with(".lua") || path.ends_with(".txt") || path.ends_with(".md"),
            "{path} is not a Lua distribution file"
        );
    }
}

#[test]
fn should_report_file_hashes_that_match_source_bytes() {
    for file in files() {
        assert!(
            is_hex_sha256(&file.sha256()),
            "{} hash is not a SHA-256 hex digest",
            file.relative_path()
        );
        assert_eq!(
            file.sha256(),
            sha256_hex(&read_source(file.relative_path()))
        );
    }
}

#[test]
fn should_hash_known_inputs_to_their_sha256_digests() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn should_report_a_stable_bundled_set_hash() {
    let hash = bundled_set_hash();
    assert!(is_hex_sha256(&hash));
    assert_eq!(hash, bundled_set_hash());
}

/// Mod identity as declared by the embedded `info.txt`.
///
/// Only tests need to read these values, so the reader lives here rather than
/// in the distribution module.
#[derive(Debug, PartialEq, Eq)]
struct ModIdentity {
    id: String,
    numeric_version: String,
    displayed_version: String,
}

/// Reads the mod identity from the embedded `info.txt`.
///
/// The metadata file is the single source of truth for the mod's declared
/// versions, so nothing duplicates those values at build time.
fn mod_identity() -> ModIdentity {
    let info = find("info.txt").expect("info.txt is part of the embedded distribution");
    let text = std::str::from_utf8(info.bytes()).expect("info.txt is UTF-8");
    let field = |name: &str| {
        text.lines()
            .find_map(|line| {
                line.strip_prefix(&format!("[{name}:"))
                    .and_then(|rest| rest.strip_suffix(']'))
            })
            .unwrap_or_default()
            .to_owned()
    };
    ModIdentity {
        id: field("ID"),
        numeric_version: field("NUMERIC_VERSION"),
        displayed_version: field("DISPLAYED_VERSION"),
    }
}

#[test]
fn should_read_mod_identity_from_the_embedded_info_file() {
    let identity = mod_identity();
    assert_eq!(identity.id, "dfcompanion");
    assert_eq!(identity.numeric_version, "1");
    assert_eq!(identity.displayed_version, "0.1.0");
    assert!(!DFC_VERSION.is_empty());
}
