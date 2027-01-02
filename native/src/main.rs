// SPDX-License-Identifier: MPL-2.0
// Embedding follows the Servo Project Developers' winit_minimal example (v0.9.0).

#[cfg(feature = "mse")]
mod ad_block;
mod destination;
#[cfg(feature = "mse")]
mod gst_setup;
mod input;
#[cfg(feature = "mse")]
mod memory_report;
#[cfg(feature = "mse")]
mod mse_args;
#[cfg(feature = "mse")]
mod probe;
#[cfg(all(windows, feature = "mse"))]
mod process_heap;
#[cfg(all(windows, feature = "mse"))]
mod tab_pipe;
#[cfg(all(windows, feature = "mse"))]
mod usage;
#[cfg(all(windows, feature = "mse"))]
mod usage_title;
#[cfg(all(windows, feature = "mse"))]
mod x_session;

const WINDOW_TITLE: &str = "WebRust2 • Experimental Servo";

// Export the discrete-GPU hints that surfman checks on hybrid Windows PCs.
// Windows and the driver still determine which adapter is actually used.
// lld discards the macro's .drectve section, so pass the export
// arguments via Cargo and retain only the two actual data symbols here.
#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
pub static mut NvOptimusEnablement: u32 = 1;
#[cfg(target_os = "windows")]
#[unsafe(no_mangle)]
pub static mut AmdPowerXpressRequestHighPerformance: u32 = 1;

use std::cell::Cell;
use std::error::Error;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use euclid::Scale;
#[cfg(feature = "mse")]
use mse_args::CompactGc;
use servo::{
    EventLoopWaker, NavigationRequest, Preferences, RenderingContext, Servo, ServoBuilder, WebView,
    WebViewBuilder, WebViewDelegate, WindowRenderingContext,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

type Failure = Box<dyn Error>;

#[cfg(not(feature = "mse"))]
fn direct_url() -> Url {
    let mut args = std::env::args_os().skip(1);
    let url = match (args.next(), args.next()) {
        (Some(raw), None) => raw.to_str().and_then(destination::parse),
        _ => None,
    };
    let Some(url) = url else {
        eprintln!("{}", destination::USAGE);
        std::process::exit(2);
    };

    url
}

fn main() -> Result<(), Failure> {
    #[cfg(not(feature = "mse"))]
    let url = direct_url();
    #[cfg(feature = "mse")]
    let mse_args::Args {
        url,
        muted,
        lightweight,
        compact_gc,
        memory,
        report,
    } = mse_args::parse().unwrap_or_else(|message| {
        eprintln!("{message}\n{}", mse_args::USAGE);
        std::process::exit(2);
    });
    #[cfg(feature = "mse")]
    gst_setup::configure(muted, lightweight)?;
    #[cfg(feature = "mse")]
    let wrapper = if lightweight && url.host_str() == Some("www.twitch.tv") {
        let player = webrust2_media::Player::parse(url.as_str()).ok_or("Invalid channel")?;
        Some(webrust2_media::loopback::TwitchPage::start(&player, muted)?)
    } else {
        None
    };
    #[cfg(feature = "mse")]
    let url = wrapper.as_ref().map_or(url, |page| page.url().clone());

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "Failed to install the TLS provider")?;
    let event_loop = EventLoop::<Signal>::with_user_event().build()?;
    #[cfg(feature = "mse")]
    let expected = url.as_str().to_owned();
    #[cfg(all(windows, feature = "mse"))]
    let shared = !lightweight
        && report.is_none()
        && !muted
        && tab_pipe::start(event_loop.create_proxy(), &url)?;
    #[cfg(not(all(windows, feature = "mse")))]
    let shared = false;
    let mut app = App {
        launch: Some(Launch {
            slot: u64::from(shared),
            url,
            proxy: event_loop.create_proxy(),
            #[cfg(feature = "mse")]
            muted,
            #[cfg(feature = "mse")]
            diagnostics: report.is_some(),
            #[cfg(feature = "mse")]
            lightweight,
            #[cfg(feature = "mse")]
            compact_gc,
            #[cfg(feature = "mse")]
            youtube_embed: lightweight && wrapper.is_none(),
            #[cfg(feature = "mse")]
            frame_script: wrapper
                .as_ref()
                .filter(|_| report.is_some())
                .map(|page| probe::frame_script(page, muted)),
        }),
        #[cfg(feature = "mse")]
        probe: report
            .map(|file| probe::Probe::new(file, muted, &expected, memory, !lightweight, compact_gc))
            .transpose()?,
        pages: Vec::new(),
        engine: None,
        #[cfg(all(windows, feature = "mse"))]
        maintenance: shared.then(tab_pipe::Maintenance::new),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

#[derive(Debug)]
enum Signal {
    Pump,
    Close(WindowId),
    #[cfg(all(windows, feature = "mse"))]
    OpenTab(u64, Url),
    #[cfg(all(windows, feature = "mse"))]
    NavigateTab(u64, Url),
    #[cfg(all(windows, feature = "mse"))]
    CloseTab(u64),
    #[cfg(all(windows, feature = "mse"))]
    StopHost,
    #[cfg(all(windows, feature = "mse"))]
    HeapOptimization(serde_json::Value),
}

#[derive(Clone)]
struct Wake {
    proxy: EventLoopProxy<Signal>,
    pending: Arc<AtomicBool>,
}

impl EventLoopWaker for Wake {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        // Multiple network and paint threads may wake the same UI batch.
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(Signal::Pump);
        }
    }
}

// The delegate has no back-reference to the view that owns it.
struct Delegate {
    #[cfg(feature = "mse")]
    block_ads: bool,
    #[cfg(feature = "mse")]
    autoplay: bool,
    slot: u64,
    window: Rc<Window>,
    proxy: EventLoopProxy<Signal>,
    visible: Cell<bool>,
    redraw_pending: Cell<bool>,
}

impl Delegate {
    fn redraw(&self) {
        if self.visible.get() && !self.redraw_pending.replace(true) {
            self.window.request_redraw();
        }
    }
}

impl WebViewDelegate for Delegate {
    #[cfg(feature = "mse")]
    fn load_web_resource(&self, _: WebView, load: servo::WebResourceLoad) {
        if self.block_ads {
            ad_block::intercept(load);
        }
    }
    fn notify_new_frame_ready(&self, _: WebView) {
        self.redraw();
    }

    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        #[cfg(all(windows, feature = "mse"))]
        let allowed = self.slot == 0 || x_session::allows_navigation(&request.url);
        #[cfg(not(all(windows, feature = "mse")))]
        let allowed = self.slot == 0;
        if allowed && destination::allowed(&request.url) {
            request.allow();
        } else {
            request.deny();
        }
    }

    fn notify_closed(&self, _: WebView) {
        let _ = self.proxy.send_event(Signal::Close(self.window.id()));
    }
}

struct Launch {
    slot: u64,
    url: Url,
    proxy: EventLoopProxy<Signal>,
    #[cfg(feature = "mse")]
    muted: bool,
    #[cfg(feature = "mse")]
    diagnostics: bool,
    #[cfg(feature = "mse")]
    lightweight: bool,
    #[cfg(feature = "mse")]
    compact_gc: Option<CompactGc>,
    #[cfg(feature = "mse")]
    youtube_embed: bool,
    #[cfg(feature = "mse")]
    frame_script: Option<String>,
}

// Separate WebRender framebuffers, one ANGLE output on the UI thread.
struct Output {
    context: Rc<WindowRenderingContext>,
    bound: std::cell::RefCell<Rc<Window>>,
    failed: Cell<bool>,
}

impl Output {
    fn bind(&self, window: &Rc<Window>, size: PhysicalSize<u32>) -> bool {
        if self.failed.get() || size.width == 0 || size.height == 0 {
            return false;
        }
        let mut bound = self.bound.borrow_mut();
        if bound.id() != window.id() {
            let Ok(handle) = window.window_handle() else {
                return false;
            };
            // Never retry a partial detach or present to the previous HWND.
            self.failed.set(true);
            if self.context.take_window().is_err() || self.context.set_window(handle, size).is_err()
            {
                return false;
            }
            *bound = window.clone();
            self.failed.set(false);
        }
        if self.context.make_current().is_err() {
            return false;
        }
        if self.context.size() != size {
            self.context.resize(size);
        }
        self.context.size() == size
    }
}

struct Page {
    // Drop the view and rendering resources while the native window still exists.
    view: WebView,
    servo: Rc<Servo>,
    context: Rc<WindowRenderingContext>,
    delegate: Rc<Delegate>,
    target: Option<(Rc<Output>, Rc<servo::OffscreenRenderingContext>)>,

    input: input::Input,
    occluded: bool,
    #[cfg(all(windows, feature = "mse"))]
    usage: usage_title::Display,
    #[cfg(all(windows, feature = "mse"))]
    heap_optimization_pending: bool,
    #[cfg(all(windows, feature = "mse"))]
    reported_load: bool,
    #[cfg(all(windows, feature = "mse"))]
    presented: bool,
    hidden_since: Cell<Option<Instant>>,
    activated: Cell<Option<Instant>>,
    headless_trial: bool,
    verify: bool,
    phase: u8,
    created: Instant,
    pixel_pass: bool,
    content_checked: bool,
    lean: bool,
    #[cfg(feature = "mse")]
    embed: Option<servo::UrlRequest>,
}

#[cfg(feature = "mse")]
fn compact_playback(focused: bool) -> bool {
    match std::env::var("WEBRUST2_COMPACT_JS").as_deref() {
        Ok("1") => true,
        Ok("0") => false,
        _ => focused,
    }
}

#[cfg(feature = "mse")]
fn startup_gc(focused: bool) -> bool {
    focused
        && compact_playback(focused)
        && std::env::var_os("WEBRUST2_STARTUP_GC").as_deref() == Some(std::ffi::OsStr::new("1"))
}

#[cfg(feature = "mse")]
fn compact_cache(focused: bool) -> bool {
    match std::env::var("WEBRUST2_COMPACT_CACHE").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => focused,
    }
}

#[cfg(feature = "mse")]
fn compact_media_cache(focused: bool) -> bool {
    let enabled = match std::env::var("WEBRUST2_COMPACT_MEDIA_CACHE").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => focused,
    };
    enabled && compact_cache(focused) && stream_uncached(focused)
}

#[cfg(feature = "mse")]
fn discard_history_documents() -> bool {
    std::env::var("WEBRUST2_DISCARD_HISTORY").as_deref() == Ok("1")
}

#[cfg(feature = "mse")]
fn stream_uncached(focused: bool) -> bool {
    // The diagnostic override allows matched runs on a loopback fixture.
    match std::env::var("WEBRUST2_STREAM_UNCACHED").as_deref() {
        Ok("0") => false,
        Ok("1") => true,
        _ => focused,
    }
}

impl Page {
    fn open(
        event_loop: &ActiveEventLoop,
        launch: Launch,
        engine: &mut Option<Engine>,
    ) -> Result<Self, Failure> {
        let Launch { url, proxy, .. } = launch;
        let lean =
            launch.slot != 0 && std::env::var("WEBRUST2_TAB_MEMORY").as_deref() != Ok("baseline");
        let attributes = Window::default_attributes()
            .with_title(if launch.slot == 0 {
                WINDOW_TITLE.to_owned()
            } else {
                format!("WebRust2 Tab {}", launch.slot)
            })
            .with_visible(launch.slot == 0)
            .with_inner_size(if lean {
                LogicalSize::new(640, 360)
            } else {
                LogicalSize::new(1100, 760)
            });
        let window = Rc::new(event_loop.create_window(attributes)?);
        let size = window.inner_size();
        let size = PhysicalSize::new(size.width.max(1), size.height.max(1));
        let pooled = lean
            && matches!(
                std::env::var("WEBRUST2_TAB_POOL").as_deref(),
                Ok("gpu" | "both")
            );
        let previous = engine.as_ref().and_then(|e| e.output.clone());
        let context = if let Some(shared) = &previous {
            shared.context.clone()
        } else {
            Rc::new(
                WindowRenderingContext::new(
                    event_loop.display_handle()?,
                    window.window_handle()?,
                    size,
                )
                .map_err(|e| format!("Failed to create OpenGL: {e:?}"))?,
            )
        };
        context
            .make_current()
            .map_err(|e| format!("Failed to activate OpenGL: {e:?}"))?;
        let output = previous.or_else(|| {
            pooled.then(|| {
                Rc::new(Output {
                    context: context.clone(),
                    bound: std::cell::RefCell::new(window.clone()),
                    failed: Cell::new(false),
                })
            })
        });
        let target = output
            .as_ref()
            .map(|shared| (shared.clone(), Rc::new(context.offscreen_context(size))));
        #[cfg(feature = "mse")]
        let compact_js = compact_playback(launch.lightweight);
        #[cfg(feature = "mse")]
        let startup_gc = startup_gc(launch.lightweight);
        #[cfg(all(windows, feature = "mse"))]
        let heap_optimization_pending = startup_gc
            && std::env::var_os("WEBRUST2_OPTIMIZE_HEAP").as_deref()
                == Some(std::ffi::OsStr::new("1"));
        #[cfg(all(windows, feature = "mse"))]
        if heap_optimization_pending {
            servo::observe_startup_playback_for_heap_optimization();
        }
        let preferences = Preferences {
            // Keep the baseline interpreter and WebAssembly compiler. The smaller
            // policy skips native baseline JS code for every copy of a script.
            #[cfg(feature = "mse")]
            js_baseline_jit_enabled: !lean
                || std::env::var("WEBRUST2_TAB_MEMORY").as_deref() == Ok("balanced"),
            // The YouTube embed follows an initial blank document. The
            // experiment applies its existing reload-on-history policy to any
            // MSE launch, including instrumented loopback navigation.
            #[cfg(feature = "mse")]
            session_history_max_length: if launch.youtube_embed || discard_history_documents() {
                0
            } else {
                1
            },
            #[cfg(not(feature = "mse"))]
            session_history_max_length: 1,
            // Servo 0.9 measures the HTTP cache using UnitWeighter.
            network_http_cache_size: if pooled {
                24
            } else if cfg!(feature = "mse") {
                64
            } else {
                256
            },
            #[cfg(feature = "mse")]
            network_stream_uncached_bodies: stream_uncached(launch.lightweight),
            #[cfg(feature = "mse")]
            network_compact_response_cache: compact_cache(launch.lightweight),
            #[cfg(feature = "mse")]
            network_skip_media_replay: compact_media_cache(launch.lightweight),
            // Use the supported SpiderMonkey growth parameters for a
            // single media session. The compact player profile keeps both
            // baseline tiers, including the WebAssembly baseline compiler.
            #[cfg(feature = "mse")]
            js_ion_enabled: !compact_js,
            #[cfg(feature = "mse")]
            js_wasm_ion_enabled: !compact_js,
            #[cfg(feature = "mse")]
            js_native_regex_enabled: !compact_js,
            // Each player worker can have its own runtime. Reduce the
            // young generation and trigger collection earlier without a
            // hard cap on live JS objects or WebAssembly allocations.
            #[cfg(feature = "mse")]
            js_mem_gc_max_nursery_mb: if pooled {
                1
            } else if lean || launch.compact_gc == Some(CompactGc::Nursery) {
                2
            } else if compact_js {
                4
            } else if launch.lightweight {
                12
            } else {
                0
            },
            // SpiderMonkey 153.8 rejects 115%. The effective compact defaults
            // in 0.1.8 are 150% at low frequency and 140% at high frequency
            // for both heap classes, because setting the small-heap factor
            // to 140% also clamps the large-heap factor.
            #[cfg(feature = "mse")]
            js_mem_gc_low_frequency_heap_growth: if !lean
                && compact_js
                && launch.compact_gc != Some(CompactGc::Growth)
            {
                150
            } else {
                130
            },
            #[cfg(feature = "mse")]
            js_mem_gc_high_frequency_heap_growth_min: if lean {
                130
            } else if compact_js {
                140
            } else {
                125
            },
            #[cfg(feature = "mse")]
            js_mem_gc_high_frequency_heap_growth_max: if lean {
                130
            } else if compact_js {
                140
            } else {
                175
            },
            #[cfg(feature = "mse")]
            js_mem_gc_high_frequency_low_limit_mb: 32,
            #[cfg(feature = "mse")]
            js_mem_gc_high_frequency_high_limit_mb: 160,
            #[cfg(feature = "mse")]
            js_mem_gc_empty_chunk_count_min: 0,
            #[cfg(feature = "mse")]
            js_mem_gc_shrink_after_playback: startup_gc || lean,
            #[cfg(feature = "mse")]
            js_mem_gc_malloc_threshold_base_mb: if lean
                || launch.compact_gc == Some(CompactGc::Malloc)
            {
                8
            } else if compact_js {
                12
            } else {
                24
            },
            network_local_directory_listing_enabled: false,
            #[cfg(feature = "mse")]
            layout_threads: if launch.lightweight || compact_js {
                1
            } else {
                2
            },
            #[cfg(not(feature = "mse"))]
            layout_threads: 2,
            thread_pool_workers_max: 2,
            thread_pool_async_runtime_workers_max: 2,
            thread_pool_canvas_workers: 2,
            thread_pool_webrender_workers_max: 2,
            #[cfg(feature = "mse")]
            dom_intersection_observer_enabled: true,
            #[cfg(feature = "mse")]
            dom_visual_viewport_enabled: true,
            ..Preferences::default()
        };
        let engine = engine.get_or_insert_with(|| {
            let wake_pending = Arc::new(AtomicBool::new(false));
            let builder = ServoBuilder::default();
            #[cfg(all(windows, feature = "mse"))]
            let builder = if launch.slot != 0 {
                builder.opts(x_session::options())
            } else {
                builder
            };
            let servo = builder
                .preferences(preferences)
                .event_loop_waker(Box::new(Wake {
                    proxy: proxy.clone(),
                    pending: wake_pending.clone(),
                }))
                .build();
            Engine {
                servo: Rc::new(servo),
                output: output.clone(),
                wake_pending,
                proxy: proxy.clone(),
            }
        });
        let servo = engine.servo.clone();
        let delegate = Rc::new(Delegate {
            #[cfg(feature = "mse")]
            block_ads: launch.slot != 0 && ad_block::enabled_for(&url),
            #[cfg(feature = "mse")]
            autoplay: launch.slot != 0
                && std::env::var("WEBRUST2_SMART_AUTOPLAY").as_deref() == Ok("1"),
            slot: launch.slot,
            window,
            proxy,
            visible: Cell::new(true),
            redraw_pending: Cell::new(false),
        });
        #[cfg(feature = "mse")]
        let (url, embed) = if launch.youtube_embed {
            // The registered Astra AppUserModelId identifies our desktop
            // integration. Send only on the validated YouTube embed request.
            let mut request = servo::UrlRequest::new(url);
            request
                .headers
                .insert("referer", webrust2_media::ROOT.parse()?);
            (Url::parse("about:blank")?, Some(request))
        } else {
            (url, None)
        };
        let surface: Rc<dyn RenderingContext> = match &target {
            Some((_, buffer)) => buffer.clone(),
            None => context.clone(),
        };
        let builder = WebViewBuilder::new(&servo, surface)
            .url(url)
            .hidpi_scale_factor(Scale::new(delegate.window.scale_factor() as f32))
            .delegate(delegate.clone());
        #[cfg(feature = "mse")]
        let builder =
            if launch.muted || launch.diagnostics || delegate.autoplay || delegate.block_ads {
                // Servo 0.9 has no per-WebView mute method. Keep the DOM state
                // consistent with the backend mute for newly started media.
                let content = Rc::new(servo::UserContentManager::new(&servo));
                if delegate.autoplay {
                    content.add_script(Rc::new(servo::UserScript::from(include_str!(
                        "x_autoplay.js"
                    ))));
                }
                if delegate.block_ads {
                    ad_block::add_timeline_filter(&content);
                }
                if let Some(script) = launch.frame_script {
                    content.add_script(Rc::new(servo::UserScript::new(script, None)));
                }
                if launch.diagnostics {
                    content.add_script(Rc::new(servo::UserScript::from(include_str!(
                        "probe_issues.js"
                    ))));
                }
                if launch.muted {
                    content.add_script(Rc::new(servo::UserScript::from(
                        r#"for (const name of ["loadstart", "play"]) {
                    document.addEventListener(name, event => {
                        if (event.target instanceof HTMLMediaElement) event.target.muted = true;
                    }, true);
                }"#,
                    )));
                }
                builder.user_content_manager(content)
            } else {
                builder
            };
        let view = builder.build();
        let page = Self {
            view,
            servo,
            context,
            target,
            delegate,
            input: input::Input::default(),
            occluded: false,
            #[cfg(all(windows, feature = "mse"))]
            usage: usage_title::Display::default(),
            #[cfg(all(windows, feature = "mse"))]
            heap_optimization_pending,
            #[cfg(all(windows, feature = "mse"))]
            reported_load: false,
            #[cfg(all(windows, feature = "mse"))]
            presented: false,
            hidden_since: Cell::new(None),
            activated: Cell::new(None),
            headless_trial: lean && std::env::var_os("WEBRUST2_NONINTERACTIVE").is_some(),
            verify: pooled && std::env::var_os("WEBRUST2_VERIFY_SLOTS").is_some(),
            phase: 0,
            created: Instant::now(),
            pixel_pass: false,
            content_checked: false,
            lean,
            #[cfg(feature = "mse")]
            embed,
        };
        page.view.show();
        page.update_surface(page.delegate.window.inner_size());
        page.servo.spin_event_loop();
        Ok(page)
    }

    #[cfg(all(windows, feature = "mse"))]
    fn maybe_optimize_process_heap(&mut self) {
        if !self.heap_optimization_pending || !servo::take_startup_playback_heap_optimization() {
            return;
        }
        self.heap_optimization_pending = false;
        let proxy = self.delegate.proxy.clone();
        if let Err(error) = std::thread::Builder::new()
            .name("webrust2-heap-optimize".into())
            .spawn(move || {
                let _ = proxy.send_event(Signal::HeapOptimization(process_heap::optimize()));
            })
        {
            let _ = self
                .delegate
                .proxy
                .send_event(Signal::HeapOptimization(serde_json::json!({
                    "event": "heapOptimization",
                    "status": "thread_unavailable",
                    "apiSuccess": null,
                    "win32Error": error.raw_os_error(),
                })));
        }
    }

    fn selected(&self) -> bool {
        #[cfg(all(windows, feature = "mse"))]
        if self.headless_trial {
            return tab_pipe::selected(&self.delegate.window);
        }
        self.delegate.window.is_visible() != Some(false)
    }

    #[cfg(feature = "mse")]
    fn sync_media_visibility(&self) {
        if self.delegate.autoplay {
            self.view.evaluate_javascript(
                if self.delegate.visible.get() {
                    "document[Symbol.for('webrust2.xAutoplay')]?.setVisible(true)"
                } else {
                    "document[Symbol.for('webrust2.xAutoplay')]?.setVisible(false)"
                },
                |_| {},
            );
        }
    }
    fn update_surface(&self, size: PhysicalSize<u32>) {
        // A minimized Win32 window can retain nonzero dimensions. Check IsIconic
        // through winit on lifecycle events, never on every animation tick.
        let visible = (!self.lean || self.selected())
            && (self.headless_trial || !self.occluded)
            && size.width != 0
            && size.height != 0
            && self.delegate.window.is_minimized() != Some(true);
        let was_visible = self.delegate.visible.replace(visible);
        #[cfg(feature = "mse")]
        if was_visible != visible {
            self.sync_media_visibility();
        }
        if !visible {
            if was_visible {
                self.delegate.redraw_pending.set(false);
                self.view.hide();
                self.view.set_focused(false);
                self.hidden_since.set(Some(Instant::now()));
            }
            return;
        }

        self.hidden_since.set(None);
        let resized = self.view.rendering_context().size() != size;
        if resized {
            self.view.resize(size);
        }
        if !was_visible {
            self.activated.set(Some(Instant::now()));
            self.view.show();
        }
        if resized || !was_visible {
            self.delegate.redraw();
        }
    }

    fn handle(
        &mut self,
        event: WindowEvent,
        #[cfg(feature = "mse")] probe: Option<&mut probe::Probe>,
    ) {
        match event {
            WindowEvent::RedrawRequested => {
                self.delegate.redraw_pending.set(false);
                if self.delegate.visible.get() && (!self.lean || self.selected()) {
                    let size = self.delegate.window.inner_size();
                    if let Some((output, buffer)) = &self.target {
                        if !output.bind(&self.delegate.window, size) {
                            return;
                        }
                        if buffer.size() != size {
                            self.view.resize(size);
                        }
                    }
                    self.view.paint();
                    if let Some((_, buffer)) = &self.target {
                        let Some(blit) = buffer.render_to_parent_callback() else {
                            return;
                        };
                        #[cfg(all(windows, feature = "mse"))]
                        if self.phase == 2 && !self.pixel_pass {
                            tab_pipe::verify_pixel(self, true);
                        }
                        // Servo's parent callback clears the currently bound
                        // target before it binds READ and DRAW. Preserve the
                        // source framebuffer by binding the window first.
                        self.context.prepare_for_rendering();
                        blit(
                            &self.context.glow_gl_api(),
                            euclid::rect(0, 0, size.width as i32, size.height as i32),
                        );
                    }
                    #[cfg(feature = "mse")]
                    if let Some(probe) = probe {
                        probe.painted(&self.view, &self.context);
                    }
                    #[cfg(all(windows, feature = "mse"))]
                    if self.phase == 2 && !self.pixel_pass {
                        self.pixel_pass = tab_pipe::verify_pixel(self, false);
                    }
                    self.delegate.window.pre_present_notify();
                    self.context.present();
                    #[cfg(all(windows, feature = "mse"))]
                    if self.target.is_some() && !self.presented {
                        self.presented = tab_pipe::set_property(
                            &self.delegate.window,
                            c"WebRust2.PooledPresent",
                            1,
                        );
                    }
                }
            }
            WindowEvent::Resized(size) => self.update_surface(size),
            WindowEvent::Occluded(occluded) => {
                self.occluded = occluded;
                self.update_surface(self.delegate.window.inner_size());
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.view
                    .set_hidpi_scale_factor(Scale::new(scale_factor as f32));
                self.delegate.redraw();
            }
            #[cfg(all(windows, feature = "mse"))]
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if event.logical_key == winit::keyboard::NamedKey::F8 => {
                if self.delegate.slot == 0
                    && !is_synthetic
                    && event.state.is_pressed()
                    && !event.repeat
                {
                    self.usage.toggle(&self.delegate.window);
                }
            }
            WindowEvent::Focused(focused) => {
                self.update_surface(self.delegate.window.inner_size());
                self.view
                    .set_focused(focused && self.delegate.visible.get());
                if !focused {
                    self.input = input::Input::default();
                }
            }
            event => {
                if let Some(input) = self.input.translate(event) {
                    self.view.notify_input_event(input);
                }
            }
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        if self.target.is_some() {
            self.delegate.window.set_visible(false);
        }
    }
}

struct Engine {
    servo: Rc<Servo>,
    output: Option<Rc<Output>>,
    wake_pending: Arc<AtomicBool>,
    #[allow(dead_code)]
    proxy: EventLoopProxy<Signal>,
}

struct App {
    launch: Option<Launch>,
    #[cfg(feature = "mse")]
    probe: Option<probe::Probe>,
    pages: Vec<Page>,
    engine: Option<Engine>,
    #[cfg(all(windows, feature = "mse"))]
    maintenance: Option<tab_pipe::Maintenance>,
    error: Option<Failure>,
}

impl App {
    fn close_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        if let Some(i) = self.pages.iter().position(|p| p.delegate.window.id() == id) {
            // The parent owns the shared job and may already have queued the next view.
            if self.pages[i].delegate.slot == 0 {
                event_loop.exit()
            } else {
                self.pages.remove(i);
            }
        }
    }
}

impl ApplicationHandler<Signal> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(launch) = self.launch.take() else {
            return;
        };
        match Page::open(event_loop, launch, &mut self.engine) {
            Ok(page) => self.pages.push(page),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, signal: Signal) {
        match signal {
            Signal::Close(id) => self.close_window(event_loop, id),
            #[cfg(all(windows, feature = "mse"))]
            Signal::StopHost => event_loop.exit(),
            #[cfg(all(windows, feature = "mse"))]
            Signal::OpenTab(slot, url) => {
                let Some(engine) = &self.engine else {
                    return event_loop.exit();
                };
                let launch = Launch {
                    slot,
                    url,
                    proxy: engine.proxy.clone(),
                    muted: false,
                    diagnostics: false,
                    lightweight: false,
                    compact_gc: None,
                    youtube_embed: false,
                    frame_script: None,
                };
                if let Ok(page) = Page::open(event_loop, launch, &mut self.engine) {
                    self.pages.push(page);
                }
            }
            #[cfg(all(windows, feature = "mse"))]
            Signal::NavigateTab(slot, url) => {
                if let Some(page) = self
                    .pages
                    .iter_mut()
                    .find(|page| page.delegate.slot == slot)
                {
                    page.view.load(url);
                    page.reported_load = false;
                }
            }
            #[cfg(all(windows, feature = "mse"))]
            Signal::CloseTab(slot) => {
                self.pages.retain(|page| page.delegate.slot != slot);
            }
            #[cfg(all(windows, feature = "mse"))]
            Signal::HeapOptimization(event) => {
                if let Some(probe) = &mut self.probe {
                    if let Err(error) = probe.heap_optimization(event) {
                        self.error = Some(error.into());
                        event_loop.exit();
                    }
                } else {
                    use std::io::Write;
                    let _ = writeln!(std::io::stderr().lock(), "{event}");
                }
            }
            Signal::Pump => {
                // Re-arm before draining so work arriving mid-drain can wake us again.
                if let Some(engine) = &self.engine {
                    engine.wake_pending.swap(false, Ordering::AcqRel);
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => {
                self.close_window(event_loop, id)
            }
            event => {
                if let Some(page) = self.pages.iter_mut().find(|p| p.delegate.window.id() == id) {
                    if page.delegate.slot != 0
                        && matches!(
                            &event,
                            WindowEvent::RedrawRequested
                                | WindowEvent::Resized(_)
                                | WindowEvent::ScaleFactorChanged { .. }
                        )
                        && page.context.make_current().is_err()
                    {
                        return;
                    }
                    #[cfg(feature = "mse")]
                    page.handle(event, self.probe.as_mut());
                    #[cfg(not(feature = "mse"))]
                    page.handle(event);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(engine) = &self.engine else { return };
        // Queue show/resize before processing the compositor turn. Do not
        // spend a turn servicing a stale surface after the parent changed.
        for page in &self.pages {
            if page.lean && page.selected() != page.delegate.visible.get() {
                page.update_surface(page.delegate.window.inner_size());
            }
        }
        let now = Instant::now();
        for page in &mut self.pages {
            if !page.delegate.visible.get() {
                page.input.cancel_scroll();
            } else if let Some(frame) = page.input.take_scroll_frame(now) {
                page.view.notify_input_event(frame);
            }
        }
        engine.servo.spin_event_loop();
        let mut earliest: Option<Instant> = None;
        #[cfg(all(windows, feature = "mse"))]
        if let Some(maintenance) = &mut self.maintenance {
            earliest = Some(maintenance.tick(&engine.servo, &self.pages));
        }
        for page in &mut self.pages {
            // A Win32 parent can be hidden without sending Occluded to its child.
            if page.lean && page.selected() != page.delegate.visible.get() {
                page.update_surface(page.delegate.window.inner_size());
            }
            #[cfg(all(windows, feature = "mse"))]
            {
                if !page.delegate.visible.get()
                    && page
                        .hidden_since
                        .get()
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(500))
                {
                    page.hidden_since.set(None);
                    if let Some((_, buffer)) = &page.target {
                        buffer.park_backing_store();
                    }
                }
                if page.headless_trial
                    && !page.content_checked
                    && page.reported_load
                    && page.created.elapsed() >= Duration::from_secs(23)
                {
                    page.content_checked = true;
                    tab_pipe::content_check(page);
                }
                if page.verify && page.reported_load {
                    if page.phase == 0 && page.created.elapsed() >= Duration::from_secs(15) {
                        page.phase = 1;
                        tab_pipe::verify_state(page, true);
                    } else if page.phase == 1 && page.created.elapsed() >= Duration::from_secs(21) {
                        page.phase = 2;
                        tab_pipe::verify_state(page, false);
                        page.delegate.redraw();
                    }
                }
                // Request a short burst of compositor turns after activation.
                // Only draw on actual invalidation. Replaying stale frames can
                // block on Present and starve the new scene, especially on ANGLE.
                if page.target.is_some()
                    && page.delegate.visible.get()
                    && page
                        .activated
                        .get()
                        .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
                {
                    let tick = Instant::now() + Duration::from_millis(16);
                    earliest = Some(earliest.map_or(tick, |at| at.min(tick)));
                }
                if page.headless_trial
                    && page.delegate.visible.get()
                    && page.delegate.redraw_pending.get()
                {
                    page.handle(WindowEvent::RedrawRequested, None);
                }
                page.maybe_optimize_process_heap();
                // Presence only. Never publish page text, URLs or account information.
                if page.delegate.slot != 0
                    && !page.reported_load
                    && page.view.load_status() == servo::LoadStatus::Complete
                    && page
                        .view
                        .url()
                        .is_some_and(|u| u.scheme() == "https" && u.host_str() == Some("x.com"))
                {
                    page.sync_media_visibility();
                    page.reported_load = tab_pipe::mark_loaded(&page.delegate.window);
                }
            }
            #[cfg(feature = "mse")]
            if page.view.load_status() == servo::LoadStatus::Complete
                && let Some(request) = page.embed.take()
            {
                page.view.load_request(request);
            }
            let next = (page.delegate.visible.get() && page.view.animating())
                .then(|| Instant::now() + Duration::from_millis(16));
            #[cfg(feature = "mse")]
            let next = if let Some(probe) = &mut self.probe {
                match probe.poll(&page.view, &page.servo) {
                    Ok(Some(deadline)) => Some(next.map_or(deadline, |tick| tick.min(deadline))),
                    Ok(None) => {
                        // Windows can dispatch another about_to_wait while exiting.
                        self.probe = None;
                        return event_loop.exit();
                    }
                    Err(error) => {
                        self.error = Some(error.into());
                        return event_loop.exit();
                    }
                }
            } else {
                next
            };
            #[cfg(all(windows, feature = "mse"))]
            let next = page
                .usage
                .poll(&page.delegate.window, page.delegate.visible.get(), next);
            if let Some(at) = page.input.scroll_deadline() {
                earliest = Some(earliest.map_or(at, |t| t.min(at)));
            }
            if let Some(at) = next {
                earliest = Some(earliest.map_or(at, |t| t.min(at)));
            }
        }
        event_loop.set_control_flow(earliest.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.pages.clear();
        self.engine = None;
    }
}
