// SPDX-License-Identifier: MPL-2.0

use std::time::{Duration, Instant};

use servo::{
    Code, DevicePoint, InputEvent, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton,
    MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, NamedKey,
    WheelDelta, WheelEvent, WheelMode,
};
use winit::event::{
    ElementState, KeyEvent, MouseButton as Button, MouseScrollDelta, TouchPhase, WindowEvent,
};
use winit::keyboard::{Key as LogicalKey, KeyLocation, NamedKey as Named, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

const SCROLL_FRAME_INTERVAL: Duration = Duration::from_nanos(16_666_667);
// Emit the first step immediately and ease out over the next five frames.
const SCROLL_WEIGHTS: [f64; 6] = [0.36, 0.25, 0.17, 0.11, 0.07, 0.04];

#[derive(Default)]
pub struct Input {
    point: DevicePoint,
    modifiers: Modifiers,
    scroll: Option<ScrollAnimation>,
}

struct ScrollAnimation {
    point: DevicePoint,
    next_frame: Instant,
    steps: [(f64, f64); SCROLL_WEIGHTS.len()],
}

impl Input {
    pub fn scroll_deadline(&self) -> Option<Instant> {
        self.scroll.as_ref().map(|scroll| scroll.next_frame)
    }

    pub fn cancel_scroll(&mut self) {
        self.scroll = None;
    }

    pub fn take_scroll_frame(&mut self, now: Instant) -> Option<InputEvent> {
        let scroll = self.scroll.as_mut()?;
        if now < scroll.next_frame {
            return None;
        }

        // Coalesce an overdue turn into one packet after a slow paint or a stall.
        let elapsed_frames =
            (now - scroll.next_frame).as_nanos() / SCROLL_FRAME_INTERVAL.as_nanos();
        let count = 1 + elapsed_frames.min((scroll.steps.len() - 1) as u128) as usize;
        let (x, y) = scroll.steps[..count]
            .iter()
            .fold((0., 0.), |(x, y), &(dx, dy)| (x + dx, y + dy));
        scroll.steps.rotate_left(count);
        let len = scroll.steps.len();
        scroll.steps[len - count..].fill((0., 0.));
        scroll.next_frame = now + SCROLL_FRAME_INTERVAL;
        let point = scroll.point;
        if scroll.steps.iter().all(|&(x, y)| x == 0. && y == 0.) {
            self.cancel_scroll();
        }
        (x != 0. || y != 0.).then(|| wheel_event(point, Modifiers::empty(), x, y))
    }

    pub fn translate(&mut self, event: WindowEvent) -> Option<InputEvent> {
        Some(match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.point = DevicePoint::new(position.x as f32, position.y as f32);
                InputEvent::MouseMove(MouseMoveEvent::new(self.point.into()))
            }
            WindowEvent::CursorLeft { .. } => {
                self.cancel_scroll();
                InputEvent::MouseLeftViewport(MouseLeftViewportEvent {
                    focus_moving_to_another_iframe: false,
                })
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.cancel_scroll();
                let button = match button {
                    Button::Left => MouseButton::Primary,
                    Button::Middle => MouseButton::Auxiliary,
                    Button::Right => MouseButton::Secondary,
                    Button::Back => MouseButton::Back,
                    Button::Forward => MouseButton::Forward,
                    Button::Other(_) => return None,
                };
                let action = match state {
                    ElementState::Pressed => MouseButtonAction::Down,
                    ElementState::Released => MouseButtonAction::Up,
                };
                InputEvent::MouseButton(MouseButtonEvent::new(action, button, self.point.into()))
            }
            WindowEvent::MouseWheel { delta, phase, .. } => {
                return self.wheel(delta, phase, Instant::now());
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let previous = self.modifiers;
                let state = modifiers.state();
                self.modifiers.set(Modifiers::SHIFT, state.shift_key());
                self.modifiers.set(Modifiers::ALT, state.alt_key());
                self.modifiers.set(Modifiers::CONTROL, state.control_key());
                self.modifiers.set(Modifiers::META, state.super_key());
                if self.modifiers != previous {
                    self.cancel_scroll();
                }
                return None;
            }
            WindowEvent::KeyboardInput { event, .. } => InputEvent::Keyboard(self.keyboard(event)),
            _ => return None,
        })
    }

    fn wheel(
        &mut self,
        delta: MouseScrollDelta,
        phase: TouchPhase,
        now: Instant,
    ) -> Option<InputEvent> {
        let (x, y, detented) = match delta {
            // Servo's default scrolling and DOM listeners both receive pixel distances.
            MouseScrollDelta::LineDelta(x, y) => (
                f64::from(x) * 76.,
                f64::from(y) * 76.,
                x.fract() == 0. && y.fract() == 0.,
            ),
            MouseScrollDelta::PixelDelta(p) => (p.x, p.y, false),
        };
        if (x == 0. && y == 0.) || !x.is_finite() || !y.is_finite() {
            return None;
        }
        // On Windows winit also exposes precision wheel packets as fractional lines.
        // Modified packets go straight to Servo so Shift and Ctrl keep their behavior.
        if !detented || !self.modifiers.is_empty() || phase != TouchPhase::Moved {
            self.cancel_scroll();
            return Some(wheel_event(self.point, self.modifiers, x, y));
        }

        if self
            .scroll
            .as_ref()
            .is_some_and(|scroll| scroll.point != self.point)
        {
            self.cancel_scroll();
        }
        let scroll = self.scroll.get_or_insert(ScrollAnimation {
            point: self.point,
            next_frame: now,
            steps: [(0., 0.); SCROLL_WEIGHTS.len()],
        });
        for ((dx, dy), weight) in scroll.steps.iter_mut().zip(SCROLL_WEIGHTS) {
            // An opposite detent begins moving in the new direction immediately.
            if x != 0. && *dx != 0. && x.signum() != dx.signum() {
                *dx = 0.;
                scroll.next_frame = now;
            }
            if y != 0. && *dy != 0. && y.signum() != dy.signum() {
                *dy = 0.;
                scroll.next_frame = now;
            }
            *dx += x * weight;
            *dy += y * weight;
        }
        self.take_scroll_frame(now)
    }

    fn keyboard(&self, event: KeyEvent) -> KeyboardEvent {
        let state = match event.state {
            ElementState::Pressed => KeyState::Down,
            ElementState::Released => KeyState::Up,
        };
        // Both pinned libraries use DOM names for ordinary keys and codes.
        let logical = if matches!(event.logical_key, LogicalKey::Unidentified(_)) {
            event.key_without_modifiers()
        } else {
            event.logical_key
        };
        let key = match logical {
            LogicalKey::Character(text) => Key::Character(text.to_string()),
            LogicalKey::Named(Named::Space) => Key::Character(" ".into()),
            LogicalKey::Named(Named::Super) => Key::Named(NamedKey::Meta),
            LogicalKey::Named(named) => Key::Named(
                format!("{named:?}")
                    .parse()
                    .unwrap_or(NamedKey::Unidentified),
            ),
            _ => Key::Named(NamedKey::Unidentified),
        };
        let code = match event.physical_key {
            PhysicalKey::Code(code) => format!("{code:?}").parse().unwrap_or(Code::Unidentified),
            _ => Code::Unidentified,
        };
        let location = match event.location {
            KeyLocation::Standard => Location::Standard,
            KeyLocation::Left => Location::Left,
            KeyLocation::Right => Location::Right,
            KeyLocation::Numpad => Location::Numpad,
        };
        KeyboardEvent::new_without_event(
            state,
            key,
            code,
            location,
            self.modifiers,
            event.repeat,
            false,
        )
    }
}

fn wheel_event(point: DevicePoint, modifiers: Modifiers, x: f64, y: f64) -> InputEvent {
    InputEvent::Wheel(WheelEvent::new(
        WheelDelta {
            x,
            y,
            z: 0.,
            mode: WheelMode::DeltaPixel,
        },
        point.into(),
        modifiers,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};

    #[test]
    fn wheel_distances_are_reported_in_pixels() {
        let mut input = Input::default();
        for (delta, x, y) in [
            (MouseScrollDelta::LineDelta(0.125, -0.25), 9.5, -19.),
            (
                MouseScrollDelta::PixelDelta(PhysicalPosition::new(-1.25, 3.5)),
                -1.25,
                3.5,
            ),
        ] {
            let Some(InputEvent::Wheel(event)) = input.translate(WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta,
                phase: TouchPhase::Moved,
            }) else {
                panic!("scroll packet did not produce a Servo wheel event");
            };
            assert_eq!(
                event.delta,
                WheelDelta {
                    x,
                    y,
                    z: 0.,
                    mode: WheelMode::DeltaPixel,
                }
            );
        }
    }

    #[test]
    fn detents_start_immediately_and_preserve_distance_across_frames() {
        let mut input = Input::default();
        let start = Instant::now();
        let delta = MouseScrollDelta::LineDelta(1., -2.);
        let Some(InputEvent::Wheel(first)) = input.wheel(delta, TouchPhase::Moved, start) else {
            panic!("first detent must start immediately");
        };
        assert!(first.delta.x > 0. && first.delta.x < 76.);
        let soon = start + Duration::from_millis(4);
        assert!(input.wheel(delta, TouchPhase::Moved, soon).is_none());
        assert!(input.take_scroll_frame(soon).is_none());

        let mut total = (first.delta.x, first.delta.y);
        let mut frames = 1;
        while let Some(deadline) = input.scroll_deadline() {
            let Some(InputEvent::Wheel(frame)) = input.take_scroll_frame(deadline) else {
                panic!("scheduled frame must produce wheel input");
            };
            assert_eq!(frame.delta.mode, WheelMode::DeltaPixel);
            total.0 += frame.delta.x;
            total.1 += frame.delta.y;
            frames += 1;
        }
        assert_eq!(frames, SCROLL_WEIGHTS.len() + 1);
        assert!((total.0 - 152.).abs() < 1e-9);
        assert!((total.1 + 304.).abs() < 1e-9);
    }

    #[test]
    fn overdue_frames_coalesce_and_modified_wheel_is_immediate() {
        let mut input = Input::default();
        let start = Instant::now();
        let delta = MouseScrollDelta::LineDelta(0., 1.);
        let Some(InputEvent::Wheel(first)) = input.wheel(delta, TouchPhase::Moved, start) else {
            panic!("first detent must start immediately");
        };
        let late = start + Duration::from_secs(1);
        let Some(InputEvent::Wheel(last)) = input.take_scroll_frame(late) else {
            panic!("overdue animation must emit its remaining distance");
        };
        assert!((first.delta.y + last.delta.y - 76.).abs() < 1e-9);
        assert!(input.scroll_deadline().is_none());

        input.modifiers = Modifiers::SHIFT;
        let Some(InputEvent::Wheel(shift)) = input.wheel(delta, TouchPhase::Moved, late) else {
            panic!("modified wheel must be dispatched directly");
        };
        assert_eq!((shift.delta.x, shift.delta.y), (76., 0.));
        assert!(input.scroll_deadline().is_none());
    }
}
