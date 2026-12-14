//! `[tools]` in `uteke.toml`: extra MCP tools, each off by default.
//!
//! `related = true` adds `uteke_related` (one memory's entity tags and its
//! typed relations in both directions, or every memory tagged with an
//! entity). `amend = true` adds `uteke_amend` (replace a memory's content the
//! one-ground-truth way: a new memory with the old one's rooms, tags,
//! provenance, links, metadata, pin and importance, superseding the old one).
//! Off by default: with both false, `tools/list` and `tools/call` are exactly
//! upstream's.

use crate::Uteke;

/// `[tools]` in `uteke.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct ToolsSettings {
    /// The MCP tool `uteke_related`. Off by default.
    pub related: bool,
    /// The MCP tool `uteke_amend`. Off by default.
    pub amend: bool,
}

impl Uteke {
    /// Set the `[tools]` settings (done by `apply_settings`).
    pub fn set_tools_settings(&mut self, settings: ToolsSettings) {
        self.tools_settings = settings;
    }

    /// The `[tools]` settings in force.
    pub fn tools_settings(&self) -> ToolsSettings {
        self.tools_settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_settings_are_off_by_default() {
        assert_eq!(ToolsSettings::default(), ToolsSettings { related: false, amend: false });
        let parsed: ToolsSettings = toml::from_str("").unwrap();
        assert_eq!(parsed, ToolsSettings::default());
        let on: ToolsSettings = toml::from_str("related = true\namend = true").unwrap();
        assert!(on.related && on.amend);
    }

    #[test]
    fn tools_settings_reach_the_store_through_apply_settings() {
        let mut u = crate::test_support::open_keyword();
        assert_eq!(u.tools_settings(), ToolsSettings::default());
        let e: crate::EngineSettings = toml::from_str("[tools]\nrelated = true").unwrap();
        u.apply_settings(&e);
        assert_eq!(u.tools_settings(), ToolsSettings { related: true, amend: false });
    }
}
