//! Write-safety switches: the store behaviours that change or drop what a
//! caller asked to store.
//!
//! Upstream runs four of them on every write, with no way to turn them off:
//!
//! | Key                            | Behaviour when `true` (upstream)                                   |
//! |--------------------------------|--------------------------------------------------------------------|
//! | `[write] auto_link`            | cosine auto-links: `similar_to` (>= 0.80) and `possible_duplicate` (>= 0.92) edges after each write |
//! | `[write] dedup`                | a write whose vector is >= 0.95 cosine to a live memory is not stored; the old id is returned |
//! | `[write] content_edges`        | edges parsed from the text: `[[slug]]`, `@tag`, `^<uuid>` (supersedes), `><uuid>`, `rel:` metadata |
//! | `[import] dedup_content`       | an imported row whose exact text is already stored is skipped, even when it carries its own id |
//!
//! A store that keeps records word for word (policies, decisions) needs all four
//! off, and must never fall back to them silently. So a binary that loads its
//! configuration ([`crate::OpenConfig::load`]) refuses to start unless every key
//! is set explicitly: an absent key is an error, not the upstream default.
//! [`WriteSafety::default`] (the upstream behaviour) is used only by code that
//! builds a store directly, such as the library's own tests.

use serde::Deserialize;

/// The switches in force on an open store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteSafety {
    /// `[write] auto_link`: cosine `similar_to` / `possible_duplicate` edges.
    pub auto_link: bool,
    /// `[write] dedup`: drop a write that is >= 0.95 cosine to a live memory.
    pub write_dedup: bool,
    /// `[write] content_edges`: edges parsed from the memory text.
    pub content_edges: bool,
    /// `[import] dedup_content`: skip an imported row whose exact text is stored.
    pub import_dedup_content: bool,
}

impl Default for WriteSafety {
    /// Upstream behaviour: every switch on.
    fn default() -> Self {
        Self {
            auto_link: true,
            write_dedup: true,
            content_edges: true,
            import_dedup_content: true,
        }
    }
}

impl WriteSafety {
    /// Every switch off: memories are stored exactly as written, and only an
    /// explicit call adds an edge, merges or supersedes.
    pub const VERBATIM: Self = Self {
        auto_link: false,
        write_dedup: false,
        content_edges: false,
        import_dedup_content: false,
    };
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct WriteSection {
    pub(crate) auto_link: Option<bool>,
    pub(crate) dedup: Option<bool>,
    pub(crate) content_edges: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ImportSection {
    pub(crate) dedup_content: Option<bool>,
}

/// The `[write]` and `[import]` sections as written in the config files.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct WriteSafetyFile {
    pub(crate) write: WriteSection,
    pub(crate) import: ImportSection,
}

impl WriteSafetyFile {
    /// The switches, or an error naming every key that is not set. There is
    /// no default: an absent key would otherwise mean the upstream behaviour.
    pub(crate) fn require(&self) -> Result<WriteSafety, String> {
        let keys = [
            ("[write] auto_link", self.write.auto_link),
            ("[write] dedup", self.write.dedup),
            ("[write] content_edges", self.write.content_edges),
            ("[import] dedup_content", self.import.dedup_content),
        ];
        let missing: Vec<&str> = keys
            .iter()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| *k)
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "write-safety settings missing from uteke.toml: {}. Each must be set explicitly \
                 (false keeps memories exactly as written); this build never falls back to the \
                 upstream behaviour",
                missing.join(", ")
            ));
        }
        Ok(WriteSafety {
            auto_link: keys[0].1.unwrap_or(true),
            write_dedup: keys[1].1.unwrap_or(true),
            content_edges: keys[2].1.unwrap_or(true),
            import_dedup_content: keys[3].1.unwrap_or(true),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(body: &str) -> WriteSafetyFile {
        toml::from_str(body).unwrap()
    }

    #[test]
    fn every_key_absent_is_an_error_naming_all_four() {
        let err = parse("").require().unwrap_err();
        for key in [
            "[write] auto_link",
            "[write] dedup",
            "[write] content_edges",
            "[import] dedup_content",
        ] {
            assert!(err.contains(key), "{err}");
        }
    }

    #[test]
    fn one_key_absent_is_an_error_naming_it() {
        let err = parse(
            "[write]\nauto_link = false\ndedup = false\ncontent_edges = false\n[import]\n",
        )
        .require()
        .unwrap_err();
        assert!(err.contains("[import] dedup_content"), "{err}");
        assert!(!err.contains("[write] dedup,"), "{err}");
    }

    #[test]
    fn all_false_is_verbatim() {
        let s = parse(
            "[write]\nauto_link = false\ndedup = false\ncontent_edges = false\n\
             [import]\ndedup_content = false\n",
        )
        .require()
        .unwrap();
        assert_eq!(s, WriteSafety::VERBATIM);
    }

    #[test]
    fn all_true_is_upstream() {
        let s = parse(
            "[write]\nauto_link = true\ndedup = true\ncontent_edges = true\n\
             [import]\ndedup_content = true\n",
        )
        .require()
        .unwrap();
        assert_eq!(s, WriteSafety::default());
    }
}
