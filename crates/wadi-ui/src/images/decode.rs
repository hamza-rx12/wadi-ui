//! Decode on the worker. Ordinary PNGs need only scanlines. JPEG does its
//! first reduction inside the inverse transform, before colour conversion.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek};
use std::time::{Duration, Instant};

use ImageError::{Invalid, Read as Unreadable, Timeout, TooLarge};
use rustix::fs::{Mode, OFlags, open};
use wadi_ui_core::{Fit, Image, ImageError, Raster, Samples, Source};

use super::{Size, svg};

const MAX_FILE: u64 = 128 * 1024 * 1024;
/// The longest side that a JPEG can have. Most pictures are read row by row, so a large one costs
/// time and not memory.
const MAX_SIDE: u32 = 65_535;
/// What a decoder may keep in memory besides the result. Only some kinds of files need much.
const MAX_MEMORY: u64 = 96 * 1024 * 1024;
const TIME: Duration = Duration::from_secs(5);

pub(super) type Result<T> = std::result::Result<T, ImageError>;

struct Task<'a> {
    target: Size,
    fit: Fit,
    end: Instant,
    cancelled: &'a dyn Fn() -> bool,
}

impl Task<'_> {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.end || (self.cancelled)() {
            return Err(Timeout);
        }
        Ok(())
    }

    fn scale(&self, (w, h): Size) -> Result<f64> {
        if w == 0 || h == 0 {
            return Err(Invalid);
        }
        if w.max(h) > MAX_SIDE {
            return Err(TooLarge);
        }
        let x = f64::from(self.target.0) / f64::from(w);
        let y = f64::from(self.target.1) / f64::from(h);
        Ok(match self.fit {
            Fit::Contain => x.min(y),
            Fit::Cover => x.max(y),
        })
    }
}

/// Whether a decoder may keep a picture in memory, with this many bytes for each pixel.
pub(super) fn allow((w, h): Size, bytes: usize) -> Result<()> {
    if u64::from(w) * u64::from(h) * bytes as u64 > MAX_MEMORY {
        return Err(TooLarge);
    }
    Ok(())
}

/// Bound the read even for a growing file. Check cancellation between chunks,
/// outside the decoder's inner loops.
struct Input<'a> {
    file: File,
    task: &'a Task<'a>,
    left: u64,
}

impl Read for Input<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.task.check().map_err(io::Error::other)?;
        let n = self.file.by_ref().take(self.left).read(buf)?;
        self.left -= n as u64;
        Ok(n)
    }
}

impl Seek for Input<'_> {
    fn seek(&mut self, from: io::SeekFrom) -> io::Result<u64> {
        self.file.seek(from)
    }
}

pub(super) fn read(image: &Image, target: Size, cancelled: &dyn Fn() -> bool) -> Result<Raster> {
    let task = Task {
        target,
        fit: image.fit,
        end: Instant::now() + TIME,
        cancelled,
    };
    let result = match image.source() {
        Source::Svg(xml) => svg::draw(xml, target, image.fit),
        Source::Pixels(p) => task.bytes(p.size(), 4, p.bytes()),
        Source::File(path) => {
            // Opening a named pipe to discover that it isn't a picture must not wait.
            let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY;
            let file =
                File::from(open(path.as_path(), flags, Mode::empty()).map_err(|_| Unreadable)?);
            let meta = file.metadata().map_err(|_| Unreadable)?;
            if !meta.is_file() {
                return Err(Unreadable);
            }
            if meta.len() > MAX_FILE {
                return Err(TooLarge);
            }
            let mut input = BufReader::new(Input {
                file,
                task: &task,
                left: MAX_FILE,
            });
            let start = input.fill_buf().map_err(|_| Unreadable)?;
            if start.starts_with(b"\x89PNG\r\n\x1a\n") {
                task.png(input)
            } else if start.starts_with(&[255, 216]) {
                task.jpeg(input)
            } else if start.contains(&b'<') {
                // One byte more is enough to see that it is too long.
                let mut input = input.take(svg::MAX_TEXT as u64 + 1);
                let mut xml = String::new();
                input.read_to_string(&mut xml).map_err(|_| Invalid)?;
                svg::draw(&xml, target, image.fit)
            } else {
                Err(Invalid)
            }
        }
    };
    task.check()?;
    result
}

impl Task<'_> {
    fn png(&self, input: impl BufRead + Seek) -> Result<Raster> {
        let mut decoder = png::Decoder::new_with_limits(
            input,
            png::Limits {
                bytes: 4 * 1024 * 1024,
            },
        );
        decoder.set_ignore_text_chunk(true);
        decoder.set_ignore_iccp_chunk(true);
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let header = decoder.read_header_info().map_err(|_| Invalid)?;
        let size = (header.width, header.height);
        self.scale(size)?;
        let mut reader = decoder.read_info().map_err(|_| Invalid)?;
        if reader.info().animation_control.is_some() {
            return Err(Invalid);
        }
        let channels = reader.output_color_type().0.samples();
        if channels > 4 {
            return Err(Invalid);
        }
        let picture = if reader.info().interlaced {
            // Adam7 revisits rows. Only this form needs a whole source buffer.
            allow(size, channels)?;
            let mut data = vec![0; reader.output_buffer_size().ok_or(TooLarge)?];
            reader.next_frame(&mut data).map_err(|_| Invalid)?;
            reader.finish().map_err(|_| Invalid)?;
            return self.bytes(size, channels, &data);
        } else {
            self.resize(size, |out, x| {
                let row = reader.next_row().map_err(|_| Invalid)?.ok_or(Invalid)?;
                horizontal(row.data(), channels, x, out);
                Ok(())
            })?
        };
        // Cover may have skipped the bottom. Check the rest including IEND.
        while reader.next_row().map_err(|_| Invalid)?.is_some() {
            self.check()?
        }
        reader.finish().map_err(|_| Invalid)?;
        Ok(picture)
    }

    fn jpeg(&self, input: impl Read) -> Result<Raster> {
        use jpeg_decoder::{CodingProcess, PixelFormat};
        let mut decoder = jpeg_decoder::Decoder::new(input);
        decoder.set_max_decoding_buffer_size(MAX_MEMORY as usize);
        decoder.read_info().map_err(|_| Invalid)?;
        let info = decoder.info().ok_or(Invalid)?;
        if info.coding_process == CodingProcess::Lossless {
            return Err(Invalid);
        }
        let channels = match info.pixel_format {
            PixelFormat::L8 => 1,
            PixelFormat::RGB24 => 3,
            _ => return Err(Invalid),
        };
        let size = (u32::from(info.width), u32::from(info.height));
        let scale = self.scale(size)?;
        if info.coding_process == CodingProcess::DctProgressive {
            // Every pass over the picture adds to numbers of two bytes for all of it.
            allow(size, channels * 2)?;
        }
        // The decoder stops when either dimension reaches its request.
        // Ask with the longer side only, also for a very narrow crop.
        let long = info.width.max(info.height);
        let want = wadi_ui_core::jpeg_extent(long, scale);
        let (w, h) = decoder.scale(want, want).map_err(|_| Invalid)?;
        allow((w.into(), h.into()), channels)?;
        let bytes = decoder.decode().map_err(|_| Invalid)?;
        self.bytes((w.into(), h.into()), channels, &bytes)
    }

    fn bytes(&self, size: Size, channels: usize, bytes: &[u8]) -> Result<Raster> {
        self.scale(size)?;
        let mut rows = bytes.chunks_exact(size.0 as usize * channels);
        self.resize(size, |out, x| {
            horizontal(rows.next().ok_or(Invalid)?, channels, x, out);
            Ok(())
        })
    }

    /// At most two horizontally filtered rows are needed, even on enlargement.
    fn resize(
        &self,
        size: Size,
        mut next: impl FnMut(&mut [Pixel], &[Option<Samples>]) -> Result<()>,
    ) -> Result<Raster> {
        let scale = self.scale(size)?;
        let (w, h) = self.target;
        let x: Vec<_> = Samples::axis(size.0, w, scale).collect();
        let mut bytes = vec![0; w as usize * h as usize * 4];
        let mut rows = [vec![[0.0; 4]; w as usize], vec![[0.0; 4]; w as usize]];
        let mut sum = vec![[0.0; 4]; w as usize];
        let mut read = 0;
        for (samples, out) in
            Samples::axis(size.1, h, scale).zip(bytes.chunks_exact_mut(w as usize * 4))
        {
            self.check()?;
            let Some(samples) = samples else { continue };
            sum.fill([0.0; 4]);
            for (y, weight) in samples.weights() {
                while read <= y {
                    self.check()?;
                    next(&mut rows[read % 2], &x)?;
                    read += 1;
                }
                for (dst, p) in sum.iter_mut().zip(&rows[y % 2]) {
                    add(dst, *p, weight);
                }
            }
            for (dst, p) in out.as_chunks_mut::<4>().0.iter_mut().zip(&sum) {
                *dst = p.map(|c| (c + 0.5) as u8);
            }
        }
        wadi_ui_render::raster(self.target, bytes)
    }
}

type Pixel = [f32; 4];

fn add(out: &mut Pixel, p: Pixel, weight: f32) {
    for (dst, channel) in out.iter_mut().zip(p) {
        *dst += channel * weight;
    }
}

fn horizontal(bytes: &[u8], channels: usize, x: &[Option<Samples>], out: &mut [Pixel]) {
    for (dst, samples) in out.iter_mut().zip(x) {
        *dst = [0.0; 4];
        let Some(samples) = samples else { continue };
        for (i, weight) in samples.weights() {
            let p = &bytes[i * channels..][..channels];
            let (r, g, b, a) = match *p {
                [v] => (v, v, v, 255),
                [v, a] => (v, v, v, a),
                [r, g, b] => (r, g, b, 255),
                [r, g, b, a] => (r, g, b, a),
                _ => continue,
            };
            // Filter after multiplying by alpha, so hidden colours cannot bleed.
            let alpha = f32::from(a) / 255.0;
            add(
                dst,
                [
                    r as f32 * alpha,
                    g as f32 * alpha,
                    b as f32 * alpha,
                    a as f32,
                ],
                weight,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_that_takes_too_long_is_given_up() {
        let mut task = Task {
            target: (3, 3),
            fit: Fit::Contain,
            end: Instant::now() + 60 * TIME,
            cancelled: &|| false,
        };
        assert!(task.bytes((1, 1), 4, &[0; 4]).is_ok());
        task.end = Instant::now();
        let result = task.bytes((1, 1), 4, &[0; 4]);
        assert!(matches!(result, Err(Timeout)));
    }
}
