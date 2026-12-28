// SPDX-License-Identifier: MPL-2.0
// Embedding follows the Servo Project Developers' winit_minimal example (v0.9.0).

mod destination;
#[cfg(feature = "mse")]
mod gst_setup;
mod input;
#[cfg(feature = "mse")]
mod mse_args;
#[cfg(feature = "mse")]
mod probe;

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
    let mse_args::Args { url, muted, report } = mse_args::parse().unwrap_or_else(|message| {
        eprintln!("{message}\n{}", mse_args::USAGE);
        std::process::exit(2);
    });
    #[cfg(feature = "mse")]
    gst_setup::configure(muted)?;

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "Failed to install the TLS provider")?;
    let event_loop = EventLoop::<Signal>::with_user_event().build()?;
    let mut app = App {
        launch: Some(Launch {
            url,
            proxy: event_loop.create_proxy(),
            #[cfg(feature = "mse")]
            muted,
        }),
        #[cfg(feature = "mse")]
        probe: report
            .map(|file| probe::Probe::new(file, muted))
            .transpose()?,
        page: None,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

#[derive(Debug)]
enum Signal {
    Pump,
    Close,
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
    window: Window,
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
    fn notify_new_frame_ready(&self, _: WebView) {
        self.redraw();
    }

    fn request_navigation(&self, _: WebView, request: NavigationRequest) {
        if destination::allowed(&request.url) {
            request.allow();
        } else {
            request.deny();
        }
    }

    fn notify_closed(&self, _: WebView) {
        let _ = self.proxy.send_event(Signal::Close);
    }
}

struct Launch {
    url: Url,
    proxy: EventLoopProxy<Signal>,
    #[cfg(feature = "mse")]
    muted: bool,
}

struct Page {
    // Drop the view and rendering resources while the native window still exists.
    view: WebView,
    servo: Servo,
    context: Rc<WindowRenderingContext>,
    delegate: Rc<Delegate>,
    wake_pending: Arc<AtomicBool>,
    input: input::Input,
    occluded: bool,
}

impl Page {
    fn open(event_loop: &ActiveEventLoop, launch: Launch) -> Result<Self, Failure> {
        let Launch { url, proxy, .. } = launch;
        let attributes = Window::default_attributes()
            .with_title("WebRust2 • Experimental Servo")
            .with_inner_size(LogicalSize::new(1100, 760));
        let window = event_loop.create_window(attributes)?;
        // Servo rejects empty surfaces. A window launched minimized may have no client area yet.
        let size = window.inner_size();
        let context = Rc::new(
            WindowRenderingContext::new(
                event_loop.display_handle()?,
                window.window_handle()?,
                PhysicalSize::new(size.width.max(1), size.height.max(1)),
            )
            .map_err(|e| format!("Failed to create the OpenGL rendering context: {e:?}"))?,
        );
        context
            .make_current()
            .map_err(|e| format!("Failed to activate OpenGL: {e:?}"))?;
        let preferences = Preferences {
            session_history_max_length: 1,
            // Servo 0.9 measures the HTTP cache using UnitWeighter.
            network_http_cache_size: 256,
            network_local_directory_listing_enabled: false,
            layout_threads: 2,
            thread_pool_workers_max: 2,
            thread_pool_async_runtime_workers_max: 2,
            thread_pool_canvas_workers: 2,
            thread_pool_webrender_workers_max: 2,
            ..Preferences::default()
        };
        let wake_pending = Arc::new(AtomicBool::new(false));
        let servo = ServoBuilder::default()
            .preferences(preferences)
            .event_loop_waker(Box::new(Wake {
                proxy: proxy.clone(),
                pending: wake_pending.clone(),
            }))
            .build();
        let delegate = Rc::new(Delegate {
            window,
            proxy,
            visible: Cell::new(true),
            redraw_pending: Cell::new(false),
        });
        let builder = WebViewBuilder::new(&servo, context.clone())
            .url(url)
            .hidpi_scale_factor(Scale::new(delegate.window.scale_factor() as f32))
            .delegate(delegate.clone());
        #[cfg(feature = "mse")]
        let builder = if launch.muted {
            // Servo 0.9 has no per-WebView mute method. Keep the DOM state
            // consistent with the backend mute for newly started media.
            let content = Rc::new(servo::UserContentManager::new(&servo));
            content.add_script(Rc::new(servo::UserScript::from(
                r#"for (const name of ["loadstart", "play"]) {
                    document.addEventListener(name, event => {
                        if (event.target instanceof HTMLMediaElement) event.target.muted = true;
                    }, true);
                }"#,
            )));
            builder.user_content_manager(content)
        } else {
            builder
        };
        let view = builder.build();
        let page = Self {
            view,
            servo,
            context,
            delegate,
            wake_pending,
            input: input::Input::default(),
            occluded: false,
        };
        page.view.show();
        page.update_surface(page.delegate.window.inner_size());
        page.servo.spin_event_loop();
        Ok(page)
    }

    fn update_surface(&self, size: PhysicalSize<u32>) {
        // A minimized Win32 window can retain nonzero dimensions. Check IsIconic
        // through winit on lifecycle events, never on every animation tick.
        let visible = !self.occluded
            && size.width != 0
            && size.height != 0
            && self.delegate.window.is_minimized() != Some(true);
        let was_visible = self.delegate.visible.replace(visible);
        if !visible {
            if was_visible {
                self.delegate.redraw_pending.set(false);
                self.view.hide();
            }
            return;
        }

        let resized = self.context.size() != size;
        if resized {
            self.view.resize(size);
        }
        if !was_visible {
            self.view.show();
        }
        if resized || !was_visible {
            self.delegate.redraw();
        }
    }

    fn handle(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested => {
                self.delegate.redraw_pending.set(false);
                if self.delegate.visible.get() {
                    self.view.paint();
                    self.delegate.window.pre_present_notify();
                    self.context.present();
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
            WindowEvent::Focused(focused) => {
                self.view.set_focused(focused);
                self.update_surface(self.delegate.window.inner_size());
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

struct App {
    launch: Option<Launch>,
    #[cfg(feature = "mse")]
    probe: Option<probe::Probe>,
    page: Option<Page>,
    error: Option<Failure>,
}

impl ApplicationHandler<Signal> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(launch) = self.launch.take() else {
            return;
        };
        match Page::open(event_loop, launch) {
            Ok(page) => self.page = Some(page),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, signal: Signal) {
        match signal {
            Signal::Close => event_loop.exit(),
            Signal::Pump => {
                // Re-arm before draining so work arriving mid-drain can wake us again.
                if let Some(page) = &self.page {
                    page.wake_pending.swap(false, Ordering::AcqRel);
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested | WindowEvent::Destroyed => event_loop.exit(),
            event => {
                if let Some(page) = self.page.as_mut() {
                    page.handle(event);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(page) = &self.page else { return };
        page.servo.spin_event_loop();
        let next = (page.delegate.visible.get() && page.view.animating())
            .then(|| Instant::now() + Duration::from_millis(16));
        #[cfg(feature = "mse")]
        let next = if let Some(probe) = &mut self.probe {
            match probe.poll(&page.view) {
                Ok(Some(deadline)) => Some(next.map_or(deadline, |tick| tick.min(deadline))),
                Ok(None) => return event_loop.exit(),
                Err(error) => {
                    self.error = Some(error.into());
                    return event_loop.exit();
                }
            }
        } else {
            next
        };
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.page = None;
    }
}
