use std::collections::VecDeque;

use linkd_session_core::{
    Capability, Coordinator, Effect, Event, Grant, Phase, Snapshot, SubmitError,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Scenario {
    #[default]
    HappyPath,
    SignalUnreachable,
    PairingDenied,
    TransportUnavailable,
    PermissionDenied,
    MediaUnavailable,
}

impl Scenario {
    pub const ALL: [Self; 6] = [
        Self::HappyPath,
        Self::SignalUnreachable,
        Self::PairingDenied,
        Self::TransportUnavailable,
        Self::PermissionDenied,
        Self::MediaUnavailable,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::HappyPath => "正常流程",
            Self::SignalUnreachable => "信令不可达",
            Self::PairingDenied => "对端拒绝",
            Self::TransportUnavailable => "业务通道失败",
            Self::PermissionDenied => "镜像权限拒绝",
            Self::MediaUnavailable => "镜像启动失败",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Action {
    Step,
    ConfirmPairing,
    RejectPairing,
    Cancel,
    Timeout,
    RequestMirror,
    StopWatching,
    Disconnect,
    PeerDisconnect,
    NextFrame,
    ReplayOldAttempt,
    ReplayOldFrame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub grant: Grant,
    pub number: u64,
}

#[derive(Default)]
pub struct Simulation {
    core: Coordinator,
    scenario: Scenario,
    pending: VecDeque<Event>,
    frame: Option<Frame>,
    old_attempt: Option<Event>,
    old_frame: Option<Frame>,
}

impl Simulation {
    pub fn snapshot(&self) -> Snapshot {
        self.core.snapshot()
    }

    pub fn scenario(&self) -> Scenario {
        self.scenario
    }

    pub fn select(&mut self, scenario: Scenario) {
        if self.snapshot().phase == Phase::Idle {
            self.scenario = scenario;
        }
    }

    pub fn submit(&mut self, input: &str) -> Result<(), SubmitError> {
        let effect = self.core.submit_target(input)?;
        self.deliver(effect);
        Ok(())
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn has_old_attempt(&self) -> bool {
        self.old_attempt.is_some()
    }

    pub fn has_old_frame(&self) -> bool {
        self.old_frame.is_some()
    }

    pub fn frame(&self) -> Option<Frame> {
        self.frame
    }

    pub fn act(&mut self, action: Action) {
        let state = self.snapshot();
        let mirror = state.capability(Capability::Mirror).grant();
        let effect = match action {
            Action::Step => {
                if let Some(event) = self.pending.pop_front() {
                    self.receive(event);
                }
                None
            }
            Action::ConfirmPairing | Action::RejectPairing => state.attempt.and_then(|attempt| {
                self.core
                    .respond_to_pairing(attempt, matches!(action, Action::ConfirmPairing))
            }),
            Action::Cancel => state
                .attempt
                .and_then(|attempt| self.core.cancel_attempt(attempt)),
            Action::Timeout => state
                .attempt
                .and_then(|attempt| self.core.report(Event::Timeout(attempt))),
            Action::RequestMirror => state
                .session
                .and_then(|session| self.core.request_capability(session, Capability::Mirror)),
            Action::StopWatching => mirror.and_then(|grant| self.core.revoke_capability(grant)),
            Action::Disconnect => state
                .session
                .and_then(|session| self.core.disconnect(session)),
            Action::PeerDisconnect => state
                .session
                .and_then(|session| self.core.report(Event::PeerDisconnected(session))),
            Action::NextFrame => {
                if let Some(frame) = self.frame {
                    self.present(Frame {
                        number: frame.number.saturating_add(1),
                        ..frame
                    });
                }
                None
            }
            Action::ReplayOldAttempt => {
                if let Some(event) = self.old_attempt {
                    self.receive(event);
                }
                None
            }
            Action::ReplayOldFrame => {
                if let Some(frame) = self.old_frame {
                    self.present(frame);
                }
                None
            }
        };
        if let Some(effect) = effect {
            self.deliver(effect);
        }
    }

    pub fn shutdown(&mut self) {
        if self.snapshot().session.is_some() {
            self.act(Action::Disconnect);
        } else {
            self.act(Action::Cancel);
        }
        self.pending.clear();
        self.frame = None;
        self.old_attempt = None;
        self.old_frame = None;
    }

    fn receive(&mut self, event: Event) {
        if let Some(effect) = self.core.report(event) {
            self.deliver(effect);
        }
        if let Event::CapabilityReady(grant) = event
            && !self.frame.is_some_and(|frame| frame.grant == grant)
        {
            self.present(Frame { grant, number: 1 });
        }
    }

    fn present(&mut self, frame: Frame) {
        if self.core.accepts_mirror_frame(frame.grant) {
            self.frame = Some(frame);
        }
    }

    fn deliver(&mut self, effect: Effect) {
        let event = match effect {
            Effect::Resolve(attempt, _) if self.scenario == Scenario::SignalUnreachable => {
                Event::TargetUnreachable(attempt)
            }
            Effect::Resolve(attempt, _) => Event::TargetResolved(attempt),
            Effect::Pair(attempt) => {
                Event::RemotePairing(attempt, self.scenario != Scenario::PairingDenied)
            }
            Effect::Connect(attempt) if self.scenario == Scenario::TransportUnavailable => {
                Event::TransportFailed(attempt)
            }
            Effect::Connect(attempt) => Event::TransportReady(attempt),
            Effect::RequestConsent(grant) => {
                Event::Consent(grant, self.scenario != Scenario::PermissionDenied)
            }
            Effect::Start(grant) if self.scenario == Scenario::MediaUnavailable => {
                Event::CapabilityFailed(grant)
            }
            Effect::Start(grant) => Event::CapabilityReady(grant),
            Effect::Stop(grant) => {
                self.pending.retain(|event| !matches!(event, Event::Consent(ticket, _) | Event::CapabilityReady(ticket) | Event::CapabilityFailed(ticket) if *ticket == grant));
                if self.frame.is_some_and(|frame| frame.grant == grant) {
                    self.old_frame = self.frame.take();
                }
                return;
            }
            Effect::Close(attempt) => {
                self.pending.clear();
                if let Some(frame) = self.frame.take() {
                    self.old_frame = Some(frame);
                }
                self.old_attempt = Some(Event::TransportReady(attempt));
                self.core.report(Event::Closed(attempt));
                return;
            }
        };
        self.pending.push_back(event);
    }
}

#[cfg(test)]
mod tests;
