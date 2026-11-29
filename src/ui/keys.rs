use eframe::egui::{Event, InputState, Key, Modifiers};

/// Consumes a plain Enter press so it submits; Shift+Enter is left for the text box.
pub fn take_submit(input: &mut InputState) -> bool {
    // `consume_key(Modifiers::NONE, ..)` also matches Shift+Enter, so match events directly.
    let before = input.events.len();
    input.events.retain(|event| !is_plain_enter(event));
    input.events.len() < before
}

fn is_plain_enter(event: &Event) -> bool {
    matches!(
        event,
        Event::Key { key: Key::Enter, pressed: true, modifiers, .. } if *modifiers == Modifiers::NONE
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Context, RawInput};

    /// Runs one frame with an Enter press; returns (submitted, Enter still unconsumed).
    fn press_enter(modifiers: Modifiers) -> (bool, bool) {
        let raw = RawInput {
            events: vec![Event::Key {
                key: Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            }],
            ..RawInput::default()
        };
        let mut result = (false, false);
        let _ = Context::default().run(raw, |ctx| {
            let submitted = ctx.input_mut(take_submit);
            let left = ctx.input(|i| i.key_pressed(Key::Enter));
            result = (submitted, left);
        });
        result
    }

    #[test]
    fn enter_submits() {
        assert_eq!(press_enter(Modifiers::NONE), (true, false));
    }

    #[test]
    fn shift_enter_is_left_for_a_new_line() {
        assert_eq!(press_enter(Modifiers::SHIFT), (false, true));
    }
}
