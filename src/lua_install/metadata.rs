//! Installation metadata: what DFCompanion last wrote into an installation.
//!
//! The metadata file is the only record of what a previous installation put on
//! disk. Without it, a file that exists but differs from the embedded copy
//! cannot be attributed either to an older DFCompanion or to the user's own
//! edits, and it must be treated as unknown rather than overwritten silently.
//!
//! Only the managed set of files is recorded. Unrelated files that happen to
//! live under the mod directory are never listed, so they can never be
//! classified as safe to replace.
//!
//! Metadata is written last, after every managed file is in place, so its
//! absence always means the installation did not complete.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::lua_dist;

use super::discovery::validate_relative_path;

/// Version of the metadata file format written by this build. A file written by
/// a different format version is not trusted for hash comparisons, because its
/// fields may mean something else.
pub(crate) const METADATA_FORMAT_VERSION: u32 = 1;

/// Metadata path relative to the mod directory.
pub(crate) const METADATA_RELATIVE_PATH: &str = "data/dfcompanion-install.yaml";

/// One managed file as recorded by a completed installation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordedFile {
    pub(crate) path: String,
    pub(crate) sha256: String,
    pub(crate) size: u64,
}

/// The contents of the metadata file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InstallMetadata {
    pub(crate) format_version: u32,
    /// DFCompanion version that performed the recorded installation.
    pub(crate) dfc_version: String,
    /// Hash of the whole embedded set at that time.
    pub(crate) bundled_set_hash: String,
    /// Seconds since the Unix epoch, for troubleshooting only.
    pub(crate) installed_at: u64,
    /// Relative to the mod directory, because the installation directory itself
    /// is not recorded: the same mod may be copied between installations.
    pub(crate) files: Vec<RecordedFile>,
}

impl InstallMetadata {
    /// Metadata describing a completed installation of the embedded set.
    pub(crate) fn for_embedded_set() -> Self {
        Self {
            format_version: METADATA_FORMAT_VERSION,
            dfc_version: lua_dist::DFC_VERSION.to_owned(),
            bundled_set_hash: lua_dist::bundled_set_hash(),
            installed_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or(0),
            files: lua_dist::files()
                .iter()
                .map(|file| RecordedFile {
                    path: file.relative_path().to_owned(),
                    sha256: file.sha256(),
                    size: file.bytes().len() as u64,
                })
                .collect(),
        }
    }

    /// The recorded hash for a managed file, if the metadata is trustworthy for
    /// that file.
    pub(crate) fn recorded_hash(&self, relative_path: &str) -> Option<&str> {
        self.files
            .iter()
            .find(|file| file.path == relative_path)
            .map(|file| file.sha256.as_str())
    }
}

/// Path of the metadata file inside a mod directory.
pub(crate) fn metadata_path(mod_dir: &Path) -> PathBuf {
    mod_dir.join(METADATA_RELATIVE_PATH)
}

/// Why recorded metadata could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MetadataProblem(String);

impl MetadataProblem {
    pub(crate) fn message(&self) -> &str {
        &self.0
    }
}

/// Reads and validates the metadata file.
///
/// `Ok(None)` means no installation was recorded, which is the normal state
/// before the first installation. `Err` means a file exists that cannot be
/// trusted; callers must then treat every installed file as being of unknown
/// provenance rather than assuming it matches what DFCompanion shipped.
pub(crate) fn load(mod_dir: &Path) -> Result<Option<InstallMetadata>, MetadataProblem> {
    let path = metadata_path(mod_dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(MetadataProblem(format!(
                "the installation record at '{}' could not be read: {error}",
                path.display()
            )))
        }
    };
    let metadata: InstallMetadata = serde_yaml_ng::from_str(&text).map_err(|error| {
        MetadataProblem(format!(
            "the installation record at '{}' is not readable: {error}",
            path.display()
        ))
    })?;
    validate(metadata).map(Some).map_err(MetadataProblem)
}

fn validate(metadata: InstallMetadata) -> Result<InstallMetadata, String> {
    if metadata.format_version != METADATA_FORMAT_VERSION {
        return Err(format!(
            "the installation record was written in format version {} but this build understands \
             version {METADATA_FORMAT_VERSION}",
            metadata.format_version
        ));
    }
    for file in &metadata.files {
        validate_relative_path(&file.path).map_err(|problem| {
            format!("the installation record lists an unusable path: {problem}")
        })?;
        if file.sha256.len() != 64 || !file.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!(
                "the installation record lists an unusable hash for '{}'",
                file.path
            ));
        }
    }
    Ok(metadata)
}

/// Records a completed installation. Called only once every managed file is in
/// place, so a failure here leaves an installation that is correctly reported
/// as incomplete.
pub(crate) fn save(mod_dir: &Path, metadata: &InstallMetadata) -> Result<(), String> {
    let path = metadata_path(mod_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| describe_write_failure("create", parent, &error))?;
    }
    let text = serde_yaml_ng::to_string(metadata)
        .map_err(|error| format!("the installation record could not be encoded: {error}"))?;
    let temporary = path.with_extension("yaml.tmp");
    std::fs::write(&temporary, text)
        .map_err(|error| describe_write_failure("create", &temporary, &error))?;
    std::fs::rename(&temporary, &path).map_err(|error| {
        let _ = std::fs::remove_file(&temporary);
        describe_write_failure("replace", &path, &error)
    })
}

/// Explains a write failure in terms an operator can act on. Dwarf Fortress is
/// often installed under `Program Files`, where writes need elevation, and
/// DFCompanion never asks for elevation on its own.
pub(crate) fn describe_write_failure(action: &str, path: &Path, error: &std::io::Error) -> String {
    let advice = match error.kind() {
        std::io::ErrorKind::PermissionDenied => {
            " Dwarf Fortress may be installed in a location that requires administrator \
             rights; move the installation or adjust its permissions, then try again."
        }
        _ => "",
    };
    format!("could not {action} '{}': {error}.{advice}", path.display())
}
