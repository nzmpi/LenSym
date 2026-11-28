//! Append-only, per-path event log with a running SHA-256.
//!
//! Canonical byte form: the concatenation of one frame per event, in the order the
//! events were processed:
//!
//! ```text
//! time_ms: u64 little-endian | len: u32 little-endian | event: prost encoding (len bytes)
//! ```
//!
//! The log hash is the SHA-256 of exactly those bytes, updated on every append.
//! prost encoding is canonical for a given value as long as event messages have no
//! maps (iteration order) and no floats (the project bans them in anything hashed).

use prost::Message;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq)]
pub struct LogEntry<E> {
    pub time_ms: u64,
    pub event: E,
}

#[derive(Clone, Debug)]
pub struct EventLog<E> {
    entries: Vec<LogEntry<E>>,
    hasher: Sha256,
}

impl<E> Default for EventLog<E> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            hasher: Sha256::new(),
        }
    }
}

impl<E: Message + Default> EventLog<E> {
    pub fn append(&mut self, time_ms: u64, event: E) {
        let mut frame = Vec::new();
        encode_frame(time_ms, &event, &mut frame);
        self.hasher.update(&frame);
        self.entries.push(LogEntry { time_ms, event });
    }

    pub fn entries(&self) -> &[LogEntry<E>] {
        &self.entries
    }

    /// SHA-256 of the canonical bytes appended so far.
    pub fn hash(&self) -> [u8; 32] {
        self.hasher.clone().finalize().into()
    }

    /// The canonical byte form (see the module docs).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for e in &self.entries {
            encode_frame(e.time_ms, &e.event, &mut out);
        }
        out
    }

    /// Parses the canonical byte form. The hash is recomputed from the re-encoded
    /// events, so a non-canonical input gets a different hash than its own bytes.
    pub fn decode(mut bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut log = Self::default();
        while !bytes.is_empty() {
            let (time, rest) = bytes
                .split_first_chunk::<8>()
                .ok_or(DecodeError::Truncated)?;
            let (len, rest) = rest
                .split_first_chunk::<4>()
                .ok_or(DecodeError::Truncated)?;
            let len = u32::from_le_bytes(*len) as usize;
            if rest.len() < len {
                return Err(DecodeError::Truncated);
            }
            let (payload, rest) = rest.split_at(len);
            log.append(u64::from_le_bytes(*time), E::decode(payload)?);
            bytes = rest;
        }
        Ok(log)
    }
}

fn encode_frame<E: Message>(time_ms: u64, event: &E, out: &mut Vec<u8>) {
    let len = u32::try_from(event.encoded_len()).expect("event larger than 4 GiB");
    out.extend_from_slice(&time_ms.to_le_bytes());
    out.extend_from_slice(&len.to_le_bytes());
    event.encode(out).expect("Vec<u8> grows as needed");
}

#[derive(Debug)]
pub enum DecodeError {
    Truncated,
    Event(prost::DecodeError),
}

impl From<prost::DecodeError> for DecodeError {
    fn from(e: prost::DecodeError) -> Self {
        Self::Event(e)
    }
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Truncated => f.write_str("event log truncated"),
            Self::Event(e) => write!(f, "bad event in log: {e}"),
        }
    }
}

impl std::error::Error for DecodeError {}
