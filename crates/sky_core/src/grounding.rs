use crate::types::{OcrSpan, UiNode, UiRole};

impl UiRole {
    #[must_use]
    pub fn is_interactive(self) -> bool {
        matches!(
            self,
            Self::Button
                | Self::Input
                | Self::Link
                | Self::MenuItem
                | Self::Tab
                | Self::Checkbox
                | Self::Radio
                | Self::ComboBox
                | Self::Slider
                | Self::ListItem
        )
    }
}

/// Filters hidden, sensitive, and zero-area controls, assigning compact 1-based overlay numbers.
#[must_use]
pub fn filter_interactive_nodes(nodes: Vec<UiNode>, max_nodes: usize) -> Vec<UiNode> {
    let mut out = Vec::with_capacity(nodes.len().min(max_nodes));
    for mut node in nodes {
        if node.is_sensitive || !node.enabled || node.bounds.width < 6 || node.bounds.height < 6 {
            continue;
        }
        let has_identity = !node.name.trim().is_empty() || node.role.is_interactive();
        if !has_identity {
            continue;
        }
        if node.role == UiRole::Text && node.name.trim().is_empty() {
            continue;
        }
        node.index = out.len() + 1;
        out.push(node);
        if out.len() >= max_nodes {
            break;
        }
    }
    out
}

fn score_label_match(hay_raw: &str, needle: &str, needle_tokens: &[&str]) -> Option<i32> {
    let hay = hay_raw.trim().to_ascii_lowercase();
    if hay.is_empty() {
        return None;
    }

    if hay == needle {
        Some(1000)
    } else if hay.starts_with(needle) {
        Some(700)
    } else if hay.contains(needle) {
        Some(450)
    } else {
        let matched = needle_tokens.iter().filter(|t| hay.contains(**t)).count();
        if matched == 0 {
            return None;
        }
        Some(((matched * 300) / needle_tokens.len()) as i32)
    }
}

/// Resolves a user label query (Tier-1 zero-LLM lookup) against the live OS UI tree.
#[must_use]
pub fn match_ui_node<'a>(nodes: &'a [UiNode], query: &str) -> Option<&'a UiNode> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    let needle_tokens: Vec<&str> = needle.split_whitespace().collect();

    let mut best: Option<(i32, &'a UiNode)> = None;
    for node in nodes {
        if node.is_sensitive || !node.enabled || node.bounds.area() == 0 {
            continue;
        }
        let Some(mut score) = score_label_match(&node.name, &needle, &needle_tokens) else {
            continue;
        };

        if node.role.is_interactive() {
            score += 80;
        }
        if node.focused {
            score += 20;
        }

        match best {
            Some((best_score, _)) if score <= best_score => {}
            _ => best = Some((score, node)),
        }
    }

    best.map(|(_, node)| node)
}

/// Resolves a user label query (Tier-1.5 zero-LLM lookup) against local OCR word spans.
/// Automatically merges adjacent spans on the same horizontal line for multi-word targets.
#[must_use]
pub fn match_ocr_span(spans: &[OcrSpan], query: &str) -> Option<OcrSpan> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() || spans.is_empty() {
        return None;
    }
    let needle_tokens: Vec<&str> = needle.split_whitespace().collect();
    let max_window = needle_tokens.len().clamp(1, 5).min(spans.len());

    let mut best: Option<(i32, OcrSpan)> = None;
    for start in 0..spans.len() {
        let first = &spans[start];
        if first.bounds.area() == 0 || first.text.trim().is_empty() {
            continue;
        }
        let mut merged_text = first.text.trim().to_string();
        let mut merged_bounds = first.bounds;

        for end in start..(start + max_window).min(spans.len()) {
            if end > start {
                let prev = &spans[end - 1];
                let curr = &spans[end];
                if curr.bounds.area() == 0 || curr.text.trim().is_empty() {
                    break;
                }
                let line_tol = prev.bounds.height.max(curr.bounds.height).max(16) as i32;
                let same_line = (curr.bounds.center().y - prev.bounds.center().y).abs() <= line_tol;
                let prev_right = prev.bounds.x.saturating_add(prev.bounds.width as i32);
                let gap = curr.bounds.x.saturating_sub(prev_right);
                if !same_line || curr.bounds.x < prev.bounds.x - 8 || gap > line_tol * 4 {
                    break;
                }
                merged_text.push(' ');
                merged_text.push_str(curr.text.trim());
                merged_bounds = merged_bounds.union(curr.bounds);
            }

            let Some(mut score) = score_label_match(&merged_text, &needle, &needle_tokens) else {
                continue;
            };
            let len_penalty = (merged_text.len() as i32).min(60) / 4;
            score -= len_penalty;

            match &best {
                Some((best_score, _)) if score <= *best_score => {}
                _ => {
                    best = Some((
                        score,
                        OcrSpan {
                            text: merged_text.clone(),
                            bounds: merged_bounds,
                        },
                    ));
                }
            }
        }
    }

    best.map(|(_, span)| span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Rect;

    fn mk_node(name: &str, role: UiRole, x: i32, y: i32, sensitive: bool) -> UiNode {
        UiNode {
            index: 0,
            id: name.to_string(),
            name: name.to_string(),
            role,
            bounds: Rect {
                x,
                y,
                width: 90,
                height: 32,
            },
            enabled: true,
            focused: false,
            is_sensitive: sensitive,
        }
    }

    #[test]
    fn skips_password_fields_and_ranks_interactive_match() {
        let raw = vec![
            mk_node("Password", UiRole::Input, 10, 10, true),
            mk_node("Export settings label", UiRole::Text, 10, 60, false),
            mk_node("Export", UiRole::Button, 200, 10, false),
        ];
        let filtered = filter_interactive_nodes(raw, 50);
        assert_eq!(filtered.len(), 2);
        assert_eq!(filtered[0].index, 1);
        assert_eq!(filtered[1].index, 2);

        let hit = match_ui_node(&filtered, "export").expect("must match button");
        assert_eq!(hit.name, "Export");
        assert_eq!(hit.bounds.x, 200);
    }

    #[test]
    fn matches_single_and_multiword_ocr_spans() {
        let spans = vec![
            OcrSpan {
                text: "Save".to_string(),
                bounds: crate::types::Rect {
                    x: 100,
                    y: 200,
                    width: 40,
                    height: 18,
                },
            },
            OcrSpan {
                text: "Draft".to_string(),
                bounds: crate::types::Rect {
                    x: 146,
                    y: 200,
                    width: 44,
                    height: 18,
                },
            },
        ];

        let hit = match_ocr_span(&spans, "save draft").expect("must merge adjacent spans");
        assert_eq!(hit.text, "Save Draft");
        assert_eq!(hit.bounds.x, 100);
        assert_eq!(hit.bounds.width, 90);
    }
}
