# WebRust2 native

This standalone developer build embeds [Servo 0.9.0](https://github.com/servo/servo/tree/v0.9.0) directly. It owns one winit window, one OpenGL rendering context and one Servo WebView. It runs independently of Astra and the packaged WebRust2 launcher. It needs no separate servoshell download.

**Use only public test pages or your own loopback fixture.** This experimental build runs web content in the application process without a security sandbox. URLs are visible in process arguments. Keep private data, credentials and sensitive links out of this experiment.

## Build on Windows x64

Use Rust 1.101.0 with the x86_64-pc-windows-msvc toolchain, updated Visual Studio 2022 C++ v143 tools, ATL, a Windows SDK at least 10.0.19041, LLVM with clang-cl, lld-link and libclang, CMake, Ninja and Python. See [Servo’s Windows notes](https://book.servo.org/building/windows.html) for SDK and SpiderMonkey troubleshooting. The initial Cargo build needs network access for dependencies and SpiderMonkey artifacts.

Run these commands from this directory in an x64 developer PowerShell so Cargo loads the local LLVM configuration. A short target path helps keep native dependency paths manageable.

~~~powershell
$env:LIBCLANG_PATH = 'C:\Program Files\LLVM\bin'
$env:Path = "$env:LIBCLANG_PATH;$env:Path"
$env:CARGO_TARGET_DIR = 'C:\wr2-target'
cargo +1.101.0 build --locked -j 2
cargo +1.101.0 test --locked -j 2
& "$env:CARGO_TARGET_DIR\debug\webrust2-native.exe" 'https://example.org/'
~~~

Supply exactly one HTTPS URL or a plain HTTP URL with a literal loopback IP such as `http://127.0.0.1:8000/` or `http://[::1]:8000/`. Missing, extra or invalid arguments exit with status 2 before engine startup. The host rejects URL user information, file paths, data URLs and extra switches. It also checks navigation requests exposed to the Servo delegate. This does not filter every redirect or subresource.

For a manual check, use a local page with a link, a text field, scrollable content and an animation. Check typing, clicks, wheel scrolling, resize, minimize, restore, moving between displays and closing the window. An OpenGL-capable display driver is needed. This build omits media playback via GStreamer, WebGL, WebGPU, clipboard integration and browser chrome. Keyboard mapping covers ordinary keys and does not implement full IME composition.

The host exports Surfman’s AMD and NVIDIA high-performance GPU hints. Windows adapter selection and driver policy still apply. The host combines duplicate Servo wakeups and redraw requests. When minimized, at zero size or reported as occluded by winit, it hides the view and stops scheduling animation ticks and presenting frames. Servo can still process network and script work. Restoring the window requests a fresh frame, even when its size stays the same. Visible windows keep painting when they lose focus.

The host limits the back-forward cache to one step in either direction, reduces the HTTP memory cache weight from 5000 to 256 and sets layout and several worker pools to two threads each. Servo uses internal cache weights. These settings do not impose an overall memory ceiling or establish a measured saving.

## License

The native package uses the [Mozilla Public License 2.0](LICENSE). Its window and event integration follows the [Servo Project Developers’ winit example](https://github.com/servo/servo/blob/v0.9.0/components/servo/examples/winit_minimal.rs) under the same license. Cargo.lock records the resolved dependencies, which retain their own licenses.
