//! A short text that stands for what a person or an agent agreed to.

use std::fmt::Write as _;

use sha2::{Digest, Sha256};

pub(crate) struct Token(Sha256);

impl Token {
    pub(crate) fn new(action: &str) -> Self {
        let mut token = Self(Sha256::new());
        token.add(action);
        token
    }

    pub(crate) fn add(&mut self, part: &str) {
        // With the length, so that no two lists of parts look the same.
        self.0.update(part.len().to_le_bytes());
        self.0.update(part);
    }

    pub(crate) fn finish(self) -> String {
        let hash = self.0.finalize();
        hash.iter().take(8).fold(String::new(), |mut text, byte| {
            // Writing to a string cannot fail.
            let _written = write!(text, "{byte:02x}");
            text
        })
    }
}
