use core_graphics::event::{CGEvent, CGEventFlags, CGEventType, CGMouseButton, ScrollEventUnit};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;

use super::super::{BackendError, KeyModifiers, MouseButton, parse_key_chord};
use super::{invalid, operation};

pub(super) fn scroll_event(x: f64, y: f64) -> Result<CGEvent, BackendError> {
    validate_point(x, y, "scroll deltas must be finite")?;
    CGEvent::new_scroll_event(
        event_source()?,
        ScrollEventUnit::PIXEL,
        2,
        y.round() as i32,
        x.round() as i32,
        0,
    )
    .map_err(|()| operation("CoreGraphics could not create a scroll event"))
}

pub(super) fn drag_events(
    path: &[[f64; 2]],
    button: MouseButton,
) -> Result<Vec<CGEvent>, BackendError> {
    if path.len() < 2 {
        return Err(invalid("drag requires at least two path points"));
    }
    if path
        .iter()
        .flatten()
        .any(|coordinate| !coordinate.is_finite())
    {
        return Err(invalid("drag path coordinates must be finite"));
    }
    let (down, dragged, up, cg_button) = mouse_types(button);
    let point = |[x, y]: [f64; 2]| CGPoint::new(x, y);
    let mut events = vec![mouse_event(down, point(path[0]), cg_button)?];
    for &step in &path[1..] {
        events.push(mouse_event(dragged, point(step), cg_button)?);
    }
    events.push(mouse_event(up, point(path[path.len() - 1]), cg_button)?);
    Ok(events)
}

pub(super) fn keypress_events(keys: &[String]) -> Result<[CGEvent; 2], BackendError> {
    let chord = parse_key_chord(keys).map_err(invalid)?;
    key_pair(chord.keycode, modifier_flags(chord.modifiers), None)
}

pub(super) fn text_event_pairs(text: &str) -> Result<Vec<[CGEvent; 2]>, BackendError> {
    unicode_chunks(text, 20)
        .into_iter()
        .map(|chunk| key_pair(0, CGEventFlags::CGEventFlagNull, Some(&chunk)))
        .collect()
}

fn key_pair(
    keycode: u16,
    flags: CGEventFlags,
    text: Option<&[u16]>,
) -> Result<[CGEvent; 2], BackendError> {
    let event = |down: bool| {
        let event = CGEvent::new_keyboard_event(event_source()?, keycode, down).map_err(|()| {
            operation(format!(
                "CoreGraphics could not create a {}key-{} event",
                if text.is_some() { "Unicode " } else { "" },
                if down { "down" } else { "up" }
            ))
        })?;
        event.set_flags(flags);
        if let Some(text) = text {
            event.set_string_from_utf16_unchecked(text);
        }
        Ok(event)
    };
    Ok([event(true)?, event(false)?])
}

pub(super) fn click_events(
    x: f64,
    y: f64,
    button: MouseButton,
    click_count: u32,
) -> Result<Vec<(CGEvent, CGEvent)>, BackendError> {
    validate_point(x, y, "click coordinates must be finite")?;
    if !(1..=3).contains(&click_count) {
        return Err(invalid("click_count must be between 1 and 3"));
    }
    let point = CGPoint::new(x, y);
    let (down, _, up, cg_button) = mouse_types(button);
    (0..click_count)
        .map(|_| {
            Ok((
                mouse_event(down, point, cg_button)?,
                mouse_event(up, point, cg_button)?,
            ))
        })
        .collect()
}

pub(super) fn move_mouse_event(x: f64, y: f64) -> Result<CGEvent, BackendError> {
    validate_point(x, y, "mouse coordinates must be finite")?;
    mouse_event(
        CGEventType::MouseMoved,
        CGPoint::new(x, y),
        CGMouseButton::Left,
    )
}

fn unicode_chunks(text: &str, maximum_units: usize) -> Vec<Vec<u16>> {
    let mut chunks = Vec::new();
    let mut current = Vec::new();
    for character in text.chars() {
        let mut encoded = [0_u16; 2];
        let units = character.encode_utf16(&mut encoded);
        if !current.is_empty() && current.len() + units.len() > maximum_units {
            chunks.push(std::mem::take(&mut current));
        }
        current.extend_from_slice(units);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn event_source() -> Result<CGEventSource, BackendError> {
    CGEventSource::new(CGEventSourceStateID::HIDSystemState)
        .map_err(|()| operation("CoreGraphics could not create an event source"))
}

fn mouse_event(
    event_type: CGEventType,
    point: CGPoint,
    button: CGMouseButton,
) -> Result<CGEvent, BackendError> {
    CGEvent::new_mouse_event(event_source()?, event_type, point, button)
        .map_err(|()| operation("CoreGraphics could not create a mouse event"))
}

fn mouse_types(button: MouseButton) -> (CGEventType, CGEventType, CGEventType, CGMouseButton) {
    use CGEventType::*;
    match button {
        MouseButton::Left => (
            LeftMouseDown,
            LeftMouseDragged,
            LeftMouseUp,
            CGMouseButton::Left,
        ),
        MouseButton::Right => (
            RightMouseDown,
            RightMouseDragged,
            RightMouseUp,
            CGMouseButton::Right,
        ),
        MouseButton::Middle => (
            OtherMouseDown,
            OtherMouseDragged,
            OtherMouseUp,
            CGMouseButton::Center,
        ),
    }
}

fn validate_point(x: f64, y: f64, message: &'static str) -> Result<(), BackendError> {
    if x.is_finite() && y.is_finite() {
        Ok(())
    } else {
        Err(invalid(message))
    }
}

fn modifier_flags(modifiers: KeyModifiers) -> CGEventFlags {
    [
        (modifiers.command, CGEventFlags::CGEventFlagCommand),
        (modifiers.control, CGEventFlags::CGEventFlagControl),
        (modifiers.option, CGEventFlags::CGEventFlagAlternate),
        (modifiers.shift, CGEventFlags::CGEventFlagShift),
        (modifiers.function, CGEventFlags::CGEventFlagSecondaryFn),
    ]
    .into_iter()
    .filter(|(on, _)| *on)
    .fold(CGEventFlags::CGEventFlagNull, |flags, (_, flag)| {
        flags | flag
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unicode_input_chunks_preserve_text_and_utf16_boundaries() {
        for (text, limit, lengths) in [
            ("", 20, vec![]),
            ("plain", 20, vec![5]),
            ("中文e\u{301}", 2, vec![2, 2]),
            ("🦀🦀x", 2, vec![2, 2, 1]),
            ("1234567890123456789🦀x", 20, vec![19, 3]),
        ] {
            let chunks = unicode_chunks(text, limit);
            assert_eq!(chunks.iter().map(Vec::len).collect::<Vec<_>>(), lengths);
            let decoded: String = chunks
                .into_iter()
                .flat_map(|chunk| char::decode_utf16(chunk).map(Result::unwrap))
                .collect();
            assert_eq!(decoded, text);
        }
    }
}
