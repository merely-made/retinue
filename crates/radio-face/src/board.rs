use crate::{
    controller::{Action, Controller, InputEvent, InputProfile, Screen},
    status::{HostSnapshot, LocalStatus, WakeSource},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardState<T> {
    profile: InputProfile,
    controller: Controller,
    local: LocalStatus,
    host: Option<(HostSnapshot, T)>,
}

impl<T: Copy> BoardState<T> {
    pub fn new(profile: InputProfile, local: LocalStatus) -> Self {
        let controller = Controller::default();
        Self {
            profile,
            controller,
            local: LocalStatus {
                display_on: controller.display_on(),
                ..local
            },
            host: None,
        }
    }

    pub const fn profile(&self) -> InputProfile {
        self.profile
    }

    pub fn set_profile(&mut self, profile: InputProfile) {
        self.profile = profile;
    }

    pub const fn controller(&self) -> &Controller {
        &self.controller
    }

    pub const fn local(&self) -> &LocalStatus {
        &self.local
    }

    pub fn host(&self) -> Option<&HostSnapshot> {
        self.host.as_ref().map(|(snapshot, _)| snapshot)
    }

    pub fn screen(&self) -> Screen {
        self.controller.screen(&self.local, self.host())
    }

    pub fn panel_lit(&self) -> bool {
        self.controller.display_on() || self.local.fault.is_some()
    }

    pub fn set_local(&mut self, local: LocalStatus) {
        self.local = local;
        self.local.display_on = self.controller.display_on();
    }

    pub fn set_uptime(&mut self, uptime_secs: u32) {
        self.local.uptime_secs = uptime_secs;
    }

    pub fn set_host(&mut self, snapshot: HostSnapshot, received_at: T) {
        self.host = Some((snapshot, received_at));
    }

    pub fn clear_host(&mut self) {
        self.host = None;
    }

    pub fn expire_host(&mut self, age_secs: impl FnOnce(T) -> u32) -> bool {
        let expired = self
            .host
            .is_some_and(|(snapshot, at)| !snapshot.is_fresh(age_secs(at)));
        if expired {
            self.host = None;
        }
        expired
    }

    pub fn press(&mut self, event: InputEvent) -> Action {
        self.local.last_wake = WakeSource::Button;
        let host = self.host.as_ref().map(|(snapshot, _)| snapshot);
        let action = self
            .controller
            .handle(self.profile, event, &self.local, host);
        self.local.display_on = self.controller.display_on();
        action
    }
}
