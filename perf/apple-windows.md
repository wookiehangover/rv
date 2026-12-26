# RV for Windows with native Apple High Performance

Run RV-VNC-Viewer.exe with the four FFmpeg DLLs beside it. The address book and the desktop use the same RV process. No additional Mac application is needed.

Right-click your Mac and select Apple High Performance, or change Connection mode in Properties. Enter the Mac account credentials and choose Connect to Mac. The saved mode is retained. Apple passwords are held only for the current session window, including manual reconnect. Close the window to end that session. Old HEVC and AVC settings migrate to Automatic. Standard VNC remains available.

Use Copy and Paste on the toolbar or in the F8 menu. RV sends Command shortcuts for Apple High Performance and macOS Screen Sharing servers advertising RFB 003.889. Other servers get Ctrl shortcuts. Paste sends local text first when available. With no local text it uses the remote clipboard. Apple High Performance accepts up to 65,490 Latin-1 characters. View-only sessions disable these actions.

The toolbar and session menu handle fit, actual size, stretch, fullscreen, clipboard, disconnect and reconnect. Session information reports the decoder and network round-trip time. Automatic tries NVIDIA NVDEC and can fall back to CPU. Software forces CPU decoding.

The Apple transport requests 1920 by 1080 at 60 fps with HEVC 4:4:4. The server determines the actual mode and may switch to a virtual display or blank its local screen. This build does not offer AVC or audio playback. One Apple session can bind the media ports at a time. Use IPv4 and allow TCP 5900 and UDP 5900 and 5901 on the private network. No public port forwarding is needed. Close any other HP viewer first.

## Source and licenses

This local RV adaptation combines madeye/rv 2f620fb and Rust components adapted from ossmalaysia/macvnc 6557bd4eb2791f28c1cf00989c8a028fef20e497. The combined build is AGPL-3.0-or-later. The original notices and licenses are preserved. RV uses the MacVNC protocol, media and session modules, with decoder reporting for the RV toolbar and the RV name in the media offer. No MacVNC executable, updater or external viewer is included. The FFmpeg 7.1.5 LGPL shared libraries are from the verified Windows x64 MacVNC v0.1.15 release. See the bundled notices for provenance and codec source references.

This repository contains the application source, adapted Rust modules, tests and Cargo lockfile. For Windows x64, place avcodec-61.dll, avutil-59.dll, swresample-5.dll and swscale-8.dll from the [FFmpeg 7.1.5 shared build](../vendor/macvnc/THIRD_PARTY.md#ffmpeg-runtime) beside the executable. The DLLs are separate downloads. Build with Rust 1.100 MSVC, Visual Studio C++ tools, the Windows SDK and Strawberry Perl. Set OPENSSL_NO_ASM=1 for builds without NASM. Run cargo build --release --locked -p rv-app and place target/release/rv.exe next to the DLLs as RV-VNC-Viewer.exe. Run `cargo test --locked --workspace --lib --bins` for regression tests. Release-mode UI tests need `--config profile.release.package.gpui-pre.debug-assertions=true --config profile.release.package.gpui-pre-macros.debug-assertions=true` so GPUI records button bounds. To test the native decoder set MACVNC_FFMPEG_DIR to the absolute runtime directory and run cargo test --release --locked -p hp-media --test native_decode -- --ignored --test-threads=1. Set MACVNC_REQUIRE_NVDEC=1 to require NVIDIA support.
