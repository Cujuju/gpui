//! Curve memory that a window's dropped paths leave to the paths it paints next.
//!
//! New memory costs more than writing the curves, since the system clears every page of it.

#[cfg(test)]
mod tests;

use crate::PathCurve;
use parking_lot::Mutex;
use std::{collections::VecDeque, sync::Weak};

/// Memory that no frame asked for is released after one to two times this many frames. At 60
/// frames per second, a line that changes once a second still finds its memory.
const PERIOD_FRAMES: usize = 60;

/// Owned by a window.
#[derive(Debug, Default)]
pub(crate) struct PathMemory(Mutex<Spare>);

#[derive(Debug, Default)]
struct Spare {
    /// Empty buffers, the longest unused first.
    buffers: VecDeque<Vec<PathCurve>>,
    bytes: usize,
    /// The bytes that this frame took, and the most that one frame took in this period and in
    /// the one before. The spare bytes never exceed the largest of them.
    taken: [usize; 3],
    frames: usize,
}

fn bytes(buffer: &Vec<PathCurve>) -> usize {
    buffer.capacity() * size_of::<PathCurve>()
}

impl PathMemory {
    /// An empty buffer with room for this many curves.
    pub(super) fn take(&self, curves: usize) -> Vec<PathCurve> {
        let mut spare = self.0.lock();
        // A much larger buffer is left to the path that needs it.
        let fits = |buffer: &Vec<_>| (curves..=curves * 2).contains(&buffer.capacity());
        let found = spare.buffers.iter().position(fits);
        let buffer = match found.and_then(|at| spare.buffers.remove(at)) {
            Some(buffer) => {
                spare.bytes -= bytes(&buffer);
                buffer
            }
            // So that a line that grows with every frame doesn't outgrow its buffer each time.
            None => Vec::with_capacity(curves + curves / 8),
        };
        spare.taken[0] += bytes(&buffer);
        buffer
    }

    pub(super) fn give_back(&self, mut buffer: Vec<PathCurve>) {
        buffer.clear();
        let mut spare = self.0.lock();
        spare.bytes += bytes(&buffer);
        spare.buffers.push_back(buffer);
        spare.release();
    }

    pub(crate) fn finish_frame(&self) {
        let mut spare = self.0.lock();
        let [now, period, before] = spare.taken;
        spare.frames += 1;
        spare.taken = if spare.frames.is_multiple_of(PERIOD_FRAMES) {
            [0, 0, period.max(now)]
        } else {
            [0, period.max(now), before]
        };
        spare.release();
    }
}

impl Spare {
    fn limit(&self) -> usize {
        self.taken.into_iter().max().unwrap_or(0)
    }

    fn release(&mut self) {
        while self.bytes > self.limit()
            && let Some(buffer) = self.buffers.pop_front()
        {
            self.bytes -= bytes(&buffer);
        }
    }
}

/// Curves whose memory goes back to the window when they are dropped.
#[derive(Debug, Default)]
pub(super) struct Curves {
    pub(super) curves: Vec<PathCurve>,
    pub(super) memory: Weak<PathMemory>,
}

#[cfg(test)]
impl PartialEq for Curves {
    fn eq(&self, other: &Self) -> bool {
        self.curves == other.curves
    }
}

impl Drop for Curves {
    fn drop(&mut self) {
        if let Some(memory) = self.memory.upgrade() {
            memory.give_back(std::mem::take(&mut self.curves));
        }
    }
}
