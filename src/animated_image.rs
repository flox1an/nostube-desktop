//! Decoding of small pictures that may move (GIF, APNG, animated WebP). The files come
//! from strangers, so size, frame count and memory are limited.

use std::io::Cursor;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
use image::imageops::{FilterType, resize};
use image::{AnimationDecoder, Delay, Frame, Frames, ImageDecoder, ImageFormat, Limits, RgbaImage};

const MAX_SOURCE_SIDE: u32 = 4_000;
const MAX_FRAMES: usize = 300;
/// Decoded frames of one picture; a longer animation is shown as its first frame.
const MAX_FRAME_BYTES: usize = 32 * 1024 * 1024;
/// Browsers slow down frames this short or shorter, and files rely on it.
const TOO_SHORT: Duration = Duration::from_millis(10);
const SHORT_DELAY: Duration = Duration::from_millis(100);

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SOURCE_SIDE);
    limits.max_image_height = Some(MAX_SOURCE_SIDE);
    limits.max_alloc = Some(128 * 1024 * 1024);
    limits
}

/// The frames of a picture within `max_w` x `max_h`, in BGRA as GPUI wants them.
pub(crate) fn decode_frames(bytes: &[u8], max_w: u32, max_h: u32) -> Result<Vec<Frame>> {
    let format = image::guess_format(bytes).context("unknown image format")?;
    let moving = match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
            decoder.set_limits(limits())?;
            Some(decoder.into_frames())
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(Cursor::new(bytes))?;
            decoder.set_limits(limits())?;
            decoder.has_animation().then(|| decoder.into_frames())
        }
        ImageFormat::Png => {
            let mut decoder = PngDecoder::new(Cursor::new(bytes))?;
            decoder.set_limits(limits())?;
            if decoder.is_apng()? {
                Some(decoder.apng()?.into_frames())
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some(frames) = moving {
        return collect(frames, max_w, max_h);
    }
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits());
    let still = reader.decode()?.into_rgba8();
    Ok(vec![Frame::new(prepare(still, max_w, max_h))])
}

fn collect(frames: Frames<'_>, max_w: u32, max_h: u32) -> Result<Vec<Frame>> {
    let mut out: Vec<Frame> = Vec::new();
    let mut bytes = 0;
    for frame in frames {
        // A broken tail keeps what was readable.
        let frame = match frame {
            Ok(frame) => frame,
            Err(_) if !out.is_empty() => break,
            Err(err) => return Err(err.into()),
        };
        let delay = frame_delay(frame.delay().into());
        let buffer = prepare(frame.into_buffer(), max_w, max_h);
        bytes += buffer.as_raw().len();
        if out.len() == MAX_FRAMES || bytes > MAX_FRAME_BYTES {
            out.truncate(1);
            break;
        }
        out.push(Frame::from_parts(
            buffer,
            0,
            0,
            Delay::from_saturating_duration(delay),
        ));
    }
    if out.is_empty() {
        bail!("animation without frames");
    }
    Ok(out)
}

fn frame_delay(delay: Duration) -> Duration {
    if delay <= TOO_SHORT {
        SHORT_DELAY
    } else {
        delay
    }
}

fn prepare(image: RgbaImage, max_w: u32, max_h: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
    let mut image = if scale < 1.0 {
        let side = |len: u32| (f64::from(len) * scale).round().max(1.0) as u32;
        resize(&image, side(w), side(h), FilterType::Triangle)
    } else {
        image
    };
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;
    use image::{Rgba, codecs::gif::Repeat};

    fn gif(frames: usize, side: u32) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut out);
            encoder.set_repeat(Repeat::Infinite).unwrap();
            for _ in 0..frames {
                let red = RgbaImage::from_pixel(side, side, Rgba([255, 0, 0, 255]));
                encoder.encode_frame(Frame::new(red)).unwrap();
            }
        }
        out
    }

    #[test]
    fn keeps_the_frames_scaled_down_and_in_bgra() {
        let frames = decode_frames(&gif(3, 40), 20, 20).unwrap();
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[0].buffer().dimensions(), (20, 20));
        assert_eq!(frames[0].buffer().get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(Duration::from(frames[0].delay()), SHORT_DELAY);
    }

    #[test]
    fn too_many_frames_become_a_still_picture() {
        let frames = decode_frames(&gif(MAX_FRAMES + 1, 2), 20, 20).unwrap();
        assert_eq!(frames.len(), 1);
    }

    #[test]
    fn rejects_what_is_not_a_picture() {
        assert!(decode_frames(b"<html></html>", 20, 20).is_err());
    }
}
