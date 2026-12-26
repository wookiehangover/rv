use vnc::{Rect, VncEvent};

/// CPU-side framebuffer composed from RFB rects.
///
/// Pixels are stored as packed BGRA8 (the format the session negotiates with
/// the server and the layout GPUI uploads directly), so the UI thread never
/// has to touch individual bytes: it clones the buffer and hands it to the
/// renderer.
#[derive(Debug, Clone, Default)]
pub struct Framebuffer {
    pub width: u16,
    pub height: u16,
    /// Packed BGRA8, row-major.
    pub pixels: Vec<u8>,
    pub generation: u64,
    dirty: Vec<bool>,
}

impl Framebuffer {
    // One band matches a ZRLE tile row. A full-width band is contiguous in BGRA.
    pub const BAND: usize = 64;

    fn mark_rows(&mut self, y: u16, height: u16) {
        let start = usize::from(y);
        let end = (start + usize::from(height)).min(usize::from(self.height));
        if start < end {
            self.dirty[start / Self::BAND..end.div_ceil(Self::BAND)].fill(true);
        }
    }

    /// Single UI consumer. Return only changed strips and release the framebuffer
    /// lock before constructing or freeing any GPU resources.
    /// Keep a single texture for dense updates. On returning to band mode
    /// every band must be seeded once, even those unchanged in this update.
    pub fn snapshot(&mut self, was_full: bool) -> (bool, Vec<(usize, Vec<u8>)>) {
        let count = self.dirty.iter().filter(|&&d| d).count();
        if count == 0 {
            return (was_full, Vec::new());
        }
        if count * 4 >= self.dirty.len() * 3 {
            self.dirty.fill(false);
            return (true, vec![(0, self.pixels.clone())]);
        }
        if was_full {
            self.dirty.fill(true);
        }
        (false, self.take_bands())
    }

    fn take_bands(&mut self) -> Vec<(usize, Vec<u8>)> {
        let stride = usize::from(self.width) * 4;
        let mut updates = Vec::new();
        for (i, dirty) in self.dirty.iter_mut().enumerate() {
            if std::mem::take(dirty) {
                let lo = i * Self::BAND * stride;
                let hi = (lo + Self::BAND * stride).min(self.pixels.len());
                updates.push((i, self.pixels[lo..hi].to_vec()));
            }
        }
        updates
    }

    pub fn resize(&mut self, width: u16, height: u16) {
        self.dirty = vec![true; usize::from(height).div_ceil(Self::BAND)];
        self.width = width;
        self.height = height;
        self.pixels = vec![0; width as usize * height as usize * 4];
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn apply(&mut self, event: VncEvent) -> Apply {
        match event {
            VncEvent::SetResolution(screen) => {
                self.resize(screen.width, screen.height);
                Apply::Resized
            }
            VncEvent::RawImage(rect, data) => {
                self.blit(&rect, &data);
                Apply::Dirty
            }
            VncEvent::Copy(dst, src) => {
                self.copy_rect(dst, src);
                Apply::Dirty
            }
            VncEvent::JpegImage(rect, data) => {
                if self.blit_jpeg(&rect, &data) {
                    Apply::Dirty
                } else {
                    Apply::Ignored
                }
            }
            // Cursor pseudo-rects carry the hotspot in `x`/`y`, not a screen
            // position; painting them into the framebuffer draws the cursor
            // bitmap in the top-left corner. The session does not advertise
            // the cursor pseudo-encoding, so servers keep rendering the
            // pointer into ordinary updates and this stays a no-op.
            VncEvent::SetCursor(..) => Apply::Ignored,
            VncEvent::Text(text) => Apply::Clipboard(text),
            VncEvent::Bell => Apply::Bell,
            VncEvent::Error(e) => Apply::Error(e),
            VncEvent::SetPixelFormat(_) => Apply::Ignored,
            _ => Apply::Ignored,
        }
    }

    /// Copy a rect of packed 4-byte pixels (already in framebuffer order) into place.
    fn blit(&mut self, rect: &Rect, data: &[u8]) {
        if self.width == 0 || self.height == 0 {
            return;
        }
        let w = self.width as usize;
        let h = self.height as usize;
        let rw = rect.width as usize;
        let rh = rect.height as usize;
        let expected = rw.saturating_mul(rh).saturating_mul(4);
        if data.len() < expected || rw == 0 || rh == 0 {
            return;
        }
        self.mark_rows(rect.y, rect.height);
        for row in 0..rh {
            let dy = rect.y as usize + row;
            if dy >= h {
                break;
            }
            let dx = rect.x as usize;
            if dx >= w {
                break;
            }
            let copy_w = rw.min(w - dx);
            let src_off = row * rw * 4;
            let dst_off = (dy * w + dx) * 4;
            let bytes = copy_w * 4;
            if src_off + bytes <= data.len() && dst_off + bytes <= self.pixels.len() {
                self.pixels[dst_off..dst_off + bytes]
                    .copy_from_slice(&data[src_off..src_off + bytes]);
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    fn blit_jpeg(&mut self, rect: &Rect, data: &[u8]) -> bool {
        match image::load_from_memory_with_format(data, image::ImageFormat::Jpeg) {
            Ok(img) => {
                let mut rgba = img.into_rgba8().into_raw();
                swap_red_blue(&mut rgba);
                self.blit(rect, &rgba);
                true
            }
            Err(_) => false,
        }
    }

    fn copy_rect(&mut self, dst: Rect, src: Rect) {
        let w = self.width as usize;
        let h = self.height as usize;
        let rw = src.width.min(dst.width) as usize;
        let rh = src.height.min(dst.height) as usize;
        if rw == 0 || rh == 0 {
            return;
        }
        self.mark_rows(dst.y, rh as u16);
        let mut tmp = vec![0u8; rw * rh * 4];
        for row in 0..rh {
            let sy = src.y as usize + row;
            let sx = src.x as usize;
            if sy >= h || sx >= w {
                continue;
            }
            let copy_w = rw.min(w - sx);
            let src_off = (sy * w + sx) * 4;
            let tmp_off = row * rw * 4;
            let bytes = copy_w * 4;
            if src_off + bytes <= self.pixels.len() {
                tmp[tmp_off..tmp_off + bytes]
                    .copy_from_slice(&self.pixels[src_off..src_off + bytes]);
            }
        }
        for row in 0..rh {
            let dy = dst.y as usize + row;
            let dx = dst.x as usize;
            if dy >= h || dx >= w {
                continue;
            }
            let copy_w = rw.min(w - dx);
            let dst_off = (dy * w + dx) * 4;
            let tmp_off = row * rw * 4;
            let bytes = copy_w * 4;
            if dst_off + bytes <= self.pixels.len() {
                self.pixels[dst_off..dst_off + bytes]
                    .copy_from_slice(&tmp[tmp_off..tmp_off + bytes]);
            }
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn thumbnail_png(&self, max_edge: u32) -> Option<Vec<u8>> {
        if self.width == 0 || self.height == 0 || self.pixels.is_empty() {
            return None;
        }
        let mut rgba = self.pixels.clone();
        swap_red_blue(&mut rgba);
        let img = image::RgbaImage::from_raw(self.width as u32, self.height as u32, rgba)?;
        let img = image::DynamicImage::ImageRgba8(img);
        let thumb = img.thumbnail(max_edge, max_edge);
        let mut out = Vec::new();
        thumb
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .ok()?;
        Some(out)
    }
}

/// Swap channels 0 and 2 of every packed 4-byte pixel (RGBA ⇄ BGRA).
pub fn swap_red_blue(pixels: &mut [u8]) {
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

pub enum Apply {
    Dirty,
    Resized,
    Clipboard(String),
    Bell,
    Error(String),
    Ignored,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_cover_resize_crossing_writes_and_copy_destinations() {
        let mut fb = Framebuffer::default();
        fb.resize(8, 130);
        let mut mirror = fb
            .take_bands()
            .into_iter()
            .flat_map(|(_, data)| data)
            .collect::<Vec<_>>();
        assert_eq!(mirror, fb.pixels);
        assert!(fb.take_bands().is_empty());
        let r = Rect {
            x: 1,
            y: 63,
            width: 3,
            height: 2,
        };
        fb.blit(&r, &[7; 24]);
        fb.copy_rect(Rect { y: 128, ..r }, r);
        let bands = fb.take_bands();
        assert_eq!(bands.len(), 3);
        for (i, bytes) in bands {
            let lo = i * 64 * 8 * 4;
            mirror[lo..lo + bytes.len()].copy_from_slice(&bytes);
        }
        assert_eq!(mirror, fb.pixels);
        fb.blit(&Rect { y: 70, ..r }, &[9; 24]);
        assert_eq!(fb.take_bands().len(), 1);
        fb.resize(4, 1);
        assert_eq!(fb.take_bands(), vec![(0, vec![0; 16])]);
    }

    #[test]
    fn switching_between_full_frames_and_bands() {
        let mut fb = Framebuffer::default();
        fb.resize(8, 256);
        let (full, first) = fb.snapshot(false);
        assert!(full);
        assert_eq!(first[0].1, fb.pixels);
        fb.mark_rows(0, 1);
        let (full, seed) = fb.snapshot(true);
        assert!(!full);
        assert_eq!(seed.len(), 4);
        fb.mark_rows(130, 2);
        assert_eq!(fb.snapshot(false).1[0].0, 2);
        fb.mark_rows(0, 256);
        assert!(fb.snapshot(false).0);
    }

    #[test]
    #[ignore = "release microbenchmark"]
    fn snapshot_cost() {
        use std::{hint::black_box, time::Instant};
        let mut fb = Framebuffer::default();
        fb.resize(3840, 2160);
        fb.pixels.fill(127);
        fb.take_bands();
        for (y, h) in [(4, 32), (48, 32), (0, 720), (0, 2160)] {
            let mut t = [vec![], vec![]];
            let mut bytes = 0;
            for round in 0..33 {
                for j in [round % 2, 1 - round % 2] {
                    fb.mark_rows(y, h);
                    let start = Instant::now();
                    if j == 0 {
                        black_box(fb.pixels.clone());
                    } else {
                        let (_, b) = black_box(fb.snapshot(false));
                        bytes = b.iter().map(|(_, v)| v.len()).sum::<usize>();
                    }
                    if round > 1 {
                        t[j].push(start.elapsed().as_nanos());
                    }
                }
            }
            for x in &mut t {
                x.sort();
            }
            println!(
                "y={y} h={h} bytes={bytes} old={} ns new={} ns speedup={:.2}",
                t[0][15],
                t[1][15],
                t[0][15] as f64 / t[1][15] as f64
            );
        }
    }

    #[test]
    fn blit_and_copy() {
        let mut fb = Framebuffer::default();
        fb.resize(4, 2);
        let mut red = vec![0u8; 4 * 4];
        for px in red.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[255, 0, 0, 255]);
        }
        fb.blit(
            &Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
            &red,
        );
        assert_eq!(&fb.pixels[0..4], &[255, 0, 0, 255]);
        fb.copy_rect(
            Rect {
                x: 2,
                y: 0,
                width: 2,
                height: 2,
            },
            Rect {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
        );
        assert_eq!(&fb.pixels[8..12], &[255, 0, 0, 255]);
    }

    #[test]
    fn cursor_rect_is_not_painted() {
        let mut fb = Framebuffer::default();
        fb.resize(4, 4);
        let white = vec![255u8; 2 * 2 * 4];
        let rect = Rect {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        };
        assert!(matches!(
            fb.apply(VncEvent::SetCursor(rect, white)),
            Apply::Ignored
        ));
        assert!(fb.pixels.iter().all(|&b| b == 0));
    }

    #[test]
    fn oversized_rect_is_clipped() {
        let mut fb = Framebuffer::default();
        fb.resize(4, 4);
        let data = vec![9u8; 3 * 3 * 4];
        fb.blit(
            &Rect {
                x: 2,
                y: 2,
                width: 3,
                height: 3,
            },
            &data,
        );
        // Only the 2×2 corner inside the framebuffer is written.
        assert_eq!(fb.pixels[(2 * 4 + 2) * 4], 9);
        assert_eq!(fb.pixels[(3 * 4 + 3) * 4], 9);
        assert_eq!(fb.pixels[(4 + 1) * 4], 0);
    }

    #[test]
    fn thumbnail_swaps_back_to_rgba() {
        let mut fb = Framebuffer::default();
        fb.resize(2, 2);
        // BGRA pure red.
        for px in fb.pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[0, 0, 255, 255]);
        }
        let png = fb.thumbnail_png(2).unwrap();
        let img = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }
}
