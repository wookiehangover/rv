# RV Windows performance build

Based on madeye/rv 2f620fb. The application code at this revision matches v0.2.0 before local edits. The Windows GUI uses the release subsystem and the same RV-VNC-Viewer.exe name as the fixed-refresh NVIDIA profile.

## Test results

The 1080p synthetic ZRLE loopback test measured 62.40 ms for the installed release and 31.32 ms for this build. The median covers 24 updates after two warmups. The server waits for an update request and times from sending the response to observing a changed center pixel in the session window. This includes window sampling overhead, excludes the Mac and network, and can detect a partial frame. It does not measure sustained FPS. A second sequence alternating full and partial frames verified visible updates across mode changes.

The 3840 by 2160 CPU snapshot benchmark had 31 timed iterations per case, alternating order. A 32-row change within one cached band took 0.075 ms versus 5.811 ms. Crossing two bands took 0.113 ms versus 5.525 ms. A 720-row change took 2.642 ms versus 5.942 ms. Full-screen copies took 4.838 ms versus 4.746 ms. The first sparse change after a single-texture frame seeds all bands. These timings exclude GPU work.

The in-tree decoder comparison checks every rectangle and output byte for six synthetic ZRLE patterns over a continuous stream. Median speedups ranged from 1.39x to 4.36x on the recorded run. Results depend on encoding, server workload and CPU. Raw and Tight do not use this decoder.

## Reproduce on Windows

Use a Windows Rust MSVC toolchain (tested with Rust 1.100.0), Visual Studio C++ tools, Windows SDK and Strawberry Perl. Run from the repository root in PowerShell.

    $env:OPENSSL_NO_ASM="1"
    $env:CARGO_PROFILE_RELEASE_OPT_LEVEL="2"
    $env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS="64"
    cargo build --release --locked
    cargo test --release --locked -p rv-session --lib
    cargo test --release --locked -p rv-session --lib snapshot_cost -- --ignored --nocapture
    ./perf/compare.ps1

The loopback check needs Python 3, a visible 1280 by 800 RV session window at 100% display scale, and an absolute executable path. It opens a temporary local viewer and closes only that test process's windows. The script uses an in-memory Windows client capture and checks one pixel. It saves no images. Keep the executable name constant for both tests to use the same NVIDIA profile.

    python perf/loopback.py "C:\path\to\RV-VNC-Viewer.exe"
    python perf/loopback.py "C:\path\to\RV-VNC-Viewer.exe" --mixed

The local crate in vendor/vnc-rs comes from vnc-rs 0.5.3. Only the network reader, ZRLE decoder and its zlib reader were modified. Its original licenses are included.
