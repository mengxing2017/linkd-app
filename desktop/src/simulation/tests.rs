use super::*;
use linkd_session_core::{CapabilityState, Reason};

fn connect(sim: &mut Simulation) {
    sim.submit("192.0.2.10").unwrap();
    sim.act(Action::Step);
    sim.act(Action::ConfirmPairing);
    assert_eq!(sim.snapshot().phase, Phase::AwaitingPairing);
    sim.act(Action::Step);
    assert_eq!(sim.snapshot().phase, Phase::Connecting);
    sim.act(Action::Step);
    assert_eq!(sim.snapshot().phase, Phase::Connected);
}

fn mirror(sim: &mut Simulation) -> Frame {
    sim.act(Action::RequestMirror);
    assert!(sim.frame().is_none());
    sim.act(Action::Step);
    assert!(sim.frame().is_none());
    sim.act(Action::Step);
    sim.frame().unwrap()
}

#[test]
fn initializes_without_effects_and_rejects_bad_addresses() {
    let mut sim = Simulation::default();
    assert_eq!(sim.submit("localhost"), Err(SubmitError::InvalidAddress));
    assert_eq!(sim.snapshot().phase, Phase::Idle);
    assert!(!sim.has_pending());
    assert!(sim.frame().is_none());
}

#[test]
fn stopping_a_preview_keeps_session_and_clears_frames() {
    let mut sim = Simulation::default();
    connect(&mut sim);
    let session = sim.snapshot().session;
    let old = mirror(&mut sim);
    sim.act(Action::NextFrame);
    assert_eq!(sim.frame().unwrap().number, 2);
    sim.act(Action::StopWatching);
    assert!(sim.frame().is_none());
    assert_eq!(sim.snapshot().session, session);
    let fresh = mirror(&mut sim);
    assert_ne!(fresh.grant, old.grant);
    sim.act(Action::ReplayOldFrame);
    assert_eq!(sim.frame(), Some(fresh));
    sim.act(Action::PeerDisconnect);
    assert_eq!(
        sim.snapshot().failure.unwrap().reason,
        Reason::PeerDisconnected
    );
    assert!(sim.frame().is_none());
    assert!(!sim.has_pending());
    sim.act(Action::Disconnect);
    sim.act(Action::ReplayOldFrame);
    assert_eq!(sim.snapshot().phase, Phase::Idle);
    assert!(sim.frame().is_none());
}

#[test]
fn timeout_and_retries_do_not_replay_queued_callbacks() {
    let mut sim = Simulation::default();
    sim.submit("::1").unwrap();
    sim.act(Action::Timeout);
    assert_eq!(sim.snapshot().failure.unwrap().reason, Reason::TimedOut);
    assert!(!sim.has_pending());
    sim.submit("::1").unwrap();
    sim.act(Action::Step);
    sim.act(Action::Step);
    sim.act(Action::ConfirmPairing);
    assert_eq!(sim.snapshot().phase, Phase::Connecting);
    sim.act(Action::ReplayOldAttempt);
    assert_eq!(sim.snapshot().phase, Phase::Connecting);
    sim.act(Action::Step);
    assert_eq!(sim.snapshot().phase, Phase::Connected);
    sim.act(Action::RequestMirror);
    sim.shutdown();
    assert!(!sim.has_pending());
    assert_eq!(sim.snapshot(), Snapshot::default());
}

#[test]
fn scripted_failures_preserve_the_right_boundary() {
    for (scenario, reason) in [
        (Scenario::SignalUnreachable, Reason::SignalUnreachable),
        (Scenario::PairingDenied, Reason::PairingDenied),
        (Scenario::TransportUnavailable, Reason::TransportUnavailable),
        (Scenario::PermissionDenied, Reason::PermissionDenied),
        (Scenario::MediaUnavailable, Reason::CapabilityUnavailable),
    ] {
        let mut sim = Simulation::default();
        sim.select(scenario);
        sim.submit("192.0.2.10").unwrap();
        sim.act(Action::Step);
        sim.act(Action::ConfirmPairing);
        sim.act(Action::Step);
        sim.act(Action::Step);
        sim.act(Action::RequestMirror);
        sim.act(Action::Step);
        sim.act(Action::Step);
        assert_eq!(sim.snapshot().failure.unwrap().reason, reason);
        assert_eq!(
            sim.snapshot().capability(Capability::Mirror),
            CapabilityState::Off
        );
        assert!(sim.frame().is_none());
        assert!(!sim.has_pending());
    }
}

#[test]
fn stopping_before_consent_removes_the_pending_callback() {
    let mut sim = Simulation::default();
    connect(&mut sim);
    sim.act(Action::RequestMirror);
    sim.act(Action::StopWatching);
    assert!(!sim.has_pending());
    sim.act(Action::Step);
    assert_eq!(
        sim.snapshot().capability(Capability::Mirror),
        CapabilityState::Off
    );
    assert!(sim.frame().is_none());
}

#[test]
fn shutdown_discards_an_active_preview_and_is_idempotent() {
    let mut sim = Simulation::default();
    connect(&mut sim);
    mirror(&mut sim);
    sim.shutdown();
    sim.shutdown();
    sim.act(Action::ReplayOldFrame);
    assert_eq!(sim.snapshot(), Snapshot::default());
    assert!(sim.frame().is_none());
    assert!(!sim.has_pending());
}
