//! Local file store under `data/` (gitignored): the scanner's output.
//!
//! Writes are atomic (tmp file + rename) so an interrupted run never
//! leaves a truncated file that a later incremental run would treat as
//! valid and skip. Every write has a tmp file of its own, so two writers
//! of one target — the CLI next to the MCP server, sharing a data
//! directory — never publish each other's half-written bytes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use serde_json::Value;

use crate::models::{Event, Registration};

/// The local file store: `events.json` under `root` merged by id across
/// runs, per-event files, written atomically (see the module docs).
#[derive(Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    /// A store rooted at `root`; nothing touches the disk until the
    /// first write.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn events_path(&self) -> PathBuf {
        self.root.join("events.json")
    }

    fn registrations_path(&self, event_id: u64) -> PathBuf {
        self.root
            .join("registrations")
            .join(format!("{event_id}.json"))
    }

    /// Path of one roster export, whether or not it exists yet:
    /// `<root>/rosters/<event_id>.xlsx`. For front-ends that report it.
    pub fn roster_path(&self, event_id: u64) -> PathBuf {
        self.root.join("rosters").join(format!("{event_id}.xlsx"))
    }

    /// Merge `events` into `data/events.json` keyed by `event_id`
    /// (upsert). Returns how many records the file holds afterwards.
    /// A corrupt existing index is an error, never a silent reset.
    ///
    /// # Errors
    ///
    /// When the root directory cannot be created, the existing index
    /// cannot be read or parsed, serialization fails, or the atomic
    /// write fails.
    pub fn save_events(&self, events: &[Event]) -> Result<usize> {
        // The index file lives directly in the root; other writers only
        // create their own subdirectories, so create the root here.
        fs::create_dir_all(&self.root)?;
        let mut index: BTreeMap<u64, Value> = match fs::read_to_string(self.events_path()) {
            Ok(text) => serde_json::from_str(&text)
                .with_context(|| format!("parse {}", self.events_path().display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => {
                return Err(e).with_context(|| format!("read {}", self.events_path().display()));
            }
        };
        for event in events {
            let value = serde_json::to_value(event)?;
            index.insert(event.event_id, value);
        }
        let text = serde_json::to_string_pretty(&index)?;
        write_atomic(&self.events_path(), text.as_bytes())?;
        Ok(index.len())
    }

    /// Whether `registrations/<event_id>.json` exists.
    pub fn has_registrations(&self, event_id: u64) -> bool {
        self.registrations_path(event_id).is_file()
    }

    /// Write registrations for one event (overwrites: the `event` command
    /// wants fresh data; `scan` checks `has_registrations` first).
    ///
    /// # Errors
    ///
    /// When the registrations cannot be serialized, the `registrations/`
    /// directory cannot be created, or the atomic write fails.
    pub fn save_registrations(&self, event_id: u64, registrations: &[Registration]) -> Result<()> {
        fs::create_dir_all(self.root.join("registrations"))?;
        let text = serde_json::to_string_pretty(registrations)?;
        write_atomic(&self.registrations_path(event_id), text.as_bytes())
    }

    /// Whether `rosters/<event_id>.xlsx` exists.
    pub fn has_roster(&self, event_id: u64) -> bool {
        self.roster_path(event_id).is_file()
    }

    /// Write one roster export (overwrites).
    ///
    /// # Errors
    ///
    /// When the `rosters/` directory cannot be created or the atomic
    /// write fails.
    pub fn save_roster(&self, event_id: u64, xlsx: &[u8]) -> Result<()> {
        fs::create_dir_all(self.root.join("rosters"))?;
        write_atomic(&self.roster_path(event_id), xlsx)
    }
}

/// Write via a tmp file in the same directory + rename, so readers see
/// either the old or the new complete file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = tmp_path(path);
    fs::write(&tmp, bytes).with_context(|| format!("write {}", tmp.display()))?;
    fs::rename(&tmp, path)
        .with_context(|| format!("rename {} -> {}", tmp.display(), path.display()))
}

/// A tmp file next to `path` that no other write uses:
/// `<stem>.tmp.<pid>-<sequence>`. The pid keeps processes apart (the CLI
/// next to the MCP server), the sequence keeps concurrent writes inside
/// one process apart.
///
/// shortcut: a write interrupted by a crash leaves its tmp file behind;
/// harmless next to the complete target — sweep such files only if they
/// ever show up in practice.
fn tmp_path(path: &Path) -> PathBuf {
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
    path.with_extension(format!("tmp.{}-{sequence}", std::process::id()))
}
