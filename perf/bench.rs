use std::{cell::RefCell, io::Write, time::Instant};
use vnc::{PixelFormat, Rect, VncError, VncEvent};
// Compile the original and patched codec in the same binary. The registry
// package is a separate dependency of this tiny benchmark workspace.
mod old {
    fn uninit_vec(n: usize) -> Vec<u8> {
        vec![0; n]
    }
    mod zlib {
        include!(concat!(env!("VNC_BASELINE"), "/src/codec/zlib.rs"));
    }
    pub mod zrle {
        include!(concat!(env!("VNC_BASELINE"), "/src/codec/zrle.rs"));
    }
}
mod fast {
    fn uninit_vec(n: usize) -> Vec<u8> {
        vec![0; n]
    }
    mod zlib {
        include!("../vendor/vnc-rs/src/codec/zlib.rs");
    }
    pub mod zrle {
        include!("../vendor/vnc-rs/src/codec/zrle.rs");
    }
}
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };

    for kind in [
        "noise",
        "gradient",
        "palette",
        "solid",
        "rle",
        "indexed_run",
    ] {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut pos = 0;
        let mut frames = vec![];
        let mut seed = 17u32;
        for frame in 0..8 {
            let mut data = vec![];
            for y in (0..1080).step_by(64) {
                for x in (0..1920).step_by(64) {
                    let h = 64.min(1080 - y);
                    match kind {
                        "rle" | "indexed_run" => {
                            let count = 64 * h;
                            if kind == "rle" {
                                data.extend([128, 10, 20, 30]);
                            } else {
                                data.extend([130, 10, 20, 30, 40, 50, 60, 129]);
                            }
                            let mut n = count - 1;
                            while n >= 255 {
                                data.push(255);
                                n -= 255;
                            }
                            data.push(n as u8);
                        }
                        "palette" => {
                            data.extend([2, 10, 20, 30, 40, 50, 60]);
                            data.extend((0..8 * h).map(|i| (i + frame + x) as u8));
                        }
                        "solid" => data.extend([1, x as u8, y as u8, frame as u8]),
                        _ => {
                            data.push(0);
                            for i in 0..64 * h {
                                if kind == "noise" {
                                    seed ^= seed << 13;
                                    seed ^= seed >> 17;
                                    seed ^= seed << 5;
                                    data.extend_from_slice(&seed.to_le_bytes()[..3]);
                                } else {
                                    data.extend([
                                        (x + i % 64 + frame) as u8,
                                        (y + i / 64) as u8,
                                        (i + frame) as u8,
                                    ]);
                                }
                            }
                        }
                    }
                }
            }
            z.write_all(&data).unwrap();
            z.flush().unwrap();
            let b = &z.get_ref()[pos..];
            let mut f = (b.len() as u32).to_be_bytes().to_vec();
            f.extend(b);
            frames.push(f);
            pos = z.get_ref().len();
        }
        let mut a = old::zrle::Decoder::new();
        let mut b = fast::zrle::Decoder::new();

        let mut times = [vec![], vec![]];
        for (i, f) in frames.iter().enumerate() {
            macro_rules! decode {
                ($d:ident,$j:expr) => {{
                    let out = RefCell::new(Vec::with_capacity(510));
                    let t = Instant::now();
                    $d.decode(&PixelFormat::bgra(), &rect, &mut &f[..], &|ev| {
                        if let VncEvent::RawImage(r, v) = ev {
                            out.borrow_mut().push((r.x, r.y, r.width, r.height, v))
                        }
                        std::future::ready(Ok(()))
                    })
                    .await
                    .unwrap();
                    if i > 0 {
                        times[$j].push(t.elapsed().as_micros())
                    }
                    out.into_inner()
                }};
            }
            let (l, r) = {
                if i % 2 == 0 {
                    (decode!(a, 0), decode!(b, 1))
                } else {
                    let r = decode!(b, 1);
                    (decode!(a, 0), r)
                }
            };
            assert!(l == r && l.len() == 510);
        }
        for t in &mut times {
            t.sort()
        }
        println!(
            "{kind} old {} us new {} us {:.2}x",
            times[0][3],
            times[1][3],
            times[0][3] as f64 / times[1][3] as f64
        );
    }
}
