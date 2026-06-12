//! Snapshot transport for the Android/USB companion display.
//!
//! The PC streams frames to a connected phone over a length-prefixed TCP stream
//! tunnelled through USB by `adb reverse`. The framing is deliberately trivial —
//! a 4-byte big-endian length followed by JSON — so the same
//! `read_frame`/`write_frame` pair works on both ends and is easy to reimplement
//! if a non-Rust client is ever needed. The frame payload is generic so callers
//! can stream a bare snapshot or a richer companion frame (snapshot + skin +
//! layout) without changing the framing.

use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io::{self, Read, Write};

/// Default loopback port the PC binds and the phone connects to (via
/// `adb reverse tcp:PORT tcp:PORT`).
pub const DEFAULT_PORT: u16 = 8077;

/// Maximum accepted frame length (1 MiB) — snapshots are a few KB; this guards
/// a malformed peer from triggering a huge allocation.
const MAX_FRAME: u32 = 1 << 20;

/// Serializes a value into a length-prefixed JSON frame.
#[must_use]
pub fn encode_frame<T: Serialize>(value: &T) -> Vec<u8> {
    let json = serde_json::to_vec(value).unwrap_or_default();
    let len = u32::try_from(json.len()).unwrap_or(0);
    let mut frame = Vec::with_capacity(json.len() + 4);
    frame.extend_from_slice(&len.to_be_bytes());
    frame.extend_from_slice(&json);
    frame
}

/// Writes one frame to a stream.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    writer.write_all(&encode_frame(value))?;
    writer.flush()
}

/// Reads one frame from a stream, blocking until a full frame arrives.
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> io::Result<T> {
    let mut len_bytes = [0u8; 4];
    reader.read_exact(&mut len_bytes)?;
    let len = u32::from_be_bytes(len_bytes);
    if len == 0 || len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid snapshot frame length {len}"),
        ));
    }
    let mut buf = vec![0u8; len as usize];
    reader.read_exact(&mut buf)?;
    serde_json::from_slice(&buf).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::HardwareSnapshot;

    #[test]
    fn frame_round_trips_a_snapshot() {
        let snapshot = HardwareSnapshot::demo();
        let frame = encode_frame(&snapshot);
        let mut cursor = io::Cursor::new(frame);
        let decoded: HardwareSnapshot = read_frame(&mut cursor).expect("decode");
        assert_eq!(decoded.cpu.name, snapshot.cpu.name);
        assert_eq!(
            decoded.cpu.utilization_percent,
            snapshot.cpu.utilization_percent
        );
        assert_eq!(decoded.gpus.len(), snapshot.gpus.len());
    }

    #[test]
    fn rejects_oversized_frame_length() {
        let mut bogus = io::Cursor::new(vec![0xFF, 0xFF, 0xFF, 0xFF]);
        let decoded: io::Result<HardwareSnapshot> = read_frame(&mut bogus);
        assert!(decoded.is_err());
    }
}
