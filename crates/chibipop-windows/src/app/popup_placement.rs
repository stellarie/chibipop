use crate::settings_ipc::{
    DaemonToClient, PopupShowPayload, PopupUpdatePayload, SettingsIpcServer,
};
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
struct PopupSlot {
    id: u32,
    show: Option<PopupShowPayload>,
    delivery: Delivery,
    controller_request: bool,
}

impl PopupSlot {
    fn active(&self) -> bool {
        matches!(self.delivery, Delivery::Waiting(_) | Delivery::Placed)
    }
}

/// Tracks multi-depth popup placement lifecycles and timeouts.
#[derive(Default)]
pub(super) struct PopupPlacement {
    next_id: u32,
    slots: Vec<PopupSlot>,
}

impl PopupPlacement {
    fn next_placement_id(&mut self) -> u32 {
        self.next_id = self.next_id.wrapping_add(1).max(1);
        self.next_id
    }

    fn slot_mut(&mut self, depth: usize) -> &mut PopupSlot {
        if self.slots.len() <= depth {
            self.slots.resize_with(depth + 1, PopupSlot::default);
        }
        &mut self.slots[depth]
    }

    fn begin_slot(&mut self, depth: usize, now: Instant) -> u32 {
        let id = self.next_placement_id();
        let slot = self.slot_mut(depth);
        slot.id = id;
        slot.delivery = Delivery::Waiting(now + PLACEMENT_TIMEOUT);
        id
    }

    pub(super) fn present(
        &mut self,
        depth: usize,
        ipc: &SettingsIpcServer,
        show: PopupShowPayload,
        controller_request: bool,
    ) -> Option<Event> {
        {
            let slot = self.slot_mut(depth);
            slot.show = Some(show);
            slot.controller_request = controller_request;
        }
        self.issue_slot(depth, ipc);
        self.take_failure(Instant::now())
    }

    fn issue_slot(&mut self, depth: usize, ipc: &SettingsIpcServer) {
        let id = self.begin_slot(depth, Instant::now());
        if let Some(show) = self.slots[depth].show.as_mut() {
            show.placement_id = id;
        }
        self.send_slot(depth, ipc);
    }

    fn send_slot(&mut self, depth: usize, ipc: &SettingsIpcServer) {
        let Some(slot) = self.slots.get(depth) else {
            return;
        };
        let Some(show) = slot.show.as_ref() else {
            return;
        };
        let id = slot.id;
        let msg = DaemonToClient::PopupShow {
            depth,
            payload: Box::new(show.clone()),
        };
        if let Err(e) = ipc.try_send(&msg) {
            self.fail(depth, id, &format!("sending show: {e:#}"));
        }
    }

    pub(super) fn connected(&mut self, ipc: &SettingsIpcServer) {
        for depth in 0..self.slots.len() {
            match self.slots[depth].delivery {
                Delivery::Waiting(_) => self.send_slot(depth, ipc),
                Delivery::Placed => self.issue_slot(depth, ipc),
                Delivery::Hidden | Delivery::Failed => {}
            }
        }
    }

    pub(super) fn active(&self) -> bool {
        self.slots.iter().any(PopupSlot::active)
    }

    pub(super) fn slot_active(&self, depth: usize) -> bool {
        self.slots.get(depth).is_some_and(PopupSlot::active)
    }

    #[cfg(test)]
    pub(super) fn id(&self, depth: usize) -> u32 {
        self.slots.get(depth).map_or(0, |s| s.id)
    }

    pub(super) fn acknowledge(
        &mut self,
        depth: usize,
        id: u32,
        rect: PhysRect,
        content_h: i32,
        view_h: i32,
    ) -> Option<Event> {
        let slot = self.slots.get_mut(depth)?;
        if slot.id != id || !slot.active() {
            return None;
        }
        slot.delivery = Delivery::Placed;
        Some(if std::mem::take(&mut slot.controller_request) {
            Event::PopupPlaced { rect, content_h, view_h }
        } else {
            Event::PopupResized { rect, content_h, view_h }
        })
    }

    pub(super) fn fail(&mut self, depth: usize, id: u32, reason: &str) {
        let Some(slot) = self.slots.get_mut(depth) else {
            return;
        };
        if slot.id == id && slot.active() {
            eprintln!("chibipop: popup placement {id} (depth {depth}) failed: {reason}");
            slot.delivery = Delivery::Failed;
        }
    }

    pub(super) fn expire_timeouts(&mut self, now: Instant) {
        for depth in 0..self.slots.len() {
            if matches!(self.slots[depth].delivery, Delivery::Waiting(deadline) if now >= deadline) {
                let id = self.slots[depth].id;
                self.fail(depth, id, "timed out waiting for placement");
            }
        }
    }

    pub(super) fn take_failure(&mut self, now: Instant) -> Option<Event> {
        self.expire_timeouts(now);
        let depth = self.slots.iter().rposition(|s| s.delivery == Delivery::Failed)?;
        let controller_request = std::mem::take(&mut self.slots[depth].controller_request);
        self.slots.truncate(depth);
        Some(if controller_request {
            Event::PopupPlaceFailed
        } else {
            Event::DismissRequested
        })
    }

    pub(super) fn hide_from(&mut self, min_depth: usize, ipc: &SettingsIpcServer) {
        self.slots.truncate(min_depth);
        if let Err(e) = ipc.try_send(&DaemonToClient::PopupHideFrom { min_depth }) {
            eprintln!("chibipop: sending popup hide-from {min_depth}: {e:#}");
        }
    }

    pub(super) fn hide_all(&mut self, ipc: &SettingsIpcServer) {
        self.slots.clear();
        if let Err(e) = ipc.try_send(&DaemonToClient::PopupHide) {
            eprintln!("chibipop: sending popup hide: {e:#}");
        }
    }

    pub(super) fn suspend_for_full_display(&mut self, ipc: &SettingsIpcServer) -> anyhow::Result<()> {
        self.mark_hidden();
        ipc.hide_popup_for_capture()
    }

    fn mark_hidden(&mut self) {
        for slot in &mut self.slots {
            slot.delivery = Delivery::Hidden;
        }
    }

    pub(super) fn suspend(&mut self, ipc: &SettingsIpcServer) {
        self.mark_hidden();
        if let Err(e) = ipc.try_send(&DaemonToClient::PopupHide) {
            eprintln!("chibipop: sending popup hide: {e:#}");
        }
    }

    pub(super) fn suspend_for_capture(&mut self, ipc: &SettingsIpcServer) -> anyhow::Result<()> {
        self.mark_hidden();
        ipc.hide_popup_for_capture()
    }

    pub(super) fn resume(&mut self, ipc: &SettingsIpcServer) {
        for depth in 0..self.slots.len() {
            if self.slots[depth].show.is_some() && self.slots[depth].delivery == Delivery::Hidden {
                self.issue_slot(depth, ipc);
            }
        }
    }

    pub(super) fn update(
        &mut self,
        depth: usize,
        ipc: &SettingsIpcServer,
        mut update: PopupUpdatePayload,
    ) -> Option<Event> {
        let slot = self.slots.get_mut(depth)?;
        let show = slot.show.as_mut()?;
        let id = slot.id;
        update.placement_id = id;
        update.apply(show);
        if slot.active() {
            if let Err(e) = ipc.try_send(&DaemonToClient::PopupUpdate { depth, payload: update }) {
                self.fail(depth, id, &format!("sending update: {e:#}"));
                return self.take_failure(Instant::now());
            }
        }
        None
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
        let old = placement.begin_slot(0, now);
        let current = placement.begin_slot(0, now);
        placement.slot_mut(0).controller_request = true;
        placement.fail(0, old, "discarded measurement");
        assert_eq!(placement.acknowledge(0, old, rect, 100, 80), None);
        assert_eq!(
            placement.acknowledge(0, current, rect, 100, 80),
            Some(Event::PopupPlaced { rect, content_h: 100, view_h: 80 })
        );
        assert_eq!(placement.take_failure(now + PLACEMENT_TIMEOUT), None);
        assert_eq!(
            placement.acknowledge(0, current, rect, 120, 80),
            Some(Event::PopupResized { rect, content_h: 120, view_h: 80 })
        );
    }

    #[test]
    fn a_lost_ack_expires_once_and_a_failed_restore_ends_the_chain() {
        let now = Instant::now();
        let mut placement = PopupPlacement::default();
        placement.begin_slot(0, now);
        placement.slot_mut(0).controller_request = true;
        assert_eq!(placement.take_failure(now), None);
        assert_eq!(
            placement.take_failure(now + PLACEMENT_TIMEOUT),
            Some(Event::PopupPlaceFailed)
        );
        assert!(!placement.active());
        assert_eq!(placement.take_failure(now + PLACEMENT_TIMEOUT), None);
        let id = placement.begin_slot(0, now + PLACEMENT_TIMEOUT);
        placement.fail(0, id, "host disconnected");
        assert_eq!(
            placement.take_failure(now + PLACEMENT_TIMEOUT),
            Some(Event::DismissRequested)
        );
    }

    #[test]
    fn multi_depth_hide_from_truncates_children_only() {
        let now = Instant::now();
        let rect = PhysRect { x: 0, y: 0, w: 100, h: 80 };
        let mut placement = PopupPlacement::default();
        let id0 = placement.begin_slot(0, now);
        let id1 = placement.begin_slot(1, now);
        let _id2 = placement.begin_slot(2, now);
        placement.acknowledge(0, id0, rect, 80, 80);
        placement.acknowledge(1, id1, rect, 80, 80);
        placement.slots.truncate(1);
        assert!(placement.slot_active(0));
        assert!(!placement.slot_active(1));
        assert!(!placement.slot_active(2));
        assert_eq!(placement.id(0), id0);
        assert_eq!(placement.id(1), 0);
    }

    #[test]
    fn suspend_and_resume_reissues_all_depths() {
        let now = Instant::now();
        let mut placement = PopupPlacement::default();
        let id0 = placement.begin_slot(0, now);
        let id1 = placement.begin_slot(1, now);
        assert!(placement.active());
        for slot in &mut placement.slots {
            slot.delivery = Delivery::Hidden;
        }
        assert!(!placement.active());
        let new0 = placement.begin_slot(0, now);
        let new1 = placement.begin_slot(1, now);
        assert!(new0 > id1 && new1 > new0 && id1 > id0);
        assert!(placement.slot_active(0));
        assert!(placement.slot_active(1));
    }
}
