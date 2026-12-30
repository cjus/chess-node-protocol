//! The bridge passes the protocol's own conformance sessions, with the example engine behind it.

use std::path::Path;
use std::time::Duration;

use cnp_conformance::runner::{Outcome, capabilities, missing, run_session};
use cnp_conformance::session;

/// The bridge, serving `engine`.
fn bridge(engine: &[&str]) -> Vec<String> {
    [&[env!("CARGO_BIN_EXE_cnp-uci"), "--"], engine]
        .concat()
        .iter()
        .map(|word| word.to_string())
        .collect()
}

#[test]
fn every_session_that_applies_passes() {
    let command = bridge(&[env!("CARGO_BIN_EXE_uci-example-engine")]);
    let conformance = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance");
    let sessions = session::load(&[conformance]).unwrap();
    let offered = capabilities(&command, Duration::from_secs(10)).unwrap();
    for name in [
        "clock", "progress", "multipv", "ponder", "chess960", "strength",
    ] {
        assert!(offered.contains(&format!("engine.{name}")), "{offered:?}");
    }
    let mut passed = 0;
    for session in &sessions {
        if missing(session, &offered).is_empty() {
            assert_eq!(
                run_session(session, &command),
                Outcome::Passed,
                "{}",
                session.name
            );
            passed += 1;
        }
    }
    // Lifecycle's, and the engine sessions the example engine's options allow.
    assert!(passed >= 30, "only {passed} sessions applied");
}

#[test]
fn a_program_that_is_no_engine_is_no_node() {
    // It answers CNP, not UCI: the bridge itself, asked to be an engine, only prints its usage.
    let command = bridge(&[env!("CARGO_BIN_EXE_cnp-uci")]);
    assert!(capabilities(&command, Duration::from_secs(10)).is_err());
    let command = bridge(&["/nowhere/at/all"]);
    assert!(capabilities(&command, Duration::from_secs(10)).is_err());
}
