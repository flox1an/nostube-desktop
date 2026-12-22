//! Decides which rendered frames belong to the current source, for GPU and software output.
//!
//! mpv redraws the last frame of the previous source while the next one is being opened, and
//! even after opening it has failed. So nothing is let through until mpv has shown a frame of
//! the new source itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::{VideoFrame, WakeupSignal, lock_unpoisoned};
use crate::gpu_video::{FrameGate, GpuVideo};

/// A slow UI skips superseded frames instead of accumulating a backlog.
#[derive(Default)]
pub(super) struct FrameSlot(Mutex<(FrameGate, Option<VideoFrame>)>);

impl FrameSlot {
    pub(super) fn publish(&self, frame: VideoFrame) {
        let previous = {
            let mut slot = lock_unpoisoned(&self.0);
            if !slot.0.accepts_frames() {
                return;
            }
            slot.1.replace(frame)
        };
        // The lock is released before a superseded pixel buffer is freed.
        drop(previous);
    }

    pub(super) fn take(&self) -> Option<VideoFrame> {
        lock_unpoisoned(&self.0).1.take()
    }

    /// Also discards an undelivered frame of the previous source.
    pub(super) fn begin_load(&self) -> u64 {
        let mut slot = lock_unpoisoned(&self.0);
        slot.1 = None;
        slot.0.begin_load()
    }

    pub(super) fn load_started(&self, load: u64) {
        lock_unpoisoned(&self.0).0.load_started(load);
    }

    fn close(&self) {
        let mut slot = lock_unpoisoned(&self.0);
        slot.1 = None;
        slot.0.close();
    }
}

/// Shared between the UI, the render thread and the control thread.
pub(super) struct Picture {
    pub(super) frames: FrameSlot,
    gpu: Option<Arc<GpuVideo>>,
    redraw: AtomicBool,
    render_wakeup: Arc<WakeupSignal>,
}

impl Picture {
    pub(super) fn new(gpu: Option<Arc<GpuVideo>>, render_wakeup: Arc<WakeupSignal>) -> Self {
        Self {
            frames: FrameSlot::default(),
            gpu,
            redraw: AtomicBool::new(false),
            render_wakeup,
        }
    }

    /// Drops the current picture and ignores frames until [`Self::load_started`] is called
    /// with the returned number.
    pub(super) fn begin_load(&self) -> u64 {
        let load = self.frames.begin_load();
        if let Some(gpu) = &self.gpu {
            // Both count every load, so the numbers are the same.
            gpu.begin_load();
        }
        load
    }

    /// mpv shows a frame of this load, so all that follow belong to it.
    pub(super) fn load_started(&self, load: u64) {
        self.frames.load_started(load);
        if let Some(gpu) = &self.gpu {
            gpu.load_started(load);
        }
    }

    /// Ignores frames until the next [`Self::load_started`].
    pub(super) fn close(&self) {
        self.frames.close();
        if let Some(gpu) = &self.gpu {
            gpu.load_ended();
        }
    }

    /// Has the render thread draw the current frame once more.
    pub(super) fn request_redraw(&self) {
        self.redraw.store(true, Ordering::Release);
        let (lock, cvar) = &*self.render_wakeup;
        *lock_unpoisoned(lock) = true;
        cvar.notify_one();
    }

    pub(super) fn take_redraw_request(&self) -> bool {
        self.redraw.swap(false, Ordering::AcqRel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: u8) -> VideoFrame {
        VideoFrame {
            width: 1,
            height: 1,
            bgra: vec![value; 4],
        }
    }

    #[test]
    fn frames_of_the_previous_source_are_dropped() {
        let slot = FrameSlot::default();
        let first = slot.begin_load();
        slot.load_started(first);
        slot.publish(frame(1));
        let second = slot.begin_load();
        assert!(slot.take().is_none());
        slot.publish(frame(1));
        assert!(slot.take().is_none());
        slot.load_started(second);
        slot.publish(frame(2));
        assert_eq!(slot.take().unwrap().bgra, [2; 4]);
    }

    #[test]
    fn nothing_is_shown_after_a_failed_load() {
        let slot = FrameSlot::default();
        let load = slot.begin_load();
        slot.load_started(load);
        slot.publish(frame(1));
        slot.close();
        assert!(slot.take().is_none());
        slot.publish(frame(1));
        assert!(slot.take().is_none());
        // Another source of the same load works.
        slot.load_started(load);
        slot.publish(frame(2));
        assert!(slot.take().is_some());
    }
}
