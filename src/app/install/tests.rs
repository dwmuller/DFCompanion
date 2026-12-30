//! Tests for the installation coordinator.
//!
//! The coordinator is exercised through a fake [`InstallHost`] backed by a
//! temporary directory, so each test runs the same code path as the
//! application without needing a running game or DFHack.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::*;
use crate::lua_install::test_support::TestDir;
use crate::lua_install::{FileClassification, FileStatus};

fn environment() -> GameEnvironment {
    GameEnvironment {
        install_dir: Some(PathBuf::from(r"C:\Dwarf Fortress")),
        dfhack_version: Some("53.18-r1".to_owned()),
        df_version: Some("53.18".to_owned()),
        ..GameEnvironment::default()
    }
}

/// An inventory holding one file per classification given.
fn inventory_with(classifications: &[FileClassification]) -> InstallInventory {
    InstallInventory {
        mod_dir: PathBuf::from(r"C:\Dwarf Fortress\mods\dfcompanion"),
        files: classifications
            .iter()
            .enumerate()
            .map(|(index, &classification)| FileStatus {
                relative_path: format!("scripts_modinstalled/file{index}.lua"),
                classification,
            })
            .collect(),
        ..InstallInventory::default()
    }
}

fn current_inventory() -> InstallInventory {
    inventory_with(&[FileClassification::Current, FileClassification::Current])
}

fn outcome(written: usize, unchanged: usize, obsolete: &[&str]) -> InstallOutcome {
    InstallOutcome {
        mod_dir: PathBuf::from(r"C:\Dwarf Fortress\mods\dfcompanion"),
        written,
        unchanged,
        obsolete: obsolete.iter().map(|path| (*path).to_owned()).collect(),
    }
}

// --- combining the file inventory with the running bridge ---

#[test]
fn should_report_current_when_files_match_and_the_bridge_is_compatible() {
    assert_eq!(
        combine_state(&current_inventory(), &BridgeCompatibility::Compatible),
        InstallState::Current
    );
}

#[test]
fn should_report_current_when_files_match_and_the_bridge_could_not_be_checked() {
    assert_eq!(
        combine_state(&current_inventory(), &BridgeCompatibility::Unknown),
        InstallState::Current
    );
}

#[test]
fn should_report_restart_required_when_files_match_but_the_bridge_never_loaded() {
    let state = combine_state(&current_inventory(), &BridgeCompatibility::Missing);
    assert!(
        matches!(state, InstallState::RestartRequired { .. }),
        "{state:?}"
    );
}

#[test]
fn should_report_restart_required_when_files_match_but_the_running_bridge_is_incompatible() {
    let bridge = BridgeCompatibility::Incompatible {
        detail: "protocol 0".to_owned(),
    };
    match combine_state(&current_inventory(), &bridge) {
        InstallState::RestartRequired { message } => {
            assert!(message.contains("protocol 0"), "message was {message}");
        }
        other => panic!("expected restart required, got {other:?}"),
    }
}

#[test]
fn should_report_the_file_state_when_the_files_are_not_current() {
    let inventory = inventory_with(&[
        FileClassification::Current,
        FileClassification::Missing,
        FileClassification::Missing,
    ]);
    assert_eq!(
        combine_state(&inventory, &BridgeCompatibility::Compatible),
        InstallState::RepairNeeded
    );
}

// --- describing what an installation wrote ---

#[test]
fn should_describe_a_write_including_record_repairs_and_obsolete_files() {
    assert_eq!(
        describe_write(&outcome(0, 0, &[]), &InstallInventory::default()),
        "No script files needed changing."
    );
    let description = describe_write(
        &outcome(3, 12, &["scripts_modinstalled/old.lua"]),
        &InstallInventory::default(),
    );
    assert!(description.contains("Wrote 3 script file(s)"));
    assert!(description.contains("12 already matched"));
    assert!(description.contains("1 file(s) left over"));
    let plan = InstallInventory {
        record_missing: true,
        ..InstallInventory::default()
    };
    assert!(describe_write(&outcome(0, 15, &[]), &plan).contains("Created the installation record"));
}

// --- fake host and fixture ---

struct Recorded {
    kind: DisplayMessageKind,
    text: String,
}

struct FakeBridge {
    present: bool,
    protocol_version: u32,
    lifecycle_registered: bool,
}

struct FakeHost {
    install_dir: PathBuf,
    mod_dir: PathBuf,
    reported_install_dir: Mutex<Option<PathBuf>>,
    bridge: Mutex<FakeBridge>,
    paused: AtomicBool,
    /// Simulates the spending safeguard keeping AI paused even after a resume
    /// request.
    resume_blocked: AtomicBool,
    discovery_calls: AtomicUsize,
    notifications: Mutex<Vec<Recorded>>,
}

impl FakeHost {
    fn set_bridge_present(&self, present: bool) {
        self.bridge.lock().unwrap().present = present;
    }

    /// Changes the paused flag directly, as a manual pause or resume would.
    fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }

    fn block_resume(&self) {
        self.resume_blocked.store(true, Ordering::Relaxed);
    }

    fn report_install_dir(&self, path: Option<PathBuf>) {
        *self.reported_install_dir.lock().unwrap() = path;
    }

    fn notifications(&self) -> Vec<Recorded> {
        self.notifications
            .lock()
            .unwrap()
            .iter()
            .map(|entry| Recorded {
                kind: entry.kind,
                text: entry.text.clone(),
            })
            .collect()
    }
}

impl InstallHost for FakeHost {
    fn run_snippet(&self, _what: &str, code: &str) -> Result<String, String> {
        if code.contains("DFC_DISCOVERY_BEGIN") {
            self.discovery_calls.fetch_add(1, Ordering::Relaxed);
            let install_dir = self
                .reported_install_dir
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| self.install_dir.clone());
            let scripts_dir = self.mod_dir.join("scripts_modinstalled");
            let report = serde_json::json!({
                "df_path": install_dir.display().to_string(),
                "script_paths": [scripts_dir.display().to_string()],
            });
            return Ok(format!(
                "console noise\nDFC_DISCOVERY_BEGIN{report}DFC_DISCOVERY_END\n"
            ));
        }
        if code.contains("DFC_BRIDGE_BEGIN") {
            let bridge = self.bridge.lock().unwrap();
            if !bridge.present {
                return Ok("DFC_BRIDGE_BEGIN{\"present\":false}DFC_BRIDGE_END".to_owned());
            }
            let module_path = self
                .mod_dir
                .join("scripts_modinstalled")
                .join("internal")
                .join("dfcompanion")
                .join("rpc.dfcompanion.lua");
            let info = serde_json::json!({
                "protocol_version": bridge.protocol_version,
                "module_path": module_path.display().to_string(),
                "lifecycle_registered": bridge.lifecycle_registered,
                "mod_version": "0.1.0",
                "loaded_set_hash": lua_dist::bundled_set_hash(),
            });
            let payload = serde_json::json!({"present": true, "info": info});
            return Ok(format!(
                "console noise\nDFC_BRIDGE_BEGIN{payload}DFC_BRIDGE_END\n"
            ));
        }
        Err("unexpected Lua snippet".to_owned())
    }

    fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    fn pause(&self) {
        self.set_paused(true);
    }

    fn resume_processing(&self) -> bool {
        if self.resume_blocked.load(Ordering::Relaxed) {
            false
        } else {
            self.set_paused(false);
            true
        }
    }

    fn notify(&self, kind: DisplayMessageKind, text: &str) {
        self.notifications.lock().unwrap().push(Recorded {
            kind,
            text: text.to_owned(),
        });
    }
}

struct Fixture {
    _dir: TestDir,
    coordinator: InstallCoordinator,
    host: FakeHost,
    mod_dir: PathBuf,
}

impl Fixture {
    fn new(name: &str, installed_current: bool) -> Self {
        let dir = TestDir::new(name);
        let install_dir = dir.path().to_path_buf();
        std::fs::create_dir_all(install_dir.join("data")).expect("data directory is created");
        std::fs::create_dir_all(install_dir.join("save")).expect("save directory is created");
        let mod_dir = install_dir.join("mods").join("dfcompanion");
        if installed_current {
            apply(&mod_dir, ApplyOptions::default()).expect("a fresh installation succeeds");
        }
        let host = FakeHost {
            install_dir,
            mod_dir: mod_dir.clone(),
            reported_install_dir: Mutex::new(None),
            bridge: Mutex::new(FakeBridge {
                present: installed_current,
                protocol_version: lua_bridge::EXPECTED_BRIDGE_PROTOCOL_VERSION,
                lifecycle_registered: true,
            }),
            paused: AtomicBool::new(false),
            resume_blocked: AtomicBool::new(false),
            discovery_calls: AtomicUsize::new(0),
            notifications: Mutex::new(Vec::new()),
        };
        Self {
            _dir: dir,
            coordinator: InstallCoordinator::new(false),
            host,
            mod_dir,
        }
    }

    fn detect(&self) {
        self.coordinator
            .handle(InstallRequest::Reachability { reachable: true }, &self.host);
    }

    fn disconnect(&self) {
        self.coordinator.handle(
            InstallRequest::Reachability { reachable: false },
            &self.host,
        );
    }

    fn user_check(&self) {
        self.coordinator
            .handle(InstallRequest::UserCheck, &self.host);
    }

    fn accept(&self, overwrite_confirmed: bool) {
        self.coordinator.handle(
            InstallRequest::Accept {
                overwrite_confirmed,
            },
            &self.host,
        );
    }

    fn dismiss(&self) {
        self.coordinator.handle(InstallRequest::Dismiss, &self.host);
    }

    fn status(&self) -> InstallStatus {
        self.coordinator.status()
    }

    fn paused(&self) -> bool {
        self.host.is_paused()
    }
}

// --- detection, pausing and resuming ---

#[test]
fn should_pause_ai_when_detecting_an_installation_that_is_not_current() {
    let fixture = Fixture::new("not-current", false);

    fixture.detect();

    let status = fixture.status();
    assert_eq!(status.state, InstallState::NotInstalled);
    assert!(status.prompt, "the dialog should be offered");
    assert!(fixture.paused(), "an unconfirmed installation pauses AI");
    assert!(fixture
        .host
        .notifications()
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Warning
            && entry.text.contains("AI processing paused")));
}

#[test]
fn should_not_pause_ai_when_the_installed_scripts_are_current() {
    let fixture = Fixture::new("current", true);

    fixture.detect();

    let status = fixture.status();
    assert_eq!(status.state, InstallState::Current);
    assert!(!status.prompt);
    assert!(!fixture.paused());
    assert!(fixture.host.notifications().is_empty());
}

#[test]
fn should_not_pause_again_after_the_user_resumed_manually() {
    let fixture = Fixture::new("manual-resume", false);
    fixture.detect();
    assert!(fixture.paused());
    fixture.host.set_paused(false);

    fixture.user_check();

    assert_eq!(fixture.status().state, InstallState::NotInstalled);
    assert!(!fixture.paused(), "a manual resume is not overridden");
}

#[test]
fn should_examine_once_per_connection_and_again_after_reconnection() {
    let fixture = Fixture::new("once-per-connection", false);

    fixture.detect();
    fixture.detect();
    assert_eq!(fixture.host.discovery_calls.load(Ordering::Relaxed), 1);
    fixture.dismiss();
    assert!(!fixture.status().prompt);

    fixture.disconnect();
    assert_eq!(fixture.status().state, InstallState::Unavailable);
    fixture.detect();

    assert_eq!(fixture.host.discovery_calls.load(Ordering::Relaxed), 2);
    assert!(
        fixture.status().prompt,
        "a new connection offers the dialog again"
    );
    assert_eq!(fixture.status().state, InstallState::NotInstalled);
}

#[test]
fn should_require_a_restart_after_installing_and_resume_once_the_restarted_game_is_current() {
    let fixture = Fixture::new("install-restart", false);
    fixture.detect();
    assert!(fixture.paused());

    fixture.accept(false);

    let status = fixture.status();
    assert!(
        matches!(status.state, InstallState::RestartRequired { .. }),
        "writing files requires a restart, got {:?}",
        status.state
    );
    assert!(
        fixture.paused(),
        "AI stays paused until the game loads them"
    );
    assert!(
        status.files.is_empty(),
        "details must reflect the files just written, not the pre-install list"
    );
    assert_eq!(
        status.counts.map(|counts| counts.current),
        Some(lua_dist::files().len())
    );
    assert!(fixture
        .host
        .notifications()
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Status
            && entry.text.contains("Wrote")
            && entry.text.contains("Restart Dwarf Fortress")));

    // Re-examining on the same connection cannot see what the running game
    // loaded; the pending restart must survive the check.
    fixture.user_check();
    assert!(
        matches!(fixture.status().state, InstallState::RestartRequired { .. }),
        "a check before restarting must not declare the installation current"
    );
    assert!(fixture.paused());

    fixture.disconnect();
    fixture.host.set_bridge_present(true);
    fixture.detect();

    assert_eq!(fixture.status().state, InstallState::Current);
    assert!(!fixture.paused(), "the check resumes what it paused");
    assert!(fixture
        .host
        .notifications()
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Status
            && entry.text.contains("AI processing resumed")));
}

#[test]
fn should_require_confirmation_before_replacing_a_locally_modified_file() {
    let fixture = Fixture::new("modified", true);
    let modified = fixture.mod_dir.join("info.txt");
    std::fs::write(&modified, "locally edited").expect("the installed file is modified");
    fixture.detect();
    let status = fixture.status();
    assert_eq!(status.state, InstallState::Modified);
    assert!(status.requires_confirmation());
    assert!(fixture.paused());

    fixture.accept(false);
    assert!(matches!(
        fixture.status().state,
        InstallState::Failed { .. }
    ));
    assert_eq!(
        std::fs::read_to_string(&modified).expect("the modified file still exists"),
        "locally edited"
    );

    fixture.accept(true);
    let status = fixture.status();
    assert!(
        matches!(status.state, InstallState::RestartRequired { .. }),
        "replacing edited code the running game may have loaded requires a restart, got {:?}",
        status.state
    );
    assert!(fixture.paused());
    assert!(status.files.is_empty());
    assert!(fixture
        .host
        .notifications()
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Status
            && entry.text.contains("Restart Dwarf Fortress")));

    // Restarting the game clears the pending restart once the installed files
    // and loaded bridge agree.
    fixture.disconnect();
    fixture.detect();
    assert_eq!(fixture.status().state, InstallState::Current);
    assert!(!fixture.paused());
    let expected = std::str::from_utf8(
        lua_dist::find("info.txt")
            .expect("info.txt is embedded")
            .bytes(),
    )
    .expect("info.txt is UTF-8");
    assert_eq!(
        std::fs::read_to_string(&modified).expect("the modified file was replaced"),
        expected
    );
}

#[test]
fn should_report_success_and_resume_when_the_install_matches_the_running_bridge() {
    let fixture = Fixture::new("install-already-loaded", false);
    // The anomalous case: the mod directory was deleted while DF kept the
    // scripts loaded. Restoring the same set needs no restart.
    fixture.host.set_bridge_present(true);
    fixture.detect();
    assert_eq!(fixture.status().state, InstallState::NotInstalled);
    assert!(fixture.paused());

    fixture.accept(false);

    let status = fixture.status();
    assert_eq!(status.state, InstallState::Current);
    assert!(!status.prompt);
    assert!(status.files.is_empty());
    assert!(!fixture.paused());
    let notifications = fixture.host.notifications();
    assert!(notifications
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Status
            && entry.text.contains("Wrote")
            && entry.text.contains("already using")));
    assert!(notifications
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Status
            && entry.text.contains("AI processing resumed")));
}

#[test]
fn should_not_claim_ai_resumed_when_the_spending_safeguard_blocks_resuming() {
    let fixture = Fixture::new("resume-blocked", false);
    fixture.host.set_bridge_present(true);
    fixture.detect();
    assert!(fixture.paused());
    fixture.host.block_resume();

    fixture.accept(false);

    assert_eq!(fixture.status().state, InstallState::Current);
    assert!(fixture.paused(), "the safeguard keeps AI paused");
    let notifications = fixture.host.notifications();
    assert!(
        notifications
            .iter()
            .all(|entry| !entry.text.contains("AI processing resumed")),
        "a blocked resume must not be reported as resumed"
    );
    assert!(notifications
        .iter()
        .any(|entry| entry.kind == DisplayMessageKind::Status
            && entry.text.contains("up to date")
            && entry.text.contains("spending safeguard")));
}

#[test]
fn should_keep_a_failed_examination_visible_until_the_next_check() {
    let fixture = Fixture::new("failed-check", false);
    fixture
        .host
        .report_install_dir(Some(PathBuf::from(r"C:\does-not-exist\Dwarf Fortress")));
    fixture.detect();
    let status = fixture.status();
    assert!(
        matches!(status.state, InstallState::Failed { .. }),
        "{:?}",
        status.state
    );
    assert!(status.problem.is_some());
    assert!(fixture.paused());

    // Repeating the reachability report on the same connection does not erase
    // the failure or re-run the check.
    fixture.detect();
    assert!(matches!(
        fixture.status().state,
        InstallState::Failed { .. }
    ));
    assert_eq!(fixture.host.discovery_calls.load(Ordering::Relaxed), 1);

    fixture.host.report_install_dir(None);
    fixture.user_check();
    assert_eq!(fixture.status().state, InstallState::NotInstalled);
}

// --- the snapshot the interface renders ---

#[test]
fn should_list_only_files_that_need_attention_and_require_confirmation_for_changes() {
    let coordinator = InstallCoordinator::new(false);
    let inventory = inventory_with(&[
        FileClassification::Current,
        FileClassification::Missing,
        FileClassification::Modified,
    ]);
    {
        let mut inner = coordinator.inner.lock().unwrap();
        inner.state = inventory.state();
        inner.environment = Some(environment());
        inner.inventory = Some(inventory);
    }
    let status = coordinator.status();
    let paths: Vec<&str> = status.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        vec![
            "scripts_modinstalled/file1.lua",
            "scripts_modinstalled/file2.lua"
        ]
    );
    assert!(status.requires_confirmation());
    assert_eq!(
        status.target.as_deref(),
        Some(r"C:\Dwarf Fortress\mods\dfcompanion")
    );
    assert_eq!(status.version, lua_dist::DFC_VERSION);
}

#[test]
fn should_report_a_snapshot_without_offering_it_when_read_only() {
    let fixture_dir = TestDir::new("read-only");
    let coordinator = InstallCoordinator::new(true);
    let host = FakeHost {
        install_dir: fixture_dir.path().to_path_buf(),
        mod_dir: fixture_dir.path().join("mods").join("dfcompanion"),
        reported_install_dir: Mutex::new(None),
        bridge: Mutex::new(FakeBridge {
            present: false,
            protocol_version: lua_bridge::EXPECTED_BRIDGE_PROTOCOL_VERSION,
            lifecycle_registered: true,
        }),
        paused: AtomicBool::new(false),
        resume_blocked: AtomicBool::new(false),
        discovery_calls: AtomicUsize::new(0),
        notifications: Mutex::new(Vec::new()),
    };
    std::fs::create_dir_all(host.install_dir.join("data")).unwrap();
    std::fs::create_dir_all(host.install_dir.join("save")).unwrap();
    coordinator.handle(InstallRequest::Reachability { reachable: true }, &host);
    let status = coordinator.status();
    assert!(status.read_only);
    assert_eq!(status.state, InstallState::NotInstalled);
    assert!(status.is_visible());
    assert!(
        !status.prompt,
        "read-only instances must not offer to write"
    );
}
