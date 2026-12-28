// SPDX-License-Identifier: MPL-2.0
//! Opt-in native diagnostics, without a document observer or an extra window.
use std::time::{Duration, Instant};
use winit::window::Window;

use crate::{WINDOW_TITLE, usage::Usage};

#[derive(Default)]
pub(crate) struct Display {
    enabled: bool,
    monitor: Option<Usage>,
    next: Option<Instant>,
    last: String,
}

impl Display {
    pub(crate) fn toggle(&mut self, window: &Window) {
        self.enabled = !self.enabled;
        if !self.enabled {
            self.suspend(window);
        }
    }

    fn suspend(&mut self, window: &Window) {
        self.monitor = None;
        self.next = None;
        if !self.last.is_empty() {
            self.last = String::new();
            window.set_title(WINDOW_TITLE);
        }
    }

    pub(crate) fn poll(
        &mut self,
        window: &Window,
        visible: bool,
        animation: Option<Instant>,
    ) -> Option<Instant> {
        if !self.enabled {
            return animation;
        }
        if !visible {
            self.suspend(window);
            return animation;
        }
        let now = Instant::now();
        let deadline = if let Some(deadline) = self.next.filter(|at| now < *at) {
            deadline
        } else {
            let title = self.monitor.get_or_insert_with(Usage::start).title();
            if title != self.last {
                window.set_title(&title);
                self.last = title;
            }
            let deadline = now + Duration::from_secs(2);
            self.next = Some(deadline);
            deadline
        };
        Some(animation.map_or(deadline, |tick| tick.min(deadline)))
    }
}
