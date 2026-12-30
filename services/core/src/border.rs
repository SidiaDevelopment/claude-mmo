//! The line between this core and the cores of the areas next to it.
//!
//! The simulation only knows this trait. What goes over the line is the simulation's own
//! business: it packs and unpacks the payloads itself. The service gives it a line over gRPC,
//! tests give it one in memory.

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
