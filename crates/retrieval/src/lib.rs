//! Passages and Retrieval (see CONTEXT.md in the Reference): how a note is
//! cut into Passages, what text each Passage embeds, and how a query becomes
//! the FTS5 keyword match. Ports of `Passage::Cutter`, `Passage` and
//! `Retrieval` in the Reference, checked against vectors/passages.json.

pub mod cutter;
pub mod embedder;
pub mod passage;
pub mod query;
pub mod rank;

pub use cutter::{CUTTER_VERSION, Cut, cuts};
