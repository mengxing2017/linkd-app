use linkd_session_core::{
    AttemptId, Capability, CapabilityState, Coordinator, Effect, Event, Failure, Grant, Phase,
    Reason, SessionId, SubmitError,
};

fn submit(core: &mut Coordinator) -> AttemptId {
    let Effect::Resolve(attempt, _) = core.submit_target("192.0.2.42").unwrap() else {
        panic!("expected a resolve effect");
    };
    attempt
}

fn connect(core: &mut Coordinator) -> (AttemptId, SessionId) {
    let attempt = submit(core);
    assert_eq!(
        core.report(Event::TargetResolved(attempt)),
        Some(Effect::Pair(attempt))
    );
    assert_eq!(core.report(Event::RemotePairing(attempt, true)), None);
    assert_eq!(
        core.respond_to_pairing(attempt, true),
        Some(Effect::Connect(attempt))
    );
    core.report(Event::TransportReady(attempt));
    (attempt, core.snapshot().session.unwrap())
}

fn request(core: &mut Coordinator, session: SessionId, capability: Capability) -> Grant {
    let Some(Effect::RequestConsent(grant)) = core.request_capability(session, capability) else {
        panic!("expected a consent request");
    };
    grant
}

fn activate(core: &mut Coordinator, grant: Grant) {
    assert_eq!(
        core.report(Event::Consent(grant, true)),
        Some(Effect::Start(grant))
    );
    core.report(Event::CapabilityReady(grant));
}

const CAPABILITIES: [Capability; 3] =
    [Capability::Mirror, Capability::Input, Capability::Clipboard];

#[test]
fn only_a_single_ip_literal_can_create_an_attempt() {
    let mut core = Coordinator::default();
    for address in [
        "",
        "localhost",
        "192.0.2.4/24",
        "192.0.2.4:80",
        "[::1]:80",
        "::1,::2",
    ] {
        assert_eq!(
            core.submit_target(address),
            Err(SubmitError::InvalidAddress)
        );
        assert_eq!(core.snapshot().phase, Phase::Idle);
    }
    let Effect::Resolve(_, address) = core.submit_target(" 2001:db8::1 ").unwrap() else {
        panic!("expected IPv6 resolve");
    };
    assert!(address.is_ipv6());
    assert_eq!(core.submit_target("192.0.2.4"), Err(SubmitError::Busy));
}

#[test]
fn both_confirmations_and_transport_are_required_in_either_order() {
    for local_first in [true, false] {
        let mut core = Coordinator::default();
        let attempt = submit(&mut core);
        core.report(Event::TargetResolved(attempt));
        let first = if local_first {
            core.respond_to_pairing(attempt, true)
        } else {
            core.report(Event::RemotePairing(attempt, true))
        };
        assert_eq!(first, None);
        core.report(Event::TransportReady(attempt));
        assert_eq!(core.snapshot().phase, Phase::AwaitingPairing);
        let second = if local_first {
            core.report(Event::RemotePairing(attempt, true))
        } else {
            core.respond_to_pairing(attempt, true)
        };
        assert_eq!(second, Some(Effect::Connect(attempt)));
        assert!(core.snapshot().session.is_none());
        core.report(Event::TransportReady(attempt));
        assert_eq!(core.snapshot().phase, Phase::Connected);
        for capability in CAPABILITIES {
            assert_eq!(core.snapshot().capability(capability), CapabilityState::Off);
        }
    }
}

#[test]
fn cancel_closes_once_and_previous_attempt_events_never_affect_a_retry() {
    let mut core = Coordinator::default();
    let old = submit(&mut core);
    core.report(Event::TargetResolved(old));
    assert_eq!(core.cancel_attempt(old), Some(Effect::Close(old)));
    assert_eq!(core.cancel_attempt(old), None);
    assert_eq!(core.submit_target("192.0.2.4"), Err(SubmitError::Busy));
    core.report(Event::Closed(old));
    assert_eq!(
        core.snapshot().failure,
        Some(Failure {
            phase: Phase::AwaitingPairing,
            reason: Reason::Cancelled
        })
    );
    let fresh = submit(&mut core);
    assert_ne!(old, fresh);
    core.report(Event::TargetResolved(fresh));
    let expected = core.snapshot();
    for event in [
        Event::RemotePairing(old, true),
        Event::TransportReady(old),
        Event::Timeout(old),
        Event::Closed(old),
    ] {
        assert_eq!(core.report(event), None);
        assert_eq!(core.snapshot(), expected);
    }
}

#[test]
fn reports_specific_failures_without_automatic_retry() {
    for (phase, reason) in [
        (Phase::ResolvingTarget, Reason::SignalUnreachable),
        (Phase::AwaitingPairing, Reason::PairingDenied),
        (Phase::Connecting, Reason::TransportUnavailable),
        (Phase::Connecting, Reason::TimedOut),
    ] {
        let mut core = Coordinator::default();
        let attempt = submit(&mut core);
        if phase != Phase::ResolvingTarget {
            core.report(Event::TargetResolved(attempt));
        }
        if phase == Phase::Connecting {
            core.respond_to_pairing(attempt, true);
            core.report(Event::RemotePairing(attempt, true));
        }
        let event = match reason {
            Reason::SignalUnreachable => Event::TargetUnreachable(attempt),
            Reason::PairingDenied => Event::RemotePairing(attempt, false),
            Reason::TransportUnavailable => Event::TransportFailed(attempt),
            Reason::TimedOut => Event::Timeout(attempt),
            _ => unreachable!(),
        };
        assert_eq!(core.report(event), Some(Effect::Close(attempt)));
        core.report(Event::Closed(attempt));
        assert_eq!(core.snapshot().phase, Phase::Idle);
        assert_eq!(core.snapshot().failure, Some(Failure { phase, reason }));
    }
}

#[test]
fn grants_are_independent_and_old_frames_cannot_revive_a_grant() {
    let mut core = Coordinator::default();
    let (attempt, session) = connect(&mut core);
    let mirror = request(&mut core, session, Capability::Mirror);
    assert!(!core.accepts_mirror_frame(mirror));
    core.report(Event::CapabilityReady(mirror));
    assert!(!core.accepts_mirror_frame(mirror));
    activate(&mut core, mirror);
    assert!(core.accepts_mirror_frame(mirror));
    for capability in [Capability::Input, Capability::Clipboard] {
        let grant = request(&mut core, session, capability);
        activate(&mut core, grant);
    }
    assert_eq!(core.revoke_capability(mirror), Some(Effect::Stop(mirror)));
    assert_eq!(core.revoke_capability(mirror), None);
    assert_eq!(core.snapshot().session, Some(session));
    for capability in [Capability::Input, Capability::Clipboard] {
        assert!(matches!(
            core.snapshot().capability(capability),
            CapabilityState::Active(_)
        ));
    }
    let fresh = request(&mut core, session, Capability::Mirror);
    activate(&mut core, fresh);
    assert_ne!(mirror, fresh);
    assert!(!core.accepts_mirror_frame(mirror));
    assert!(core.accepts_mirror_frame(fresh));
    assert_eq!(core.disconnect(session), Some(Effect::Close(attempt)));
    assert_eq!(core.snapshot().phase, Phase::Closing);
    assert_eq!(core.disconnect(session), None);
    assert!(!core.accepts_mirror_frame(fresh));
    for capability in CAPABILITIES {
        assert_eq!(core.snapshot().capability(capability), CapabilityState::Off);
    }
    core.report(Event::Closed(attempt));
    let (_, fresh_session) = connect(&mut core);
    assert_ne!(session, fresh_session);
    assert_eq!(core.report(Event::PeerDisconnected(session)), None);
    assert!(!core.accepts_mirror_frame(fresh));
}

#[test]
fn permission_and_start_failures_leave_the_connection_up() {
    let mut core = Coordinator::default();
    let (_, session) = connect(&mut core);
    let denied = request(&mut core, session, Capability::Mirror);
    assert_eq!(
        core.report(Event::Consent(denied, false)),
        Some(Effect::Stop(denied))
    );
    assert_eq!(
        core.snapshot().failure.unwrap().reason,
        Reason::PermissionDenied
    );
    let failed = request(&mut core, session, Capability::Mirror);
    core.report(Event::Consent(failed, true));
    assert_eq!(
        core.report(Event::CapabilityFailed(failed)),
        Some(Effect::Stop(failed))
    );
    assert_eq!(
        core.snapshot().failure.unwrap().reason,
        Reason::CapabilityUnavailable
    );
    assert_eq!(core.snapshot().session, Some(session));
}
