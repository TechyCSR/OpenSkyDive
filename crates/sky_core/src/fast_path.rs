use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum FastCommand {
    Stop,
    Scroll { dx: i32, dy: i32 },
    ShowNumbers,
    HideNumbers,
    ClickNumber { index: usize },
    ClickLabel { label: String },
    PointLabel { label: String },
    Launch { target: String },
    Hotkey { keys: Vec<String> },
    Type { text: String },
}

/// Parses high-frequency voice or text commands in microseconds without hitting an LLM.
#[must_use]
pub fn parse_fast_command(raw: &str) -> Option<FastCommand> {
    let clean = raw.trim().trim_end_matches(['.', '!', '?']).trim();
    if clean.is_empty() {
        return None;
    }

    let lower = clean.to_ascii_lowercase();

    match lower.as_str() {
        "stop" | "stop listening" | "cancel" | "abort" | "halt" | "esc" => {
            return Some(FastCommand::Stop);
        }
        "show numbers" | "number controls" | "numbers" | "label screen" => {
            return Some(FastCommand::ShowNumbers);
        }
        "hide numbers" | "clear overlay" | "clear numbers" => {
            return Some(FastCommand::HideNumbers);
        }
        "scroll down" | "page down" => {
            return Some(FastCommand::Scroll { dx: 0, dy: -480 });
        }
        "scroll up" | "page up" => {
            return Some(FastCommand::Scroll { dx: 0, dy: 480 });
        }
        "scroll left" => {
            return Some(FastCommand::Scroll { dx: -360, dy: 0 });
        }
        "scroll right" => {
            return Some(FastCommand::Scroll { dx: 360, dy: 0 });
        }
        "go back" | "back" => {
            return Some(FastCommand::Hotkey {
                keys: vec!["Alt".to_string(), "Left".to_string()],
            });
        }
        "go forward" | "forward" => {
            return Some(FastCommand::Hotkey {
                keys: vec!["Alt".to_string(), "Right".to_string()],
            });
        }
        "copy" => {
            return Some(FastCommand::Hotkey {
                keys: vec!["Ctrl".to_string(), "C".to_string()],
            });
        }
        "paste" => {
            return Some(FastCommand::Hotkey {
                keys: vec!["Ctrl".to_string(), "V".to_string()],
            });
        }
        "undo" => {
            return Some(FastCommand::Hotkey {
                keys: vec!["Ctrl".to_string(), "Z".to_string()],
            });
        }
        "press enter" | "enter" => {
            return Some(FastCommand::Hotkey {
                keys: vec!["Enter".to_string()],
            });
        }
        _ => {}
    }

    for prefix in ["click ", "press ", "tap "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let trimmed = rest.trim().trim_start_matches('#');
            if let Ok(index) = trimmed.parse::<usize>()
                && index > 0
            {
                return Some(FastCommand::ClickNumber { index });
            }
            let original_rest = clean[prefix.len()..].trim();
            if !original_rest.is_empty() && original_rest.split_whitespace().count() <= 4 {
                return Some(FastCommand::ClickLabel {
                    label: original_rest.to_string(),
                });
            }
        }
    }

    for prefix in ["point to ", "highlight ", "show me where ", "where is "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let target = clean[clean.len() - rest.len()..].trim();
            if !target.is_empty() && target.split_whitespace().count() <= 5 {
                return Some(FastCommand::PointLabel {
                    label: target.to_string(),
                });
            }
        }
    }

    for prefix in ["open ", "launch ", "start "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let target = clean[clean.len() - rest.len()..].trim();
            if !target.is_empty() && target.split_whitespace().count() <= 3 {
                return Some(FastCommand::Launch {
                    target: target.to_string(),
                });
            }
        }
    }

    if let Some(rest) = lower.strip_prefix("type ") {
        let text = clean[clean.len() - rest.len()..].trim();
        if !text.is_empty() {
            return Some(FastCommand::Type {
                text: text.to_string(),
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_deterministic_commands() {
        assert_eq!(
            parse_fast_command("Stop listening!"),
            Some(FastCommand::Stop)
        );
        assert_eq!(
            parse_fast_command("scroll down."),
            Some(FastCommand::Scroll { dx: 0, dy: -480 })
        );
        assert_eq!(
            parse_fast_command("click 12"),
            Some(FastCommand::ClickNumber { index: 12 })
        );
        assert_eq!(
            parse_fast_command("press #3"),
            Some(FastCommand::ClickNumber { index: 3 })
        );
        assert_eq!(
            parse_fast_command("click Mute"),
            Some(FastCommand::ClickLabel {
                label: "Mute".to_string()
            })
        );
        assert_eq!(
            parse_fast_command("Point to Export Settings"),
            Some(FastCommand::PointLabel {
                label: "Export Settings".to_string()
            })
        );
        assert_eq!(
            parse_fast_command("open https://opencluely.techycsr.dev"),
            Some(FastCommand::Launch {
                target: "https://opencluely.techycsr.dev".to_string()
            })
        );
        assert_eq!(
            parse_fast_command("type hello world"),
            Some(FastCommand::Type {
                text: "hello world".to_string()
            })
        );
        assert_eq!(
            parse_fast_command("can you refactor my cargo workspace into three crates please"),
            None
        );
    }
}
