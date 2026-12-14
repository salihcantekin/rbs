//! The cursor as a separate track (ADR-0247): while a main-canvas recording runs with
//! the feature on, one cold thread writes the cursor file `<master stem>.cursor.jsonl`
//! and its shapes folder `<master stem>.cursors/` (format: `rbs-cursor`, spec
//! `recording/files.md`, "Cursor track").

mod run;
mod writer;

#[cfg(test)]
mod tests;
