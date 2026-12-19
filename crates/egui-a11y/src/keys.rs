//! Translation of DOM keyboard input on a focused proxy into [`egui::Event`]s.
//!
//! The web runner listens for keys on the canvas, which has no DOM focus while a proxy does.
//! The module consumes the plain [`accesskit_dom::KeyEvent`], so it is unit-tested on the
//! host.

use accesskit_dom::KeyEvent;

fn egui_modifiers(event: &KeyEvent) -> egui::Modifiers {
    egui::Modifiers {
        alt: event.alt,
        ctrl: event.ctrl,
        shift: event.shift,
        // Meta counts as command without detecting macOS, as in eframe's own web input.
        mac_cmd: event.meta,
        command: event.ctrl || event.meta,
    }
}

/// Appends the egui events for a DOM key event to `out` and returns whether egui wants it.
///
/// On `false` the caller leaves the browser's own handling alone.
pub fn translate(event: &KeyEvent, pressed: bool, out: &mut Vec<egui::Event>) -> bool {
    let modifiers = egui_modifiers(event);
    let mut wanted = false;

    // As in eframe's own web input, the physical key stands in when the logical one has no
    // egui name, so modifier keys and non-Latin layouts still press a key.
    let physical_key = egui::Key::from_name(&event.code);
    if let Some(key) = egui::Key::from_name(&event.key).or(physical_key) {
        out.push(egui::Event::Key {
            key,
            physical_key,
            pressed,
            repeat: event.repeat,
            modifiers,
        });
        wanted = true;
    }

    // A printable key's name is the single character it produces, while named keys such as
    // "Enter" are longer.
    // Chords are shortcuts rather than text and must not be typed out.
    if pressed && !modifiers.command && !modifiers.alt {
        let mut chars = event.key.chars();
        if let (Some(character), None) = (chars.next(), chars.next())
            && !character.is_control()
        {
            out.push(egui::Event::Text(character.to_string()));
            wanted = true;
        }
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> KeyEvent {
        KeyEvent {
            key: name.to_owned(),
            code: String::new(),
            repeat: false,
            alt: false,
            ctrl: false,
            shift: false,
            meta: false,
        }
    }

    /// A printable key both presses its egui key and types its character.
    #[test]
    fn printable_keys_produce_key_and_text() {
        let mut out = Vec::new();
        assert!(translate(&key("a"), true, &mut out));
        assert!(matches!(
            out.first(),
            Some(egui::Event::Key {
                key: egui::Key::A,
                pressed: true,
                ..
            })
        ));
        assert!(out.iter().any(|event| matches!(
            event,
            egui::Event::Text(text) if text == "a"
        )));
    }

    /// A named key ("Enter") presses its egui key but must not type its name out.
    #[test]
    fn named_keys_produce_no_text() {
        let mut out = Vec::new();
        assert!(translate(&key("Enter"), true, &mut out));
        assert!(
            out.iter()
                .all(|event| !matches!(event, egui::Event::Text(_)))
        );
    }

    /// A chord is a shortcut, not typing: Ctrl+C must not insert a "c".
    #[test]
    fn chords_produce_no_text() {
        let mut out = Vec::new();
        let mut chord = key("c");
        chord.ctrl = true;
        assert!(translate(&chord, true, &mut out));
        assert!(
            out.iter()
                .all(|event| !matches!(event, egui::Event::Text(_)))
        );
    }

    /// Releases repeat the key event only; text is typed on press alone.
    #[test]
    fn releases_produce_no_text() {
        let mut out = Vec::new();
        assert!(translate(&key("a"), false, &mut out));
        assert!(matches!(
            out.first(),
            Some(egui::Event::Key { pressed: false, .. })
        ));
        assert_eq!(out.len(), 1);
    }

    /// On a non-Latin layout the physical key stands in, so shortcuts like Ctrl+A still work.
    #[test]
    fn unnamed_keys_press_their_physical_key() {
        let mut out = Vec::new();
        let mut chord = key("ф");
        chord.code = "KeyA".to_owned();
        chord.ctrl = true;
        assert!(translate(&chord, true, &mut out));
        assert!(matches!(
            out.as_slice(),
            [egui::Event::Key {
                key: egui::Key::A,
                physical_key: Some(egui::Key::A),
                pressed: true,
                ..
            }]
        ));
    }

    /// A key egui has no name for (a printable non-ASCII character) still types.
    #[test]
    fn unnamed_printable_keys_still_type() {
        let mut out = Vec::new();
        assert!(translate(&key("ß"), true, &mut out));
        assert!(matches!(
            out.first(),
            Some(egui::Event::Text(text)) if text == "ß"
        ));
    }
}
