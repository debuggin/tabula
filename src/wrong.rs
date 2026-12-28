//! Why a call has no answer: tabula refused it, or something in tabula broke.

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Wrong {
    Refused(String),
    Broke(String),
}

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (Wrong::Refused(why) | Wrong::Broke(why)) = self;
        f.write_str(why)
    }
}

/// What is said in words of our own is a refusal. What broke is named so where it is caught.
impl From<String> for Wrong {
    fn from(why: String) -> Self {
        Wrong::Refused(why)
    }
}

impl From<&str> for Wrong {
    fn from(why: &str) -> Self {
        Wrong::Refused(why.into())
    }
}

/// At the start of the program all that goes wrong ends it, so there it is only a text.
impl From<Wrong> for String {
    fn from(why: Wrong) -> Self {
        why.to_string()
    }
}
