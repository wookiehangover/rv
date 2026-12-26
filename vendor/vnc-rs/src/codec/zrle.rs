use crate::{PixelFormat, Rect, VncError, VncEvent};
use std::future::Future;
use tokio::io::{AsyncRead, AsyncReadExt};
use tracing::error;

use super::{uninit_vec, zlib::ZlibReader};
use std::io::BufReader;

type TileStream<'a> = BufReader<ZlibReader<'a>>;

fn byte(reader: &mut TileStream<'_>) -> std::io::Result<u8> {
    let mut b = [0];
    std::io::Read::read_exact(reader, &mut b)?;
    Ok(b[0])
}

fn read_run_length(reader: &mut TileStream<'_>) -> Result<usize, VncError> {
    let mut run_length_part;
    let mut run_length = 1;
    loop {
        run_length_part = byte(reader)?;
        run_length += run_length_part as usize;
        if 255 != run_length_part {
            break;
        }
    }
    Ok(run_length)
}

fn copy_true_color(
    reader: &mut TileStream<'_>,
    pixels: &mut Vec<u8>,
    pad: bool,
    compressed_bpp: usize,
    bpp: usize,
) -> Result<(), VncError> {
    let mut buf = [255; 4];
    std::io::Read::read_exact(
        reader,
        &mut buf[pad as usize..pad as usize + compressed_bpp],
    )?;
    pixels.extend_from_slice(&buf[..bpp]);
    Ok(())
}

fn append_run(pixels: &mut Vec<u8>, color: &[u8], n: usize) {
    if let Ok(color) = <[u8; 4]>::try_from(color) {
        let start = pixels.len();
        pixels.resize(start + 4 * n, 0);
        pixels[start..].as_chunks_mut::<4>().0.fill(color);
    } else {
        for _ in 0..n {
            pixels.extend_from_slice(color);
        }
    }
}

pub struct Decoder {
    decompressor: Option<flate2::Decompress>,
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            decompressor: Some(flate2::Decompress::new(true)),
        }
    }

    pub async fn decode<S, F, Fut>(
        &mut self,
        format: &PixelFormat,
        rect: &Rect,
        input: &mut S,
        output_func: &F,
    ) -> Result<(), VncError>
    where
        S: AsyncRead + Unpin,
        F: Fn(VncEvent) -> Fut,
        Fut: Future<Output = Result<(), VncError>>,
    {
        let data_len = input.read_u32().await? as usize;
        let mut zlib_data = uninit_vec(data_len);
        input.read_exact(&mut zlib_data).await?;
        let decompressor = self.decompressor.take().unwrap();
        // Inflate in blocks, not once per palette index or three-byte pixel.
        let mut reader = BufReader::with_capacity(65536, ZlibReader::new(decompressor, &zlib_data));
        let mut packed = Vec::new();

        let bpp = format.bits_per_pixel as usize / 8;
        let pixel_mask = ((format.red_max as u32) << format.red_shift)
            | ((format.green_max as u32) << format.green_shift)
            | ((format.blue_max as u32) << format.blue_shift);

        let (compressed_bpp, alpha_at_first) =
            if format.bits_per_pixel == 32 && format.true_color_flag > 0 && format.depth <= 24 {
                if pixel_mask & 0x000000ff == 0 {
                    // rgb at the most significant bits
                    // if format.big_endian_flag is set
                    // then decompressed data is excepted to be [rgb.0, rgb.1, rgb.2, alpha]
                    // otherwise the decompressed data should be [alpha, rgb.0, rgb.1, rgb.2]
                    (3, format.big_endian_flag == 0)
                } else if pixel_mask & 0xff000000 == 0 {
                    // rgb at the least significant bits
                    // if format.big_endian_flag is set
                    // then decompressed data should be [alpha, rgb.0, rgb.1, rgb.2]
                    // otherwise the decompressed data should be [rgb.0, rgb.1, rgb.2, alpha]
                    (3, format.big_endian_flag > 0)
                } else {
                    (4, false)
                }
            } else {
                (bpp, false)
            };
        let mut palette = Vec::with_capacity(128 * bpp);

        let mut y = 0;
        while y < rect.height {
            let height = if rect.height - y < 64 {
                rect.height - y
            } else {
                64
            };
            let mut x = 0;
            while x < rect.width {
                let width = if rect.width - x < 64 {
                    rect.width - x
                } else {
                    64
                };
                let pixel_count = height as usize * width as usize;

                let control = byte(&mut reader)?;
                let is_rle = control & 0x80 > 0;
                let palette_size = control & 0x7f;
                palette.truncate(0);

                for _ in 0..palette_size {
                    copy_true_color(
                        &mut reader,
                        &mut palette,
                        alpha_at_first,
                        compressed_bpp,
                        bpp,
                    )?
                }

                let mut pixels = Vec::with_capacity(pixel_count * bpp);
                match (is_rle, palette_size) {
                    (false, 0) if compressed_bpp == 3 && bpp == 4 => {
                        packed.resize(pixel_count * 3, 0);
                        std::io::Read::read_exact(&mut reader, &mut packed)?;
                        pixels.resize(pixel_count * 4, 255);
                        let dst = pixels.as_chunks_mut::<4>().0;
                        let src = packed.as_chunks::<3>().0;
                        if alpha_at_first {
                            for (&[r, g, b], out) in src.iter().zip(dst) {
                                *out = [255, r, g, b];
                            }
                        } else {
                            for (&[b, g, r], out) in src.iter().zip(dst) {
                                *out = [b, g, r, 255];
                            }
                        }
                    }
                    (false, 0) => {
                        // True Color pixels
                        for _ in 0..pixel_count {
                            copy_true_color(
                                &mut reader,
                                &mut pixels,
                                alpha_at_first,
                                compressed_bpp,
                                bpp,
                            )?
                        }
                    }
                    (false, 1) => append_run(&mut pixels, &palette, pixel_count),
                    (false, 2..=16) => {
                        // Indexed pixels
                        let bits_per_index = match palette_size {
                            2 => 1,
                            3..=4 => 2,
                            5..=16 => 4,
                            _ => unreachable!(),
                        };
                        let mut encoded = byte(&mut reader)?;
                        let mask = (1 << bits_per_index) - 1;

                        for y in 0..height {
                            let mut shift = 8 - bits_per_index;
                            for _ in 0..width {
                                if shift < 0 {
                                    shift = 8 - bits_per_index;
                                    encoded = byte(&mut reader)?;
                                }
                                let idx = (encoded >> shift) & mask;

                                if idx >= palette_size {
                                    return Err(VncError::InvalidImageData);
                                }
                                let start = usize::from(idx) * bpp;
                                pixels.extend_from_slice(&palette[start..start + bpp]);
                                shift -= bits_per_index;
                            }
                            if shift < 8 - bits_per_index && y < height - 1 {
                                encoded = byte(&mut reader)?;
                            }
                        }
                    }
                    (true, 0) => {
                        // True Color RLE
                        let mut count = 0;
                        let mut pixel = Vec::new();
                        while count < pixel_count {
                            pixel.truncate(0);
                            copy_true_color(
                                &mut reader,
                                &mut pixel,
                                alpha_at_first,
                                compressed_bpp,
                                bpp,
                            )?;
                            let run_length = read_run_length(&mut reader)?;
                            if run_length > pixel_count - count {
                                return Err(VncError::InvalidImageData);
                            }
                            append_run(&mut pixels, &pixel, run_length);
                            count += run_length;
                        }
                    }
                    (true, 2..=127) => {
                        // Indexed RLE
                        let mut count = 0;
                        while count < pixel_count {
                            let control = byte(&mut reader)?;
                            let longer_than_one = control & 0x80 > 0;
                            let index = control & 0x7f;
                            let run_length = if longer_than_one {
                                read_run_length(&mut reader)?
                            } else {
                                1
                            };
                            if index >= palette_size || run_length > pixel_count - count {
                                return Err(VncError::InvalidImageData);
                            }
                            let start = usize::from(index) * bpp;
                            append_run(&mut pixels, &palette[start..start + bpp], run_length);
                            count += run_length;
                        }
                    }
                    (x, y) => {
                        error!("ZRLE subencoding error {:?}", (x, y));
                        return Err(VncError::InvalidImageData);
                    }
                }
                output_func(VncEvent::RawImage(
                    Rect {
                        x: rect.x + x,
                        y: rect.y + y,
                        width,
                        height,
                    },
                    pixels,
                ))
                .await?;
                x += width;
            }
            y += height;
        }

        if !reader.buffer().is_empty() {
            return Err(VncError::InvalidImageData);
        }
        self.decompressor = Some(reader.into_inner().into_inner()?);

        Ok(())
    }
}
