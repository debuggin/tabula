//! `[output]` in `uteke.toml`: how the MCP tools render their results.
//!
//! `lean = true` drops the per-result metadata the MCP read tools print
//! around each hit (the similarity and provenance-tier line, the room titles
//! next to the room ids, the long stored-data notice), prints each write
//! reply on one line, and ends a result list that was cut by its limit with a
//! `more:` line naming the call that returns the rest. Off by default: with
//! `lean = false` every tool prints exactly what upstream prints.

use crate::Uteke;

/// `[output]` in `uteke.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct OutputSettings {
    /// Lean MCP results. Off by default (upstream output).
    pub lean: bool,
}

impl Uteke {
    /// Set the `[output]` settings (done by `apply_settings`).
    pub fn set_output_settings(&mut self, settings: OutputSettings) {
        self.output_settings = settings;
    }

    /// The `[output]` settings in force.
    pub fn output_settings(&self) -> OutputSettings {
        self.output_settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_lean_is_off_by_default() {
        assert!(!OutputSettings::default().lean);
        let parsed: OutputSettings = toml::from_str("").unwrap();
        assert!(!parsed.lean);
        let on: OutputSettings = toml::from_str("lean = true").unwrap();
        assert!(on.lean);
    }
}
