//! Installing and updating the embedded DFHack Lua distribution.
//!
//! DFCompanion installs its own Lua files into the Dwarf Fortress installation
//! it is connected to, so the executable can be placed anywhere. This module
//! answers three questions:
//!
//! 1. What is currently installed, and how does it compare with the distribution
//!    embedded in this build? ([`inspect`], [`FileClassification`])
//! 2. Is it safe to replace what is there? ([`InstallInventory::unverified_paths`])
//! 3. Perform the installation and record what was written. ([`apply`])
//!
//! Nothing here touches the game. Files are replaced on disk; making the
//! running game notice is a separate concern handled by the caller.

pub(crate) mod discovery;
pub(crate) mod metadata;
#[cfg(test)]
pub(crate) mod test_support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::lua_dist;

use discovery::validate_relative_path;
use metadata::InstallMetadata;

/// Staging directory inside the mod directory. Its presence at inspection time
/// means a previous installation did not finish.
const STAGING_DIR: &str = ".dfcompanion-staging";

/// How one managed file compares with the embedded distribution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileClassification {
    /// Installed bytes are identical to the embedded bytes. This is decided on
    /// content alone, so a file is current even when no installation record
    /// mentions it.
    Current,
    /// No file is installed at this path.
    Missing,
    /// The file differs from the embedded copy, but matches what a previous
    /// installation recorded writing. Replacing it loses nothing the user chose.
    OutdatedAndUnmodified,
    /// The file differs both from the embedded copy and from what was recorded,
    /// so someone or something else changed it after the last installation.
    Modified,
    /// The file differs from the embedded copy and there is no trustworthy
    /// record of its contents. It might be a user's edit or a leftover from an
    /// unknown version, and is never replaced without explicit confirmation.
    UnknownProvenance,
}

impl FileClassification {
    pub(crate) fn is_replaceable_without_confirmation(self) -> bool {
        matches!(
            self,
            Self::Current | Self::Missing | Self::OutdatedAndUnmodified
        )
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Current => "up to date",
            Self::Missing => "missing",
            Self::OutdatedAndUnmodified => "outdated",
            Self::Modified => "modified",
            Self::UnknownProvenance => "unknown provenance",
        }
    }

    /// Whether this file is worth listing for the user. Files that already
    /// match the embedded distribution need no decision, and a list of them
    /// would only bury the ones that do.
    pub(crate) fn needs_attention(self) -> bool {
        self != Self::Current
    }
}

/// One managed file, as found on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileStatus {
    pub(crate) relative_path: String,
    pub(crate) classification: FileClassification,
}

/// The managed files in a mod directory, and anything else worth reporting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InstallInventory {
    pub(crate) mod_dir: PathBuf,
    pub(crate) files: Vec<FileStatus>,
    /// Files a previous installation recorded that this build no longer ships.
    /// Reported so the user can remove them; never deleted automatically.
    pub(crate) obsolete: Vec<String>,
    /// Set when the installation record exists but could not be used, which
    /// makes every differing file of unknown provenance.
    pub(crate) metadata_problem: Option<String>,
    /// No installation record exists at all. Unlike `metadata_problem`, this is
    /// not a defect: every file may still match the embedded copy. It matters
    /// because a successful installation would create the record.
    pub(crate) record_missing: bool,
    /// Set when a previous installation left its staging directory behind, so
    /// the mod directory is known to be in an incomplete state.
    pub(crate) interrupted: bool,
}

/// Counts by classification, for display and for choosing the overall state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct InstallCounts {
    pub(crate) current: usize,
    pub(crate) missing: usize,
    pub(crate) outdated: usize,
    pub(crate) modified: usize,
    pub(crate) unknown: usize,
}

impl InstallCounts {
    pub(crate) fn total(&self) -> usize {
        self.current + self.missing + self.outdated + self.modified + self.unknown
    }
}

impl InstallInventory {
    pub(crate) fn counts(&self) -> InstallCounts {
        let mut counts = InstallCounts::default();
        for file in &self.files {
            match file.classification {
                FileClassification::Current => counts.current += 1,
                FileClassification::Missing => counts.missing += 1,
                FileClassification::OutdatedAndUnmodified => counts.outdated += 1,
                FileClassification::Modified => counts.modified += 1,
                FileClassification::UnknownProvenance => counts.unknown += 1,
            }
        }
        counts
    }

    /// Paths that would be replaced without evidence they match anything
    /// DFCompanion wrote.
    pub(crate) fn unverified_paths(&self) -> Vec<&str> {
        self.files
            .iter()
            .filter(|file| !file.classification.is_replaceable_without_confirmation())
            .map(|file| file.relative_path.as_str())
            .collect()
    }

    /// The state to show for these files.
    ///
    /// The order of these checks is what distinguishes the states:
    ///
    /// * `Modified` wins over everything, because the user has to decide
    ///   something before any other description is useful.
    /// * `Current` means every managed file matches the embedded copy, so the
    ///   installation is usable even if it was never recorded.
    /// * `NotInstalled` means nothing is installed and no record claims
    ///   otherwise, so DFCompanion has never been installed here.
    /// * `UpdateAvailable` means a complete-enough installation that this build
    ///   has newer content for.
    /// * `RepairNeeded` means the only problem is files missing from an
    ///   otherwise matching installation, such as after a partial copy.
    pub(crate) fn state(&self) -> InstallState {
        let counts = self.counts();
        if counts.modified + counts.unknown > 0 {
            return InstallState::Modified;
        }
        if counts.current == counts.total() {
            // Content matches. This is decided on content alone, so an
            // installation whose record is missing or unusable still counts as
            // current: the scripts work as they are, and a later installation
            // writes a fresh record without replacing any Lua file. No action
            // is offered here, so a damaged record stays damaged until then.
            return InstallState::Current;
        }
        if counts.missing == counts.total() {
            return InstallState::NotInstalled;
        }
        if counts.outdated > 0 {
            return InstallState::UpdateAvailable;
        }
        InstallState::RepairNeeded
    }
}

/// The overall installation state, as shown in the interface.
///
/// Only one of these is shown at a time; the running bridge has its own
/// independent status, because a correct installation and a correct running
/// bridge are different facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum InstallState {
    /// DFHack is not connected, so nothing can be determined.
    Unavailable,
    /// Connected, but the installation has not been examined yet.
    Unknown,
    /// No DFCompanion Lua files are installed.
    NotInstalled,
    /// Every managed file matches this build.
    Current,
    /// Installed files could be replaced by newer ones.
    UpdateAvailable,
    /// Files are missing from an installation whose present files match.
    RepairNeeded,
    /// Files were changed after installation, or their provenance is unknown,
    /// so replacing them needs explicit confirmation.
    Modified,
    /// An installation is in progress.
    Installing,
    /// The last attempt failed. `message` explains why.
    Failed { message: String },
    /// Files are installed and this build's content is on disk, but the running
    /// game has not loaded it. Restarting Dwarf Fortress is the reliable fix.
    RestartRequired { message: String },
}

impl InstallState {
    /// A stable, machine-readable name for the state, used for the data
    /// attributes the stylesheet and scripts key off. The visible wording lives
    /// in [`InstallState::label`].
    pub(crate) fn key(&self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
            Self::NotInstalled => "not-installed",
            Self::Current => "current",
            Self::UpdateAvailable => "update-available",
            Self::RepairNeeded => "repair-needed",
            Self::Modified => "modified",
            Self::Installing => "installing",
            Self::Failed { .. } => "failed",
            Self::RestartRequired { .. } => "restart-required",
        }
    }
}

/// The action the interface should offer for a state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstallAction {
    /// Copy the distribution into an installation that has none.
    Install,
    /// Replace outdated files with newer ones.
    Update,
    /// Restore missing files without changing content that already matches.
    Repair,
    /// Try the last operation again after a failure.
    Retry,
}

impl InstallAction {
    /// The identifier this action is submitted under. It is part of the
    /// interface's wire format, so it must stay stable.
    pub(crate) fn key(&self) -> &'static str {
        match self {
            Self::Install => "install",
            Self::Update => "update",
            Self::Repair => "repair",
            Self::Retry => "retry",
        }
    }

    /// The button text for this action. Each one names the operation rather
    /// than saying "OK", because the difference between repairing and
    /// overwriting is what the user is deciding.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Install => "Install scripts",
            Self::Update => "Update scripts",
            Self::Repair => "Restore missing files",
            Self::Retry => "Try again",
        }
    }

    /// Reads an action back from [`InstallAction::key`]. An unknown key means
    /// the page that submitted it is older than the running server, which is a
    /// request to reject rather than to interpret.
    pub(crate) fn parse(key: &str) -> Option<Self> {
        match key {
            "install" => Some(Self::Install),
            "update" => Some(Self::Update),
            "repair" => Some(Self::Repair),
            "retry" => Some(Self::Retry),
            _ => None,
        }
    }
}

impl InstallState {
    /// Whether the installation needs the user's attention: it is not current
    /// and not one of the transient or disconnected states. RestartRequired is
    /// actionable even though it has no install button to offer.
    pub(crate) fn is_actionable(&self) -> bool {
        !matches!(
            self,
            Self::Unavailable | Self::Unknown | Self::Installing | Self::Current
        )
    }

    pub(crate) fn action(&self) -> Option<InstallAction> {
        match self {
            Self::Unknown | Self::Installing | Self::Unavailable => None,
            Self::NotInstalled => Some(InstallAction::Install),
            Self::Current => None,
            Self::UpdateAvailable => Some(InstallAction::Update),
            Self::RepairNeeded => Some(InstallAction::Repair),
            Self::Modified => Some(InstallAction::Update),
            Self::Failed { .. } => Some(InstallAction::Retry),
            Self::RestartRequired { .. } => None,
        }
    }

    pub(crate) fn label(&self) -> &'static str {
        match self {
            Self::Unavailable => "Not connected",
            Self::Unknown => "Not checked",
            Self::NotInstalled => "Scripts not installed",
            Self::Current => "Scripts up to date",
            Self::UpdateAvailable => "Script update available",
            Self::RepairNeeded => "Script files missing",
            Self::Modified => "Scripts modified",
            Self::Installing => "Installing scripts",
            Self::Failed { .. } => "Script installation failed",
            Self::RestartRequired { .. } => "Restart Dwarf Fortress",
        }
    }

    /// A sentence explaining the state, including what the user should expect.
    pub(crate) fn explanation(&self) -> String {
        match self {
            Self::Unavailable => {
                "Dwarf Fortress is not connected, so the script installation cannot be checked. \
                 DFCompanion keeps working; the check resumes when it reconnects."
                    .to_owned()
            }
            Self::Unknown => {
                "The connected Dwarf Fortress installation has not been checked yet.".to_owned()
            }
            Self::NotInstalled => {
                "DFCompanion's DFHack scripts are not installed, so the companion cannot read \
                 the game yet. Installing them does not change your saves or any DFHack settings."
                    .to_owned()
            }
            Self::Current => {
                "The installed DFHack scripts match this version of DFCompanion.".to_owned()
            }
            Self::UpdateAvailable => {
                "This version of DFCompanion ships newer DFHack scripts than the installed ones."
                    .to_owned()
            }
            Self::RepairNeeded => {
                "Some installed DFHack script files are missing. Restoring them leaves the \
                 remaining files alone."
                    .to_owned()
            }
            Self::Modified => {
                "Some installed script files do not match either this version of DFCompanion or \
                 what it last installed, so they may have been edited. Replacing them needs your \
                 explicit confirmation."
                    .to_owned()
            }
            Self::Installing => "Writing DFCompanion's DFHack scripts.".to_owned(),
            Self::Failed { message } => {
                format!("The script installation could not be completed or checked: {message}")
            }
            Self::RestartRequired { message } => format!(
                "The scripts are installed, but the running game is not using them. {message} \
                 Restart Dwarf Fortress to finish."
            ),
        }
    }
}

/// Examines a mod directory and classifies every managed file.
pub(crate) fn inspect(mod_dir: &Path) -> Result<InstallInventory, String> {
    let (recorded, metadata_problem) = match metadata::load(mod_dir) {
        Ok(Some(metadata)) => (Some(metadata), None),
        Ok(None) => (None, None),
        Err(problem) => (None, Some(problem.message().to_owned())),
    };
    let metadata_usable = recorded.is_some();
    let record_missing = recorded.is_none() && metadata_problem.is_none();

    let mut files = Vec::with_capacity(lua_dist::files().len());
    for file in lua_dist::files() {
        let relative = validate_relative_path(file.relative_path())?;
        let installed = read_optional(&mod_dir.join(&relative))?;
        let classification = match installed {
            None => FileClassification::Missing,
            Some(bytes) => {
                if bytes == file.bytes() {
                    FileClassification::Current
                } else if metadata_usable
                    && recorded
                        .as_ref()
                        .and_then(|metadata| metadata.recorded_hash(file.relative_path()))
                        .is_some_and(|hash| hash == lua_dist::sha256_hex(&bytes))
                {
                    FileClassification::OutdatedAndUnmodified
                } else if metadata_usable {
                    FileClassification::Modified
                } else {
                    FileClassification::UnknownProvenance
                }
            }
        };
        files.push(FileStatus {
            relative_path: file.relative_path().to_owned(),
            classification,
        });
    }

    let obsolete = recorded
        .as_ref()
        .map(recorded_files_absent_from_build)
        .unwrap_or_default();

    Ok(InstallInventory {
        mod_dir: mod_dir.to_path_buf(),
        files,
        obsolete,
        metadata_problem,
        record_missing,
        interrupted: mod_dir.join(STAGING_DIR).exists(),
    })
}

fn read_optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(metadata::describe_write_failure("read", path, &error)),
    }
}

/// What an installation wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InstallOutcome {
    pub(crate) mod_dir: PathBuf,
    pub(crate) written: usize,
    pub(crate) unchanged: usize,
    /// Files that belong to an older distribution and were left in place.
    pub(crate) obsolete: Vec<String>,
}

/// Options for [`apply`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ApplyOptions {
    /// Set only after the user has accepted the loss of files that could not be
    /// attributed to a previous DFCompanion installation.
    pub(crate) overwrite_confirmed: bool,
}

/// Writes the embedded distribution into `mod_dir`.
///
/// The sequence is chosen so that every failure leaves a state the user can
/// understand and act on:
///
/// 1. Examine the current contents and refuse to continue when files would be
///    replaced without evidence that DFCompanion wrote them.
/// 2. Write every file that needs changing into a staging directory. Until this
///    succeeds, no managed file has been touched.
/// 3. Move staged files into place. A failure here leaves some files updated and
///    the staging directory in place, which `inspect` reports as interrupted.
/// 4. Record the installation. Until this succeeds, the installation is
///    reported as not recorded.
/// 5. Remove the staging directory.
///
/// An earlier staging directory is discarded first, so repeating a failed
/// installation is always safe.
pub(crate) fn apply(mod_dir: &Path, options: ApplyOptions) -> Result<InstallOutcome, String> {
    let inventory = inspect(mod_dir)?;
    let blocked = inventory.unverified_paths();
    if !blocked.is_empty() && !options.overwrite_confirmed {
        return Err(format!(
            "{} installed file(s) would be replaced without knowing where they came from: {}. \
             Confirm replacing them to continue.",
            blocked.len(),
            summarize(&blocked)
        ));
    }

    std::fs::create_dir_all(mod_dir)
        .map_err(|error| metadata::describe_write_failure("create", mod_dir, &error))?;

    let staging = mod_dir.join(STAGING_DIR);
    remove_dir_if_present(&staging)?;

    let mut staged = Vec::new();
    for file in lua_dist::files() {
        let relative = validate_relative_path(file.relative_path())?;
        let destination = mod_dir.join(&relative);
        let classification = inventory
            .files
            .iter()
            .find(|entry| entry.relative_path == file.relative_path())
            .map(|entry| entry.classification)
            .unwrap_or(FileClassification::Missing);
        if classification == FileClassification::Current {
            continue;
        }
        if destination.is_dir() {
            return Err(format!(
                "'{}' already exists as a directory, so the script cannot be installed.",
                destination.display()
            ));
        }
        let staged_path = staging.join(&relative);
        if let Some(parent) = staged_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| metadata::describe_write_failure("create", parent, &error))?;
        }
        std::fs::write(&staged_path, file.bytes())
            .map_err(|error| metadata::describe_write_failure("create", &staged_path, &error))?;
        staged.push((staged_path, destination, relative));
    }

    let written = staged.len();
    for (moved, (staged_path, destination, _)) in staged.iter().enumerate() {
        if let Some(parent) = destination.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| metadata::describe_write_failure("create", parent, &error))?;
        }
        if let Err(error) = std::fs::rename(staged_path, destination) {
            return Err(format!(
                "{} of {written} script file(s) were replaced before this failed. {} \
                 The installation did not complete; run it again to finish or to restore the \
                 original files.",
                moved,
                metadata::describe_write_failure("replace", destination, &error)
            ));
        }
    }

    metadata::save(mod_dir, &InstallMetadata::for_embedded_set())?;
    remove_dir_if_present(&staging)?;

    debug_assert!(
        staged
            .iter()
            .all(|(staged_path, _, _)| !staged_path.exists()),
        "every staged file was moved out of the staging directory"
    );

    Ok(InstallOutcome {
        mod_dir: mod_dir.to_path_buf(),
        written,
        unchanged: inventory.counts().current,
        obsolete: inventory.obsolete,
    })
}

fn summarize(paths: &[&str]) -> String {
    const MAXIMUM: usize = 3;
    let shown: Vec<&str> = paths.iter().take(MAXIMUM).copied().collect();
    if paths.len() > MAXIMUM {
        format!("{}, and {} more", shown.join(", "), paths.len() - MAXIMUM)
    } else {
        shown.join(", ")
    }
}

fn remove_dir_if_present(path: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(metadata::describe_write_failure("remove", path, &error)),
    }
}

/// Files recorded by an installation that this build no longer ships, for
/// reporting to the user.
pub(crate) fn recorded_files_absent_from_build(metadata: &InstallMetadata) -> Vec<String> {
    let bundled: BTreeSet<&str> = lua_dist::files()
        .iter()
        .map(|file| file.relative_path())
        .collect();
    metadata
        .files
        .iter()
        .filter(|file| !bundled.contains(file.path.as_str()))
        .map(|file| file.path.clone())
        .collect()
}

#[cfg(test)]
mod tests;
