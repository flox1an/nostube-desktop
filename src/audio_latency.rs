//! Delay of the audio output that mpv does not know about.
//!
//! An AirPlay speaker plays about two seconds late. CoreAudio reports that as the latency
//! of the output *stream*, but mpv (as of 0.42) only reads the latency of the *device*,
//! which is 0 there. Other outputs are left alone: theirs is small or known to mpv. On
//! Windows and Linux mpv gets the full delay from the audio system.
//!
//! Check AirPlay again after updating libmpv: once mpv reads the stream latency itself, this
//! would count it twice.

/// Seconds by which the default output plays later than mpv believes.
#[cfg(target_os = "macos")]
pub(crate) fn unreported_secs() -> f64 {
    macos::default_output().map_or(0.0, |output| output.unreported_secs())
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn unreported_secs() -> f64 {
    0.0
}

#[cfg(any(target_os = "macos", test))]
const TRANSPORT_AIRPLAY: u32 = u32::from_be_bytes(*b"airp");

/// Longer than any real speaker; a larger value is a broken report.
#[cfg(any(target_os = "macos", test))]
const MAX_LATENCY_SECS: f64 = 10.0;

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug)]
struct Output {
    transport: u32,
    stream_latency_frames: u32,
    sample_rate: f64,
}

#[cfg(any(target_os = "macos", test))]
impl Output {
    fn unreported_secs(self) -> f64 {
        if self.transport != TRANSPORT_AIRPLAY {
            return 0.0;
        }
        let secs = f64::from(self.stream_latency_frames) / self.sample_rate;
        if secs.is_finite() && (0.0..=MAX_LATENCY_SECS).contains(&secs) {
            secs
        } else {
            0.0
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::ptr;

    use super::Output;

    type AudioObjectId = u32;

    #[repr(C)]
    struct PropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    const SYSTEM_OBJECT: AudioObjectId = 1;
    const SCOPE_GLOBAL: u32 = u32::from_be_bytes(*b"glob");
    const SCOPE_OUTPUT: u32 = u32::from_be_bytes(*b"outp");
    const DEFAULT_OUTPUT_DEVICE: u32 = u32::from_be_bytes(*b"dOut");
    const TRANSPORT_TYPE: u32 = u32::from_be_bytes(*b"tran");
    const NOMINAL_SAMPLE_RATE: u32 = u32::from_be_bytes(*b"nsrt");
    const STREAMS: u32 = u32::from_be_bytes(*b"stm#");
    /// Of a stream (`kAudioStreamPropertyLatency`); the device has a property of the same name.
    const LATENCY: u32 = u32::from_be_bytes(*b"ltnc");

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectGetPropertyData(
            object: AudioObjectId,
            address: *const PropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    /// Reads as many values as fit into `values` and returns how many there were.
    fn read<T: Copy>(object: AudioObjectId, selector: u32, scope: u32, values: &mut [T]) -> usize {
        let address = PropertyAddress {
            selector,
            scope,
            element: 0,
        };
        let mut size = size_of_val(values) as u32;
        // SAFETY: `size` is the size of `values` in bytes, and CoreAudio writes no more than
        // that. The callers only use plain number types.
        let status = unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                ptr::null(),
                &mut size,
                values.as_mut_ptr().cast(),
            )
        };
        if status == 0 {
            size as usize / size_of::<T>()
        } else {
            0
        }
    }

    fn read_one<T: Copy + Default>(object: AudioObjectId, selector: u32, scope: u32) -> Option<T> {
        let mut value = [T::default()];
        (read(object, selector, scope, &mut value) == 1).then_some(value[0])
    }

    pub(super) fn default_output() -> Option<Output> {
        let device: AudioObjectId = read_one(SYSTEM_OBJECT, DEFAULT_OUTPUT_DEVICE, SCOPE_GLOBAL)?;
        let mut streams: [AudioObjectId; 8] = [0; 8];
        let count = read(device, STREAMS, SCOPE_OUTPUT, &mut streams);
        Some(Output {
            transport: read_one(device, TRANSPORT_TYPE, SCOPE_GLOBAL)?,
            stream_latency_frames: streams[..count]
                .iter()
                .filter_map(|&stream| read_one::<u32>(stream, LATENCY, SCOPE_GLOBAL))
                .max()?,
            sample_rate: read_one(device, NOMINAL_SAMPLE_RATE, SCOPE_GLOBAL)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(transport: &[u8; 4], frames: u32, sample_rate: f64) -> f64 {
        Output {
            transport: u32::from_be_bytes(*transport),
            stream_latency_frames: frames,
            sample_rate,
        }
        .unreported_secs()
    }

    #[test]
    fn airplay_plays_two_seconds_late() {
        assert_eq!(output(b"airp", 88_200, 44_100.0), 2.0);
    }

    #[test]
    fn other_outputs_are_left_to_mpv() {
        assert_eq!(output(b"bltn", 556, 48_000.0), 0.0);
        assert_eq!(output(b"blue", 9_600, 48_000.0), 0.0);
    }

    #[test]
    fn broken_reports_are_ignored() {
        assert_eq!(output(b"airp", 88_200, 0.0), 0.0);
        assert_eq!(output(b"airp", 0, 0.0), 0.0);
        assert_eq!(output(b"airp", u32::MAX, 44_100.0), 0.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_real_output_can_be_asked() {
        let secs = unreported_secs();
        assert!((0.0..=MAX_LATENCY_SECS).contains(&secs));
    }
}
