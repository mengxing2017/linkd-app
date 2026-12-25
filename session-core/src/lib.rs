use std::net::IpAddr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptId(u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionId(AttemptId);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    ResolvingTarget,
    AwaitingPairing,
    Connecting,
    Connected,
    Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capability {
    Mirror,
    Input,
    Clipboard,
}

impl Capability {
    const fn index(self) -> usize {
        match self {
            Self::Mirror => 0,
            Self::Input => 1,
            Self::Clipboard => 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    pub session: SessionId,
    pub capability: Capability,
    version: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityState {
    #[default]
    Off,
    AwaitingConsent(Grant),
    Starting(Grant),
    Active(Grant),
}

impl CapabilityState {
    pub fn grant(self) -> Option<Grant> {
        match self {
            Self::Off => None,
            Self::AwaitingConsent(grant) | Self::Starting(grant) | Self::Active(grant) => {
                Some(grant)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    SignalUnreachable,
    PairingDenied,
    TransportUnavailable,
    PermissionDenied,
    CapabilityUnavailable,
    TimedOut,
    Cancelled,
    PeerDisconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    pub phase: Phase,
    pub reason: Reason,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Snapshot {
    pub phase: Phase,
    pub target: Option<IpAddr>,
    pub attempt: Option<AttemptId>,
    pub session: Option<SessionId>,
    pub local_confirmed: bool,
    pub remote_confirmed: bool,
    pub failure: Option<Failure>,
    capabilities: [CapabilityState; 3],
}

impl Snapshot {
    pub fn capability(self, capability: Capability) -> CapabilityState {
        self.capabilities[capability.index()]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitError {
    InvalidAddress,
    Busy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Resolve(AttemptId, IpAddr),
    Pair(AttemptId),
    Connect(AttemptId),
    RequestConsent(Grant),
    Start(Grant),
    Stop(Grant),
    Close(AttemptId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    TargetResolved(AttemptId),
    TargetUnreachable(AttemptId),
    RemotePairing(AttemptId, bool),
    TransportReady(AttemptId),
    TransportFailed(AttemptId),
    Timeout(AttemptId),
    Consent(Grant, bool),
    CapabilityReady(Grant),
    CapabilityFailed(Grant),
    PeerDisconnected(SessionId),
    Closed(AttemptId),
}

#[derive(Debug, Default)]
pub struct Coordinator {
    snapshot: Snapshot,
    sequence: u64,
}

impl Coordinator {
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
    }

    pub fn submit_target(&mut self, input: &str) -> Result<Effect, SubmitError> {
        if self.snapshot.phase != Phase::Idle {
            return Err(SubmitError::Busy);
        }
        let target = input
            .trim()
            .parse()
            .map_err(|_| SubmitError::InvalidAddress)?;
        let attempt = AttemptId(self.next_id());
        self.snapshot = Snapshot {
            phase: Phase::ResolvingTarget,
            target: Some(target),
            attempt: Some(attempt),
            ..Snapshot::default()
        };
        Ok(Effect::Resolve(attempt, target))
    }

    pub fn cancel_attempt(&mut self, attempt: AttemptId) -> Option<Effect> {
        if self.waiting(attempt) {
            self.close(Some(Reason::Cancelled))
        } else {
            None
        }
    }

    pub fn respond_to_pairing(&mut self, attempt: AttemptId, approved: bool) -> Option<Effect> {
        if !self.in_phase(attempt, Phase::AwaitingPairing) || self.snapshot.local_confirmed {
            return None;
        }
        if !approved {
            return self.close(Some(Reason::PairingDenied));
        }
        self.snapshot.local_confirmed = true;
        self.connect_after_pairing(attempt)
    }

    pub fn request_capability(
        &mut self,
        session: SessionId,
        capability: Capability,
    ) -> Option<Effect> {
        if self.snapshot.session != Some(session)
            || self.snapshot.capability(capability) != CapabilityState::Off
        {
            return None;
        }
        let grant = Grant {
            session,
            capability,
            version: self.next_id(),
        };
        self.snapshot.failure = None;
        self.set_capability(grant, CapabilityState::AwaitingConsent(grant));
        Some(Effect::RequestConsent(grant))
    }

    pub fn revoke_capability(&mut self, grant: Grant) -> Option<Effect> {
        if self.snapshot.session != Some(grant.session)
            || self.snapshot.capability(grant.capability).grant() != Some(grant)
        {
            return None;
        }
        self.set_capability(grant, CapabilityState::Off);
        Some(Effect::Stop(grant))
    }

    pub fn disconnect(&mut self, session: SessionId) -> Option<Effect> {
        if self.snapshot.session == Some(session) {
            self.close(None)
        } else {
            None
        }
    }

    pub fn accepts_mirror_frame(&self, grant: Grant) -> bool {
        self.snapshot.session == Some(grant.session)
            && self.snapshot.capability(Capability::Mirror) == CapabilityState::Active(grant)
    }

    pub fn report(&mut self, event: Event) -> Option<Effect> {
        match event {
            Event::TargetResolved(attempt) if self.in_phase(attempt, Phase::ResolvingTarget) => {
                self.snapshot.phase = Phase::AwaitingPairing;
                Some(Effect::Pair(attempt))
            }
            Event::TargetUnreachable(attempt) if self.in_phase(attempt, Phase::ResolvingTarget) => {
                self.close(Some(Reason::SignalUnreachable))
            }
            Event::RemotePairing(attempt, approved)
                if self.in_phase(attempt, Phase::AwaitingPairing)
                    && !self.snapshot.remote_confirmed =>
            {
                if !approved {
                    return self.close(Some(Reason::PairingDenied));
                }
                self.snapshot.remote_confirmed = true;
                self.connect_after_pairing(attempt)
            }
            Event::TransportReady(attempt) if self.in_phase(attempt, Phase::Connecting) => {
                self.snapshot.phase = Phase::Connected;
                self.snapshot.session = Some(SessionId(attempt));
                None
            }
            Event::TransportFailed(attempt) if self.in_phase(attempt, Phase::Connecting) => {
                self.close(Some(Reason::TransportUnavailable))
            }
            Event::Timeout(attempt) if self.waiting(attempt) => self.close(Some(Reason::TimedOut)),
            Event::Consent(grant, approved)
                if self.has_capability(grant, CapabilityState::AwaitingConsent(grant)) =>
            {
                if approved {
                    self.set_capability(grant, CapabilityState::Starting(grant));
                    Some(Effect::Start(grant))
                } else {
                    self.fail_capability(grant, Reason::PermissionDenied)
                }
            }
            Event::CapabilityReady(grant)
                if self.has_capability(grant, CapabilityState::Starting(grant)) =>
            {
                self.set_capability(grant, CapabilityState::Active(grant));
                None
            }
            Event::CapabilityFailed(grant)
                if self.has_capability(grant, CapabilityState::Starting(grant))
                    || self.has_capability(grant, CapabilityState::Active(grant)) =>
            {
                self.fail_capability(grant, Reason::CapabilityUnavailable)
            }
            Event::PeerDisconnected(session) if self.snapshot.session == Some(session) => {
                self.close(Some(Reason::PeerDisconnected))
            }
            Event::Closed(attempt) if self.in_phase(attempt, Phase::Closing) => {
                self.snapshot = Snapshot {
                    failure: self.snapshot.failure,
                    ..Snapshot::default()
                };
                None
            }
            _ => None,
        }
    }

    fn next_id(&mut self) -> u64 {
        self.sequence = self
            .sequence
            .checked_add(1)
            .expect("session identifier exhausted");
        self.sequence
    }

    fn in_phase(&self, attempt: AttemptId, phase: Phase) -> bool {
        self.snapshot.attempt == Some(attempt) && self.snapshot.phase == phase
    }

    fn waiting(&self, attempt: AttemptId) -> bool {
        self.snapshot.attempt == Some(attempt)
            && matches!(
                self.snapshot.phase,
                Phase::ResolvingTarget | Phase::AwaitingPairing | Phase::Connecting
            )
    }

    fn connect_after_pairing(&mut self, attempt: AttemptId) -> Option<Effect> {
        if self.snapshot.local_confirmed && self.snapshot.remote_confirmed {
            self.snapshot.phase = Phase::Connecting;
            Some(Effect::Connect(attempt))
        } else {
            None
        }
    }

    fn has_capability(&self, grant: Grant, state: CapabilityState) -> bool {
        self.snapshot.session == Some(grant.session)
            && self.snapshot.capability(grant.capability) == state
    }

    fn set_capability(&mut self, grant: Grant, state: CapabilityState) {
        self.snapshot.capabilities[grant.capability.index()] = state;
    }

    fn fail_capability(&mut self, grant: Grant, reason: Reason) -> Option<Effect> {
        self.snapshot.failure = Some(Failure {
            phase: self.snapshot.phase,
            reason,
        });
        self.revoke_capability(grant)
    }

    fn close(&mut self, reason: Option<Reason>) -> Option<Effect> {
        let attempt = self.snapshot.attempt?;
        self.snapshot = Snapshot {
            phase: Phase::Closing,
            attempt: Some(attempt),
            failure: reason.map(|reason| Failure {
                phase: self.snapshot.phase,
                reason,
            }),
            ..Snapshot::default()
        };
        Some(Effect::Close(attempt))
    }
}
