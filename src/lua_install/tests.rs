//! Tests for installation inspection and replacement.
//!
//! Everything here works in a temporary directory; no game and no DFHack
//! process is involved.

use std::path::PathBuf;

use super::test_support::{read_file, write_file, TestDir};
use super::*;

/// A relative path that exists in the embedded distribution.
fn sample_path() -> &'static str {
    lua_dist::files()
        .first()
        .expect("the distribution is not empty")
        .relative_path()
}

fn sample_bytes() -> &'static [u8] {
    lua_dist::files()
        .first()
        .expect("the distribution is not empty")
        .bytes()
}

fn classification_of(inventory: &InstallInventory, relative_path: &str) -> FileClassification {
    inventory
        .files
        .iter()
        .find(|file| file.relative_path == relative_path)
        .map(|file| file.classification)
        .unwrap_or_else(|| panic!("'{relative_path}' is not a managed file"))
}

/// Writes an installation that exactly matches this build, then returns the
/// directory.
fn install_current(name: &str) -> TestDir {
    let directory = TestDir::new(name);
    apply(directory.path(), ApplyOptions::default()).expect("a fresh installation succeeds");
    directory
}

fn record_with(files: Vec<metadata::RecordedFile>) -> metadata::InstallMetadata {
    metadata::InstallMetadata {
        format_version: metadata::METADATA_FORMAT_VERSION,
        dfc_version: lua_dist::DFC_VERSION.to_owned(),
        bundled_set_hash: lua_dist::bundled_set_hash(),
        installed_at: 0,
        files,
    }
}

fn recorded_for(relative_path: &str, contents: &[u8]) -> metadata::RecordedFile {
    metadata::RecordedFile {
        path: relative_path.to_owned(),
        sha256: lua_dist::sha256_hex(contents),
        size: contents.len() as u64,
    }
}

#[test]
fn should_report_not_installed_when_no_mod_directory_exists() {
    let directory = TestDir::new("not-installed");
    let mod_dir = directory.path().join("mods").join("dfcompanion");

    let inventory = inspect(&mod_dir).expect("inspection succeeds");

    assert_eq!(inventory.state(), InstallState::NotInstalled);
    assert_eq!(inventory.counts().missing, lua_dist::files().len());
    assert!(inventory.unverified_paths().is_empty());
    assert_eq!(inventory.state().action(), Some(InstallAction::Install));
}

#[test]
fn should_report_current_when_every_installed_file_matches_the_build() {
    let directory = install_current("current");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(inventory.state(), InstallState::Current);
    assert_eq!(inventory.counts().current, lua_dist::files().len());
    assert!(inventory.unverified_paths().is_empty());
    assert_eq!(inventory.metadata_problem, None);
}

#[test]
fn should_install_every_embedded_file_with_its_exact_bytes() {
    let directory = TestDir::new("fresh-install");

    let outcome = apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");

    assert_eq!(outcome.written, lua_dist::files().len());
    assert_eq!(outcome.unchanged, 0);
    for file in lua_dist::files() {
        assert_eq!(
            read_file(directory.path(), file.relative_path()),
            file.bytes(),
            "'{}' was installed with different bytes",
            file.relative_path()
        );
    }
}

#[test]
fn should_record_every_installed_file_in_the_metadata() {
    let directory = TestDir::new("recorded");

    apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");

    let metadata = metadata::load(directory.path())
        .expect("metadata is readable")
        .expect("metadata exists after installation");
    assert_eq!(metadata.format_version, metadata::METADATA_FORMAT_VERSION);
    assert_eq!(metadata.dfc_version, lua_dist::DFC_VERSION);
    assert_eq!(metadata.files.len(), lua_dist::files().len());
    for file in lua_dist::files() {
        assert_eq!(
            metadata.recorded_hash(file.relative_path()),
            Some(file.sha256().as_str()),
            "'{}' was not recorded correctly",
            file.relative_path()
        );
    }
}

#[test]
fn should_leave_no_staging_directory_after_a_successful_installation() {
    let directory = install_current("staging-cleared");

    assert!(!directory.path().join(STAGING_DIR).exists());
    let inventory = inspect(directory.path()).expect("inspection succeeds");
    assert!(!inventory.interrupted);
    assert!(metadata::load(directory.path())
        .expect("metadata is readable")
        .is_some());
}

#[test]
fn should_detect_an_interrupted_installation_from_the_staging_directory() {
    let directory = install_current("interrupted");
    std::fs::create_dir_all(directory.path().join(STAGING_DIR)).expect("staging is created");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert!(inventory.interrupted);
}

#[test]
fn should_treat_installed_content_as_current_when_no_metadata_was_recorded() {
    let directory = install_current("metadata-removed");
    std::fs::remove_file(metadata::metadata_path(directory.path())).expect("metadata is removed");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(inventory.state(), InstallState::Current);
    assert_eq!(inventory.metadata_problem, None);
    // The record is missing, so a later installation writes it again even
    // though no Lua file changes.
    assert!(inventory.record_missing);
}

#[test]
fn should_classify_a_recorded_but_stale_file_as_outdated() {
    let directory = TestDir::new("outdated");
    let stale = b"-- an older version of this script\n";
    let relative = sample_path();
    write_file(directory.path(), relative, stale);
    let path = metadata::metadata_path(directory.path());
    std::fs::create_dir_all(path.parent().expect("metadata has a parent"))
        .expect("data directory is created");
    metadata::save(
        directory.path(),
        &record_with(vec![recorded_for(relative, stale)]),
    )
    .expect("metadata is saved");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(
        classification_of(&inventory, relative),
        FileClassification::OutdatedAndUnmodified
    );
    assert_eq!(inventory.state(), InstallState::UpdateAvailable);
    assert_eq!(inventory.state().action(), Some(InstallAction::Update));
    assert!(inventory.unverified_paths().is_empty());
}

#[test]
fn should_classify_an_edited_file_as_modified() {
    let directory = TestDir::new("modified");
    let recorded = b"-- the file DFCompanion installed\n";
    let relative = sample_path();
    write_file(directory.path(), relative, b"-- a user's edit\n");
    let path = metadata::metadata_path(directory.path());
    std::fs::create_dir_all(path.parent().expect("metadata has a parent"))
        .expect("data directory is created");
    metadata::save(
        directory.path(),
        &record_with(vec![recorded_for(relative, recorded)]),
    )
    .expect("metadata is saved");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(
        classification_of(&inventory, relative),
        FileClassification::Modified
    );
    assert_eq!(inventory.state(), InstallState::Modified);
    assert_eq!(inventory.unverified_paths(), vec![relative]);
}

#[test]
fn should_classify_an_unrecorded_differing_file_as_unknown_provenance() {
    let directory = TestDir::new("unknown-provenance");
    let relative = sample_path();
    write_file(directory.path(), relative, b"-- from somewhere else\n");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(
        classification_of(&inventory, relative),
        FileClassification::UnknownProvenance
    );
    assert_eq!(inventory.state(), InstallState::Modified);
    assert_eq!(inventory.unverified_paths(), vec![relative]);
}

#[test]
fn should_treat_metadata_with_an_unknown_format_version_as_untrustworthy() {
    let directory = TestDir::new("bad-format-version");
    let relative = sample_path();
    write_file(directory.path(), relative, b"-- from an unknown version\n");
    let mut metadata = record_with(vec![recorded_for(
        relative,
        b"-- from an unknown version\n",
    )]);
    metadata.format_version = metadata::METADATA_FORMAT_VERSION + 1;
    metadata::save(directory.path(), &metadata).expect("metadata is saved");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert!(inventory.metadata_problem.is_some());
    assert_eq!(
        classification_of(&inventory, relative),
        FileClassification::UnknownProvenance
    );
}

#[test]
fn should_treat_malformed_metadata_as_untrustworthy() {
    let directory = TestDir::new("malformed-metadata");
    let relative = sample_path();
    write_file(directory.path(), relative, b"-- from somewhere else\n");
    write_file(
        directory.path(),
        metadata::METADATA_RELATIVE_PATH,
        b"this: [is not: valid: metadata\n",
    );

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert!(inventory.metadata_problem.is_some());
    assert_eq!(
        classification_of(&inventory, relative),
        FileClassification::UnknownProvenance
    );
}

#[test]
fn should_classify_a_missing_file_in_an_otherwise_current_installation_as_repair() {
    let directory = install_current("repair");
    let absent = sample_path();
    std::fs::remove_file(directory.path().join(absent)).expect("file is removed");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(
        classification_of(&inventory, absent),
        FileClassification::Missing
    );
    assert_eq!(inventory.state(), InstallState::RepairNeeded);
    assert_eq!(inventory.state().action(), Some(InstallAction::Repair));
    assert!(inventory.unverified_paths().is_empty());
}

#[test]
fn should_restore_only_the_missing_files_when_repairing() {
    let directory = install_current("repair-apply");
    let absent = sample_path();
    std::fs::remove_file(directory.path().join(absent)).expect("file is removed");

    let outcome = apply(directory.path(), ApplyOptions::default()).expect("repair succeeds");

    assert_eq!(outcome.written, 1);
    assert_eq!(read_file(directory.path(), absent), sample_bytes());
}

#[test]
fn should_report_obsolete_recorded_files_without_deleting_them() {
    let directory = install_current("obsolete");
    let leftover = "scripts_modinstalled/internal/dfcompanion/removed.lua";
    write_file(directory.path(), leftover, b"-- left over\n");
    let mut metadata = metadata::load(directory.path())
        .expect("metadata is readable")
        .expect("metadata exists");
    metadata
        .files
        .push(recorded_for(leftover, b"-- left over\n"));
    metadata::save(directory.path(), &metadata).expect("metadata is saved");

    let inventory = inspect(directory.path()).expect("inspection succeeds");

    assert_eq!(inventory.obsolete, vec![leftover.to_owned()]);
    let outcome = apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");
    assert_eq!(outcome.obsolete, vec![leftover.to_owned()]);
    assert!(
        directory.path().join(leftover).exists(),
        "an obsolete file is reported but never removed"
    );
}

#[test]
fn should_refuse_to_replace_modified_files_without_confirmation() {
    let directory = TestDir::new("refuse-without-confirmation");
    let relative = sample_path();
    write_file(directory.path(), relative, b"-- a user's edit\n");

    let error = apply(directory.path(), ApplyOptions::default())
        .expect_err("an unconfirmed replacement is refused");

    assert!(error.contains(relative), "unexpected error: {error}");
    assert_eq!(read_file(directory.path(), relative), b"-- a user's edit\n");
}

#[test]
fn should_replace_modified_files_when_confirmation_is_given() {
    let directory = TestDir::new("replace-with-confirmation");
    let relative = sample_path();
    write_file(directory.path(), relative, b"-- a user's edit\n");

    apply(
        directory.path(),
        ApplyOptions {
            overwrite_confirmed: true,
        },
    )
    .expect("a confirmed replacement succeeds");

    assert_eq!(read_file(directory.path(), relative), sample_bytes());
    assert_eq!(
        inspect(directory.path())
            .expect("inspection succeeds")
            .state(),
        InstallState::Current
    );
}

#[test]
fn should_leave_files_untouched_when_the_installation_cannot_be_prepared() {
    let directory = TestDir::new("prepare-failure");
    let blocked = sample_path();
    // A directory where a file belongs makes staging fail, which must happen
    // before any managed file is touched.
    std::fs::create_dir_all(directory.path().join(blocked)).expect("directory is created");

    let error = apply(directory.path(), ApplyOptions::default())
        .expect_err("preparing the installation fails");

    assert!(error.contains(blocked), "unexpected error: {error}");
    let other = lua_dist::files()
        .iter()
        .find(|file| file.relative_path() != blocked)
        .expect("the distribution has more than one file");
    assert!(!directory.path().join(other.relative_path()).exists());
    assert!(directory.path().join(blocked).is_dir());
}

#[test]
fn should_leave_modified_files_untouched_when_staging_fails() {
    let directory = TestDir::new("staging-failure");
    let relative = sample_path();
    let edited = b"-- a user's edit\n";
    write_file(directory.path(), relative, edited);
    let obstacle = lua_dist::files()
        .iter()
        .find(|file| file.relative_path() != relative)
        .expect("the distribution has more than one file");
    std::fs::create_dir_all(directory.path().join(obstacle.relative_path()))
        .expect("directory is created");

    let _ = apply(
        directory.path(),
        ApplyOptions {
            overwrite_confirmed: true,
        },
    );

    assert_eq!(read_file(directory.path(), relative), edited);
}

#[test]
fn should_be_safe_to_install_repeatedly() {
    let directory = install_current("repeated");

    let outcome = apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");

    assert_eq!(outcome.written, 0);
    assert_eq!(outcome.unchanged, lua_dist::files().len());
    assert_eq!(
        inspect(directory.path())
            .expect("inspection succeeds")
            .state(),
        InstallState::Current
    );
}

#[test]
fn should_repair_a_missing_record_without_replacing_files() {
    let directory = install_current("record-repair");
    std::fs::remove_file(metadata::metadata_path(directory.path())).expect("metadata is removed");

    let outcome = apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");

    assert_eq!(outcome.written, 0);
    assert!(metadata::load(directory.path())
        .expect("metadata is readable")
        .is_some());
}

#[test]
fn should_recover_from_an_interrupted_installation() {
    let directory = TestDir::new("recover");
    apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");
    // Simulate a run that staged a file and stopped before replacing it.
    let staged = directory.path().join(STAGING_DIR);
    write_file(&staged, sample_path(), b"-- never moved into place\n");

    let outcome = apply(directory.path(), ApplyOptions::default()).expect("installation succeeds");

    assert_eq!(outcome.written, 0);
    assert!(!staged.exists());
    assert!(
        !inspect(directory.path())
            .expect("inspection succeeds")
            .interrupted
    );
}

#[test]
fn should_reject_relative_paths_that_escape_the_installation_directory() {
    for rejected in [
        "../outside.lua",
        "internal/../../outside.lua",
        "/absolute.lua",
        "C:/windows/system32/evil.lua",
        "C:\\windows\\evil.lua",
        "./here.lua",
        "",
    ] {
        assert!(
            discovery::validate_relative_path(rejected).is_err(),
            "'{rejected}' should not be accepted as a relative path"
        );
    }
}

#[test]
fn should_accept_relative_paths_that_stay_inside_the_installation_directory() {
    let accepted = discovery::validate_relative_path("scripts_modinstalled/internal/x.lua")
        .expect("a normal relative path is accepted");

    assert_eq!(
        accepted,
        PathBuf::from("scripts_modinstalled")
            .join("internal")
            .join("x.lua")
    );
}
