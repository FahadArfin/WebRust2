// SPDX-License-Identifier: MPL-2.0

use servo::{
    Code, DevicePoint, InputEvent, Key, KeyState, KeyboardEvent, Location, Modifiers, MouseButton,
    MouseButtonAction, MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, NamedKey,
    WheelDelta, WheelEvent, WheelMode,
};
use winit::event::{ElementState, KeyEvent, MouseButton as Button, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key as LogicalKey, KeyLocation, NamedKey as Named, PhysicalKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;

#[derive(Default)]
pub struct Input {
    point: DevicePoint,
    modifiers: Modifiers,
}

impl Input {
    pub fn translate(&mut self, event: WindowEvent) -> Option<InputEvent> {
        Some(match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.point = DevicePoint::new(position.x as f32, position.y as f32);
                InputEvent::MouseMove(MouseMoveEvent::new(self.point.into()))
            }
            WindowEvent::CursorLeft { .. } => {
                InputEvent::MouseLeftViewport(MouseLeftViewportEvent {
                    focus_moving_to_another_iframe: false,
                })
            }
            WindowEvent::MouseInput { state, button, .. } => {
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
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = match delta {
                    // Servo's compositor consumes pixel distances. Report the same
                    // units to DOM listeners, including for fractional detents.
                    MouseScrollDelta::LineDelta(x, y) => (f64::from(x) * 76., f64::from(y) * 76.),
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y),
                };
                InputEvent::Wheel(WheelEvent::new(
                    WheelDelta {
                        x,
                        y,
                        z: 0.,
                        mode: WheelMode::DeltaPixel,
                    },
                    self.point.into(),
                    self.modifiers,
                ))
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.modifiers.set(Modifiers::SHIFT, state.shift_key());
                self.modifiers.set(Modifiers::ALT, state.alt_key());
                self.modifiers.set(Modifiers::CONTROL, state.control_key());
                self.modifiers.set(Modifiers::META, state.super_key());
                return None;
            }
            WindowEvent::KeyboardInput { event, .. } => InputEvent::Keyboard(self.keyboard(event)),
            _ => return None,
        })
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
}
