//! The social networks the app knows about.

use serde::Serialize;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Network {
    pub id: &'static str,
    pub name: &'static str,
}

/// In the order they are planned: X first.
pub const ALL: &[Network] = &[
    Network { id: "x", name: "X" },
    Network { id: "pinterest", name: "Pinterest" },
    Network { id: "facebook", name: "Facebook" },
    Network { id: "instagram", name: "Instagram" },
    Network { id: "threads", name: "Threads" },
    Network { id: "tiktok", name: "TikTok" },
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ids_are_unique() {
        let ids: HashSet<_> = ALL.iter().map(|network| network.id).collect();
        assert_eq!(ids.len(), ALL.len());
    }
}
