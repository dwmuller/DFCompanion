//! Tests for installation-directory discovery.
//!
//! The probe itself runs inside DFHack and cannot be executed here. These tests
//! cover the Rust side: turning console output into a report, deciding whether
//! the reported directory may be written to, and the failures a user can
//! actually hit (DFHack does not answer, answers partially, or reports a
//! directory that is not a Dwarf Fortress installation).

use std::path::Path;

use serde_json::{json, Value};

use super::*;
use crate::lua_install::test_support::TestDir;

/// Wraps a payload the way the probe prints it, between the markers the parser
/// looks for.
fn probe_line(payload: &str) -> String {
    [DISCOVERY_BEGIN, payload, DISCOVERY_END].concat()
}

/// Wraps a report in the unrelated console output that normally surrounds it.
fn console_output(report: &Value) -> String {
    format!("DFHack 53.18-r1\n{}\n", probe_line(&report.to_string()))
}

/// A report in which every lookup in the probe answered.
fn complete_report(df_path: &Path) -> Value {
    json!({
        "df_path": df_path.to_string_lossy(),
        "hack_path": "E:/DFHack/hack",
        "config_path": "E:/DF/dfhack-config",
        "save_path": "E:/DF/save/region1",
        "dfhack_version": "53.18-r1",
        "df_version": "53.18",
        "fortress_mode": true,
        "site_loaded": true,
        "script_paths": ["E:/DF/mods/dfcompanion/scripts_modinstalled"],
    })
}

/// Creates a directory that passes installation-directory validation.
fn fake_installation(name: &str) -> TestDir {
    let directory = TestDir::new(name);
    std::fs::create_dir_all(directory.path().join("data")).expect("data directory is created");
    std::fs::create_dir_all(directory.path().join("save")).expect("save directory is created");
    directory
}

#[test]
fn should_read_a_report_from_console_output_that_contains_other_output() {
    let output = format!(
        "loading DFHack\ntext the user typed\n{}",
        probe_line(r#"{"df_path":"E:/DF"}"#)
    );
    let report = parse_report(&output).expect("the report is found among other output");
    assert_eq!(report.df_path.as_deref(), Some("E:/DF"));
}

#[test]
fn should_fail_when_the_console_never_reports_the_environment() {
    let error = parse_report("DFHack 53.18-r1\n").expect_err("a missing report is an error");
    assert!(
        error.contains("did not report its environment"),
        "unexpected error: {error}"
    );
}

#[test]
fn should_fail_when_the_environment_report_is_truncated() {
    let output = [DISCOVERY_BEGIN, r#"{"df_path":"E:/DF"}"#].concat();
    let error = parse_report(&output).expect_err("a truncated report is an error");
    assert!(error.contains("truncated"), "unexpected error: {error}");
}

#[test]
fn should_fail_when_the_environment_report_is_not_readable() {
    let error = parse_report(&probe_line("not json")).expect_err("unreadable JSON is an error");
    assert!(
        error.contains("unreadable environment report"),
        "unexpected error: {error}"
    );
}

#[test]
fn should_use_the_markers_that_the_discovery_probe_prints() {
    assert!(
        DISCOVERY_LUA.contains(DISCOVERY_BEGIN) && DISCOVERY_LUA.contains(DISCOVERY_END),
        "the probe must print the markers the parser looks for"
    );
}

#[test]
fn should_tolerate_a_partial_report_when_some_lookups_are_unavailable() {
    let report = parse_report(&probe_line(r#"{"df_path":"E:/DF","fortress_mode":null}"#))
        .expect("a partial report is still usable");
    assert_eq!(report.hack_path, None);
    assert!(report.script_paths.is_empty());
    assert_eq!(report.fortress_mode, None);
}

#[test]
fn should_accept_a_valid_installation_directory() {
    let directory = fake_installation("discovery-valid");
    let report = parse_report(&console_output(&complete_report(directory.path())))
        .expect("the report parses");
    let environment = interpret(report);
    assert_eq!(environment.install_dir.as_deref(), Some(directory.path()));
    assert_eq!(environment.install_dir_problem, None);
    assert_eq!(
        environment.mod_dir(),
        Some(directory.path().join("mods").join("dfcompanion"))
    );
}

#[test]
fn should_accept_the_installation_directory_when_no_fortress_is_loaded() {
    let directory = fake_installation("discovery-no-fortress");
    let mut report = complete_report(directory.path());
    report["fortress_mode"] = json!(false);
    report["site_loaded"] = json!(false);
    report["save_path"] = Value::Null;
    let environment = interpret(parse_report(&console_output(&report)).expect("the report parses"));
    assert_eq!(
        environment.install_dir.as_deref(),
        Some(directory.path()),
        "installing Lua scripts does not require a loaded fortress"
    );
    assert_eq!(environment.fortress_mode, Some(false));
}

#[test]
fn should_accept_an_installation_that_has_saves_but_no_executable() {
    let directory = TestDir::new("discovery-no-exe");
    std::fs::create_dir_all(directory.path().join("data")).expect("data directory is created");
    std::fs::create_dir_all(directory.path().join("save")).expect("save directory is created");
    assert!(validate_install_dir(directory.path()).is_ok());
}

#[test]
fn should_accept_an_installation_that_has_an_executable_but_no_saves() {
    let directory = TestDir::new("discovery-no-saves");
    std::fs::create_dir_all(directory.path().join("data")).expect("data directory is created");
    std::fs::write(directory.path().join("Dwarf Fortress.exe"), b"stub")
        .expect("executable is written");
    assert!(validate_install_dir(directory.path()).is_ok());
}

#[test]
fn should_explain_a_missing_installation_directory_when_dfhack_does_not_report_one() {
    let mut report = complete_report(Path::new("E:/DF"));
    report["df_path"] = Value::Null;
    let environment = interpret(parse_report(&console_output(&report)).expect("the report parses"));
    assert_eq!(environment.install_dir, None);
    assert_eq!(environment.mod_dir(), None);
    assert!(
        environment
            .install_dir_problem
            .as_deref()
            .is_some_and(|problem| problem.contains("did not report")),
        "unexpected problem: {:?}",
        environment.install_dir_problem
    );
}

#[test]
fn should_reject_a_reported_directory_that_does_not_exist() {
    let directory = TestDir::new("discovery-absent");
    let missing = directory.path().join("not-here");
    let environment = interpret(
        parse_report(&console_output(&complete_report(&missing))).expect("the report parses"),
    );
    assert_eq!(environment.install_dir, None);
    assert!(
        environment
            .install_dir_problem
            .as_deref()
            .is_some_and(|problem| problem.contains("not a readable directory")),
        "unexpected problem: {:?}",
        environment.install_dir_problem
    );
}

#[test]
fn should_reject_a_reported_directory_that_is_a_file() {
    let directory = TestDir::new("discovery-file");
    let file = directory.path().join("Dwarf Fortress.exe");
    std::fs::write(&file, b"stub").expect("file is written");
    let environment = interpret(
        parse_report(&console_output(&complete_report(&file))).expect("the report parses"),
    );
    assert_eq!(environment.install_dir, None);
}

#[test]
fn should_reject_a_reported_directory_that_is_not_a_dwarf_fortress_installation() {
    let directory = TestDir::new("discovery-unrelated");
    std::fs::create_dir_all(directory.path().join("elsewhere")).expect("directory is created");
    let environment = interpret(
        parse_report(&console_output(&complete_report(directory.path())))
            .expect("the report parses"),
    );
    assert_eq!(environment.install_dir, None);
    assert!(
        environment
            .install_dir_problem
            .as_deref()
            .is_some_and(|problem| problem.contains("does not look like one")),
        "unexpected problem: {:?}",
        environment.install_dir_problem
    );
}

#[test]
fn should_reject_a_reported_directory_that_is_not_absolute() {
    let error =
        validate_install_dir(Path::new("relative/df")).expect_err("a relative path is not usable");
    assert!(
        error.contains("not an absolute path"),
        "unexpected error: {error}"
    );
}

#[test]
fn should_place_the_mod_inside_the_reported_installation_directory() {
    let install = Path::new("E:/Dwarf Fortress");
    assert_eq!(
        mod_dir_for(install),
        install.join("mods").join("dfcompanion")
    );
}
