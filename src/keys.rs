//! Key names and built-in actions.

use katatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// The name of a key press as used in `keys = { ... }` and `on_key`: `"q"`, `"Q"`,
/// `"space"`, `"ctrl+r"`, `"alt+up"`, `"f5"`, `"shift+tab"`.
pub fn name(key: &KeyEvent) -> Option<String> {
   let base = match key.code {
      KeyCode::Char(' ') => "space".to_string(),
      KeyCode::Char(c) => c.to_string(),
      KeyCode::Enter => "enter".into(),
      KeyCode::Esc => "esc".into(),
      KeyCode::Tab => "tab".into(),
      KeyCode::BackTab => "shift+tab".into(),
      KeyCode::Backspace => "backspace".into(),
      KeyCode::Delete => "delete".into(),
      KeyCode::Insert => "insert".into(),
      KeyCode::Up => "up".into(),
      KeyCode::Down => "down".into(),
      KeyCode::Left => "left".into(),
      KeyCode::Right => "right".into(),
      KeyCode::Home => "home".into(),
      KeyCode::End => "end".into(),
      KeyCode::PageUp => "pageup".into(),
      KeyCode::PageDown => "pagedown".into(),
      KeyCode::F(n) => format!("f{n}"),
      _ => return None,
   };
   let mut prefix = String::new();
   let m = key.modifiers;
   if m.contains(KeyModifiers::CONTROL) {
      prefix.push_str("ctrl+");
   }
   if m.contains(KeyModifiers::ALT) {
      prefix.push_str("alt+");
   }
   // Shift is already in the character ("Q"); name it only for other keys.
   let is_char = matches!(key.code, KeyCode::Char(c) if c != ' ');
   if m.contains(KeyModifiers::SHIFT) && !is_char && key.code != KeyCode::BackTab {
      prefix.push_str("shift+");
   }
   Some(prefix + &base)
}

/// Every action: `(name, description)`.
pub const ACTIONS: &[(&str, &str)] = &[
   ("quit", "quit"),
   ("reload", "reload the config"),
   ("help", "show or hide the key list"),
   ("toggle_debug", "show or hide the debug bar"),
   ("swap_direction", "stack panels horizontally / vertically"),
   ("reverse", "reverse the panel order"),
   ("refresh", "fetch everything again now"),
   ("pause", "pause / resume refreshing"),
   ("play_pause", "media: play / pause"),
   ("next_track", "media: next track"),
   ("previous_track", "media: previous track"),
   ("stop", "media: stop"),
   ("seek_forward", "media: seek +5s"),
   ("seek_backward", "media: seek -5s"),
   ("none", "do nothing (unbinds a default key)"),
];

/// Default bindings: `(key, action)`. Media actions are left unbound.
pub const DEFAULTS: &[(&str, &str)] = &[
   ("q", "quit"),
   ("esc", "quit"),
   ("r", "reload"),
   ("h", "help"),
   ("?", "help"),
   ("d", "toggle_debug"),
   ("f12", "toggle_debug"),
   ("l", "swap_direction"),
   ("up", "swap_direction"),
   ("down", "swap_direction"),
   ("o", "reverse"),
   ("left", "reverse"),
   ("right", "reverse"),
   ("f5", "refresh"),
   ("space", "pause"),
];

pub fn is_action(name: &str) -> bool {
   ACTIONS.iter().any(|(a, _)| *a == name)
}

pub fn default_action(key: &str) -> Option<&'static str> {
   DEFAULTS.iter().find(|(k, _)| *k == key).map(|(_, a)| *a)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names() {
      let k = |code, m| name(&KeyEvent::new(code, m)).unwrap();
      assert_eq!(k(KeyCode::Char('Q'), KeyModifiers::SHIFT), "Q");
      assert_eq!(k(KeyCode::Char('r'), KeyModifiers::CONTROL), "ctrl+r");
      assert_eq!(k(KeyCode::Char(' '), KeyModifiers::NONE), "space");
      assert_eq!(
         k(KeyCode::Up, KeyModifiers::SHIFT | KeyModifiers::ALT),
         "alt+shift+up"
      );
      assert_eq!(k(KeyCode::F(5), KeyModifiers::NONE), "f5");
      for (_, a) in DEFAULTS {
         assert!(is_action(a), "{a}");
      }
      assert_eq!(default_action("q"), Some("quit"));
   }
}
