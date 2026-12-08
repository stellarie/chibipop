use crate::settings_ipc::{DaemonToClient, PopupShowPayload, PopupUpdatePayload, SettingsIpcServer};
use chibipop::controller::Event;
use chibipop::geom::PhysRect;
use std::time::{Duration, Instant};

const PLACEMENT_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Default, PartialEq)]
enum Delivery {
    #[default]
    Hidden,
    Waiting(Instant),
    Placed,
    Failed,
}

#[derive(Default)]
pub(super) struct PopupPlacement {
    id: u32,
    show: Option<PopupShowPayload>,
    delivery: Delivery,
    controller_request: bool,
}

impl PopupPlacement {
    fn begin(&mut self, now: Instant) {
        self.id = self.id.wrapping_add(1).max(1);
        self.delivery = Delivery::Waiting(now + PLACEMENT_TIMEOUT);
    }

    pub(super) fn present(&mut self, ipc: &SettingsIpcServer, show: PopupShowPayload, controller_request: bool) {
        self.show = Some(show);
        self.controller_request = controller_request;
        self.issue(ipc);
    }

    fn issue(&mut self, ipc: &SettingsIpcServer) {
        self.begin(Instant::now());
        if let Some(show) = &mut self.show {
            show.placement_id = self.id;
        }
        self.send(ipc);
    }

    fn send(&mut self, ipc: &SettingsIpcServer) {
        if let Some(show) = &self.show {
            let msg = DaemonToClient::PopupShow { payload: Box::new(show.clone()) };
            if let Err(e) = ipc.try_send(&msg) {
                self.fail(self.id, &format!("sending show: {e:#}"));
            }
        }
    }

    pub(super) fn connected(&mut self, ipc: &SettingsIpcServer) {
        match self.delivery {
            Delivery::Waiting(_) => self.send(ipc),
            Delivery::Placed => self.issue(ipc),
            _ => {}
        }
    }

    pub(super) fn active(&self) -> bool {
        matches!(self.delivery, Delivery::Waiting(_) | Delivery::Placed)
    }

    pub(super) fn acknowledge(&mut self, id: u32, rect: PhysRect, content_h: i32, view_h: i32) -> Option<Event> {
        if self.id != id || !self.active() { return None; }
        self.delivery = Delivery::Placed;
        Some(if std::mem::take(&mut self.controller_request) {
            Event::PopupPlaced { rect, content_h, view_h }
        } else {
            Event::PopupResized { rect, content_h, view_h }
        })
    }

    pub(super) fn fail(&mut self, id: u32, reason: &str) {
        if self.id == id && self.active() {
            eprintln!("chibipop: popup placement {id} failed: {reason}");
            self.delivery = Delivery::Failed;
        }
    }

    pub(super) fn take_failure(&mut self, now: Instant) -> Option<Event> {
        if matches!(self.delivery, Delivery::Waiting(deadline) if now >= deadline) {
            self.fail(self.id, "timed out waiting for placement");
        }
        if self.delivery != Delivery::Failed { return None; }
        self.delivery = Delivery::Hidden;
        self.show = None;
        Some(if std::mem::take(&mut self.controller_request) {
            Event::PopupPlaceFailed
        } else {
            Event::DismissRequested
        })
    }

    pub(super) fn suspend(&mut self, ipc: &SettingsIpcServer) {
        self.delivery = Delivery::Hidden;
        if let Err(e) = ipc.try_send(&DaemonToClient::PopupHide) {
            eprintln!("chibipop: sending popup hide: {e:#}");
        }
    }

    pub(super) fn resume(&mut self, ipc: &SettingsIpcServer) {
        if self.show.is_some() && self.delivery == Delivery::Hidden {
            self.issue(ipc);
        }
    }

    pub(super) fn dismiss(&mut self, ipc: &SettingsIpcServer) {
        self.show = None;
        self.controller_request = false;
        self.suspend(ipc);
    }

    pub(super) fn update(&mut self, ipc: &SettingsIpcServer, update: PopupUpdatePayload) {
        if let Some(show) = self.show.as_mut() {
            update.apply(show);
            if self.active() {
                if let Err(e) = ipc.try_send(&DaemonToClient::PopupUpdate { payload: update }) {
                    self.fail(self.id, &format!("sending update: {e:#}"));
                }
            }
        }
    }

    pub(super) fn id(&self) -> u32 {
        self.id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_current_measurement_can_complete_a_show() {
        let now = Instant::now();
        let rect = PhysRect { x: 10, y: 20, w: 100, h: 80 };
        let mut placement = PopupPlacement::default();
        placement.begin(now);
        let old = placement.id();
        placement.begin(now);
        placement.controller_request = true;
        let current = placement.id();
        placement.fail(old, "discarded measurement");
        assert_eq!(placement.acknowledge(old, rect, 100, 80), None);
        assert_eq!(placement.acknowledge(current, rect, 100, 80),
            Some(Event::PopupPlaced { rect, content_h: 100, view_h: 80 }));
        assert_eq!(placement.take_failure(now + PLACEMENT_TIMEOUT), None);
        assert_eq!(placement.acknowledge(current, rect, 120, 80),
            Some(Event::PopupResized { rect, content_h: 120, view_h: 80 }));
    }

    #[test]
    fn a_lost_ack_expires_once_and_a_failed_restore_ends_the_chain() {
        let now = Instant::now();
        let mut placement = PopupPlacement::default();
        placement.begin(now);
        placement.controller_request = true;
        assert_eq!(placement.take_failure(now), None);
        assert_eq!(placement.take_failure(now + PLACEMENT_TIMEOUT), Some(Event::PopupPlaceFailed));
        assert!(!placement.active());
        assert_eq!(placement.take_failure(now + PLACEMENT_TIMEOUT), None);
        placement.begin(now + PLACEMENT_TIMEOUT);
        placement.fail(placement.id(), "host disconnected");
        assert_eq!(placement.take_failure(now + PLACEMENT_TIMEOUT), Some(Event::DismissRequested));
    }
}
