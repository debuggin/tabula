//! `[recall_boost]`: the salience and recency weights every recall adds to its
//! ranking score.
//!
//! Upstream adds both at a fixed engine weight of 0.1 to every recall that does
//! not ask otherwise, and neither the server nor MCP lets a caller ask. Fusion
//! scores are weighted-RRF values of about 0.01 to 0.05, so the boosts decide
//! the order: the newest memory wins on recency, and salience counts recall
//! hits, so whatever was recalled before is recalled again. On a store of
//! 682 records, a 50-question paraphrase test reached top-5 0.42 with the
//! boosts and the fusion default.
//!
//! | Key                         | Upstream engine weight |
//! |-----------------------------|------------------------|
//! | `[recall_boost] salience`   | 0.1                    |
//! | `[recall_boost] recency`    | 0.1                    |
//!
//! Like the write-safety switches, both keys are required by a binary that
//! loads its configuration ([`crate::OpenConfig::load`]); an absent key is an
//! error, not the upstream weight. A request that asks for a boost
//! (`salience: true` on the CLI) still gets the `[recall] salience_weight`.

use crate::salience_recency::SalienceRecencyConfig;
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RecallBoostSection {
    pub(crate) salience: Option<f32>,
    pub(crate) recency: Option<f32>,
}

/// The `[recall_boost]` section as written in the config files.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct RecallBoostFile {
    pub(crate) recall_boost: RecallBoostSection,
}

impl RecallBoostFile {
    /// The engine weights, or an error naming every key that is not set.
    pub(crate) fn require(&self) -> Result<SalienceRecencyConfig, String> {
        let keys = [
            ("[recall_boost] salience", self.recall_boost.salience),
            ("[recall_boost] recency", self.recall_boost.recency),
        ];
        let missing: Vec<&str> = keys
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| *k)
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "recall-boost settings missing from uteke.toml: {}. Each must be set explicitly \
                 (0.0 ranks by relevance alone); this build never falls back to the upstream \
                 weights",
                missing.join(", ")
            ));
        }
        Ok(SalienceRecencyConfig {
            salience_weight: keys[0].1.unwrap_or_default(),
            recency_weight: keys[1].1.unwrap_or_default(),
        }
        .sanitized())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> RecallBoostFile {
        toml::from_str(body).unwrap()
    }

    #[test]
    fn both_keys_absent_is_an_error_naming_both() {
        let err = parse("").require().unwrap_err();
        assert!(err.contains("[recall_boost] salience"), "{err}");
        assert!(err.contains("[recall_boost] recency"), "{err}");
    }

    #[test]
    fn one_key_absent_is_an_error_naming_it() {
        let err = parse("[recall_boost]\nsalience = 0.0\n")
            .require()
            .unwrap_err();
        assert!(err.contains("[recall_boost] recency"), "{err}");
        assert!(!err.contains("salience"), "{err}");
    }

    #[test]
    fn zero_turns_both_off() {
        let c = parse("[recall_boost]\nsalience = 0.0\nrecency = 0.0\n")
            .require()
            .unwrap();
        assert!(c.is_noop());
    }

    #[test]
    fn upstream_weights_stay_available() {
        let c = parse("[recall_boost]\nsalience = 0.1\nrecency = 0.1\n")
            .require()
            .unwrap();
        assert_eq!((c.salience_weight, c.recency_weight), (0.1, 0.1));
    }
}
