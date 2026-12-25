#[derive(Clone, Copy)]
pub enum Source {
    Synthetic,
    #[allow(
        dead_code,
        reason = "no platform capture backend is enabled before visual validation"
    )]
    LocalCapture,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Selecting,
    WaitingForFrame,
    Previewing,
    Stopping,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(
    dead_code,
    reason = "only exercised by the selection fixture until a platform backend is enabled"
)]
pub enum Selection {
    Confirmed,
    Cancelled,
    Denied,
    Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionEffect {
    StartCapture,
    KeepStopped,
    Ignore,
}

#[derive(Default)]
pub struct Lifecycle {
    generation: u64,
    phase: Phase,
}

impl Lifecycle {
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn begin(&mut self, source: Source) -> Option<u64> {
        if self.phase != Phase::Idle {
            return None;
        }
        self.generation = self.generation.checked_add(1)?;
        self.phase = match source {
            Source::Synthetic => Phase::WaitingForFrame,
            Source::LocalCapture => Phase::Selecting,
        };
        Some(self.generation)
    }

    #[allow(dead_code, reason = "reserved for the validated platform selector")]
    pub fn resolve_selection(&mut self, run: u64, result: Selection) -> SelectionEffect {
        if self.generation != run || self.phase != Phase::Selecting {
            return SelectionEffect::Ignore;
        }
        match result {
            Selection::Confirmed => {
                self.phase = Phase::WaitingForFrame;
                SelectionEffect::StartCapture
            }
            Selection::Cancelled | Selection::Denied | Selection::Unsupported => {
                self.phase = Phase::Idle;
                SelectionEffect::KeepStopped
            }
        }
    }

    pub fn accepts_frames(&self, run: u64) -> bool {
        self.generation == run && matches!(self.phase, Phase::WaitingForFrame | Phase::Previewing)
    }

    pub fn submitted_frame(&mut self, run: u64) -> bool {
        if !self.accepts_frames(run) {
            return false;
        }
        self.phase = Phase::Previewing;
        true
    }

    pub fn stop(&mut self, run: u64) -> bool {
        if self.generation != run || matches!(self.phase, Phase::Idle | Phase::Stopping) {
            return false;
        }
        self.phase = Phase::Stopping;
        true
    }

    pub fn finish(&mut self, run: u64) -> bool {
        if self.generation != run || matches!(self.phase, Phase::Idle | Phase::Selecting) {
            return false;
        }
        self.phase = Phase::Idle;
        true
    }
}
