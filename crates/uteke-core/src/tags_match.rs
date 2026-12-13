//! How a tag filter matches: `any` keeps a memory that carries at
//! least one of the filter's tags (upstream behaviour, the default); `all`
//! keeps a memory that carries every one of them.
//!
//! The engine default is `[recall] tags_match` in `uteke.toml`. A request can
//! name its own (`tags_match` on MCP `uteke_recall` and `uteke_search`); it is
//! scoped to that request on the thread that runs it, like the per-request
//! boost weights ([`crate::salience_recency::BoostScope`]), so the shared
//! engine is never written and two requests never see each other's choice.
//!
//! An empty filter matches nothing under either mode, as it did upstream at
//! every site that kept `tags: []` as a filter.

use crate::Uteke;

/// `any` (upstream, the default) or `all`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TagsMatch {
    /// A memory with at least one of the filter's tags.
    #[default]
    Any,
    /// A memory with every one of the filter's tags.
    All,
}

impl TagsMatch {
    /// The wire name, `any` or `all`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Any => "any",
            Self::All => "all",
        }
    }

    /// Parse a wire value. Anything but `any` or `all` is an error that names
    /// the two, never a silent default.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "any" => Ok(Self::Any),
            "all" => Ok(Self::All),
            other => Err(format!(
                "Invalid 'tags_match': '{other}'. Expected 'any' or 'all'"
            )),
        }
    }

    /// True when a memory carrying `tags` passes `filter` under this mode.
    pub fn matches(self, filter: &[&str], tags: &[String]) -> bool {
        let has = |f: &&str| tags.iter().any(|t| t == f);
        match self {
            Self::Any => filter.iter().any(has),
            Self::All => !filter.is_empty() && filter.iter().all(has),
        }
    }
}

thread_local! {
    /// The mode a request on this thread asked for, if any.
    static REQUEST_TAGS_MATCH: std::cell::Cell<Option<TagsMatch>> =
        const { std::cell::Cell::new(None) };
}

/// Scopes one request's tag-match mode to the work running on this thread
/// until the guard is dropped; dropping it restores what was there before, on
/// every exit including an error or a panic.
#[must_use = "the mode applies only while the guard lives"]
pub struct TagsMatchScope {
    previous: Option<TagsMatch>,
}

impl TagsMatchScope {
    /// Use `mode` for tag filters on this thread until the guard is dropped.
    /// `None` leaves the engine's `[recall] tags_match` in force.
    pub fn enter(mode: Option<TagsMatch>) -> Self {
        Self {
            previous: REQUEST_TAGS_MATCH.with(|c| c.replace(mode)),
        }
    }

    fn current() -> Option<TagsMatch> {
        REQUEST_TAGS_MATCH.with(std::cell::Cell::get)
    }
}

impl Drop for TagsMatchScope {
    fn drop(&mut self) {
        REQUEST_TAGS_MATCH.with(|c| c.set(self.previous));
    }
}

impl Uteke {
    /// The mode in force: the request's own, else `[recall] tags_match`.
    pub fn tags_match_now(&self) -> TagsMatch {
        TagsMatchScope::current().unwrap_or(self.recall_settings().tags_match)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn any_keeps_one_shared_tag_and_all_needs_every_tag() {
        let m = tags(&["policy", "uteke"]);
        assert!(TagsMatch::Any.matches(&["policy", "docs"], &m));
        assert!(!TagsMatch::All.matches(&["policy", "docs"], &m));
        assert!(TagsMatch::All.matches(&["policy", "uteke"], &m));
        assert!(TagsMatch::All.matches(&["policy"], &m), "one tag: all == any");
        assert!(!TagsMatch::Any.matches(&["docs"], &m));
    }

    #[test]
    fn an_empty_filter_matches_nothing_under_either_mode() {
        let m = tags(&["a"]);
        assert!(!TagsMatch::Any.matches(&[], &m));
        assert!(!TagsMatch::All.matches(&[], &m));
    }

    #[test]
    fn tags_match_parses_only_any_and_all() {
        assert_eq!(TagsMatch::parse("all"), Ok(TagsMatch::All));
        assert_eq!(TagsMatch::parse("any"), Ok(TagsMatch::Any));
        let err = TagsMatch::parse("ALL").unwrap_err();
        assert!(err.contains("'any' or 'all'"), "{err}");
        assert_eq!(TagsMatch::default(), TagsMatch::Any, "upstream by default");
    }

    #[test]
    fn tags_match_scope_restores_the_previous_mode() {
        assert_eq!(TagsMatchScope::current(), None);
        {
            let _outer = TagsMatchScope::enter(Some(TagsMatch::All));
            assert_eq!(TagsMatchScope::current(), Some(TagsMatch::All));
            {
                let _inner = TagsMatchScope::enter(None);
                assert_eq!(TagsMatchScope::current(), None);
            }
            assert_eq!(TagsMatchScope::current(), Some(TagsMatch::All));
        }
        assert_eq!(TagsMatchScope::current(), None);
    }
}
