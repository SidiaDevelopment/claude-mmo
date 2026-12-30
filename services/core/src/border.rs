//! The line between this core and the cores of the areas next to it.
//!
//! The simulation only knows this trait. What goes over the line is the simulation's own
//! business: it packs and unpacks the payloads itself. The service gives it a line over gRPC,
//! tests give it one in memory.

use std::sync::{Arc, Mutex, MutexGuard};

/// A line to the cores of the other areas of the same map. Used from the simulation thread only;
/// neither call may block.
pub trait BorderPort: Send {
    /// Hands a payload to the core of this area. It arrives in order, or not at all when that
    /// core is not reachable.
    fn send(&mut self, to_area: u8, payload: Vec<u8>);
    /// Everything that arrived since the last call, in order per sender, as (from area, payload).
    fn drain(&mut self) -> Vec<(u8, Vec<u8>)>;
    /// Whether the core of this area is reachable right now.
    fn reachable(&self, area: u8) -> bool;
}

/// Lines between the areas 0 to `areas - 1` inside one process, for tests: the port at index `n`
/// is the one of area `n`. What one area sends, another finds at its next `drain`. Dropping a
/// port is that core going down: it is no longer reachable and frames to it are lost.
pub fn memory_borders(areas: u8) -> Vec<Box<dyn BorderPort>> {
    let inboxes: Vec<Arc<Mutex<Option<Frames>>>> = (0..areas)
        .map(|_| Arc::new(Mutex::new(Some(Vec::new()))))
        .collect();
    (0..areas)
        .map(|area| {
            Box::new(MemoryBorder {
                area,
                inboxes: inboxes.clone(),
            }) as Box<dyn BorderPort>
        })
        .collect()
}

type Frames = Vec<(u8, Vec<u8>)>;

struct MemoryBorder {
    area: u8,
    /// What waits for each area; None once its port is gone.
    inboxes: Vec<Arc<Mutex<Option<Frames>>>>,
}

impl MemoryBorder {
    fn inbox(&self, area: u8) -> Option<MutexGuard<'_, Option<Frames>>> {
        let inbox = self.inboxes.get(usize::from(area))?;
        Some(inbox.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl BorderPort for MemoryBorder {
    fn send(&mut self, to_area: u8, payload: Vec<u8>) {
        if to_area == self.area {
            return;
        }
        if let Some(mut inbox) = self.inbox(to_area) {
            if let Some(frames) = inbox.as_mut() {
                frames.push((self.area, payload));
            }
        }
    }

    fn drain(&mut self) -> Vec<(u8, Vec<u8>)> {
        self.inbox(self.area)
            .and_then(|mut inbox| inbox.as_mut().map(std::mem::take))
            .unwrap_or_default()
    }

    fn reachable(&self, area: u8) -> bool {
        area != self.area && self.inbox(area).is_some_and(|inbox| inbox.is_some())
    }
}

impl Drop for MemoryBorder {
    fn drop(&mut self) {
        if let Some(mut inbox) = self.inbox(self.area) {
            *inbox = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::memory_borders;

    #[test]
    fn frames_arrive_in_order_and_only_where_they_were_sent() {
        let mut ports = memory_borders(3);
        ports[0].send(1, vec![1]);
        ports[2].send(1, vec![9]);
        ports[0].send(1, vec![2]);
        let from_zero: Vec<_> = ports[1]
            .drain()
            .into_iter()
            .filter(|(from, _)| *from == 0)
            .collect();
        assert_eq!(from_zero, vec![(0, vec![1]), (0, vec![2])]);
        assert!(ports[1].drain().is_empty());
        assert!(ports[2].drain().is_empty());
    }

    #[test]
    fn a_dropped_port_is_not_reachable_and_nothing_breaks() {
        let mut ports = memory_borders(2);
        assert!(ports[0].reachable(1));
        assert!(!ports[0].reachable(0) && !ports[0].reachable(7));
        ports.pop();
        assert!(!ports[0].reachable(1));
        ports[0].send(1, vec![1]);
        ports[0].send(200, vec![1]);
    }
}
