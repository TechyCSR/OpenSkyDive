use crate::types::{UiNode, UiRole};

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
        let hay = node.name.trim().to_ascii_lowercase();
        if hay.is_empty() {
            continue;
        }

        let mut score = if hay == needle {
            1000
        } else if hay.starts_with(&needle) {
            700
        } else if hay.contains(&needle) {
            450
        } else {
            let matched = needle_tokens.iter().filter(|t| hay.contains(**t)).count();
            if matched == 0 {
                continue;
            }
            ((matched * 300) / needle_tokens.len()) as i32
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
}
