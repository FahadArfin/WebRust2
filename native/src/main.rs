// SPDX-License-Identifier: MPL-2.0
// Embedding follows the Servo Project Developers' winit_minimal example (v0.9.0).

mod destination;
mod input;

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

use std::error::Error;
use std::rc::Rc;
use std::time::{Duration, Instant};

use euclid::Scale;
use servo::{
    EventLoopWaker, NavigationRequest, Preferences, RenderingContext, Servo, ServoBuilder, WebView,
    WebViewBuilder, WebViewDelegate, WindowRenderingContext,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

type Failure = Box<dyn Error>;

fn main() -> Result<(), Failure> {
    let mut args = std::env::args_os().skip(1);
    let url = match (args.next(), args.next()) {
        (Some(raw), None) => raw.to_str().and_then(destination::parse),
        _ => None,
    };
    let Some(url) = url else {
        eprintln!("{}", destination::USAGE);
        std::process::exit(2);
    };

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "Failed to install the TLS provider")?;
    let event_loop = EventLoop::<Signal>::with_user_event().build()?;
    let mut app = App {
        launch: Some((url, event_loop.create_proxy())),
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
struct Wake(EventLoopProxy<Signal>);

impl EventLoopWaker for Wake {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        let _ = self.0.send_event(Signal::Pump);
    }
}

// The delegate has no back-reference to the view that owns it.
struct Delegate {
    window: Rc<Window>,
    proxy: EventLoopProxy<Signal>,
}

impl WebViewDelegate for Delegate {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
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

struct Page {
    // Drop the view and rendering resources while the native window still exists.
    view: WebView,
    servo: Servo,
    context: Rc<WindowRenderingContext>,
    window: Rc<Window>,
    input: input::Input,
    minimized: bool,
}

impl Page {
    fn open(
        event_loop: &ActiveEventLoop,
        url: Url,
        proxy: EventLoopProxy<Signal>,
    ) -> Result<Self, Failure> {
        let attributes = Window::default_attributes()
            .with_title("WebRust2 • Experimental Servo")
            .with_inner_size(LogicalSize::new(1100, 760));
        let window = Rc::new(event_loop.create_window(attributes)?);
        let context = Rc::new(
            WindowRenderingContext::new(
                event_loop.display_handle()?,
                window.window_handle()?,
                window.inner_size(),
            )
            .map_err(|e| format!("Failed to create the OpenGL rendering context: {e:?}"))?,
        );
        context
            .make_current()
            .map_err(|e| format!("Failed to activate OpenGL: {e:?}"))?;
        let preferences = Preferences {
            session_history_max_length: 1,
            network_http_cache_size: 512,
            network_local_directory_listing_enabled: false,
            layout_threads: 2,
            thread_pool_workers_max: 2,
            thread_pool_async_runtime_workers_max: 2,
            thread_pool_canvas_workers: 2,
            thread_pool_webrender_workers_max: 2,
            ..Preferences::default()
        };
        let servo = ServoBuilder::default()
            .preferences(preferences)
            .event_loop_waker(Box::new(Wake(proxy.clone())))
            .build();
        let view = WebViewBuilder::new(&servo, context.clone())
            .url(url)
            .hidpi_scale_factor(Scale::new(window.scale_factor() as f32))
            .delegate(Rc::new(Delegate {
                window: window.clone(),
                proxy,
            }))
            .build();
        view.show();
        servo.spin_event_loop();
        Ok(Self {
            view,
            servo,
            context,
            window,
            input: input::Input::default(),
            minimized: false,
        })
    }

    fn handle(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::RedrawRequested if !self.minimized => {
                self.view.paint();
                self.window.pre_present_notify();
                self.context.present();
            }
            WindowEvent::Resized(size) => {
                self.minimized = size.width == 0 || size.height == 0;
                if self.minimized {
                    self.view.hide();
                } else {
                    self.view.resize(size);
                    self.view.show();
                    self.window.request_redraw();
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.view
                    .set_hidpi_scale_factor(Scale::new(scale_factor as f32));
                self.window.request_redraw();
            }
            WindowEvent::Focused(focused) => {
                self.view.set_focused(focused);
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
    launch: Option<(Url, EventLoopProxy<Signal>)>,
    page: Option<Page>,
    error: Option<Failure>,
}

impl ApplicationHandler<Signal> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some((url, proxy)) = self.launch.take() else {
            return;
        };
        match Page::open(event_loop, url, proxy) {
            Ok(page) => self.page = Some(page),
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, signal: Signal) {
        if matches!(signal, Signal::Close) {
            event_loop.exit();
        }
        // A Pump wakes the loop. Drain Servo once per batch in about_to_wait.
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
        event_loop.set_control_flow(if !page.minimized && page.view.animating() {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16))
        } else {
            ControlFlow::Wait
        });
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.page = None;
    }
}
