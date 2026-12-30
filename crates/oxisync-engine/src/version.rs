//! Syncthing version-vector comparison, merging, and conflict winner selection.

use std::collections::BTreeMap;

use oxisync_proto::{Counter, FileInfo, Vector};

/// Partial ordering between two version vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionOrdering {
    /// Vectors contain identical logical counters.
    Equal,
    /// Left vector strictly dominates right vector.
    Greater,
    /// Right vector strictly dominates left vector.
    Lesser,
    /// Vectors diverged concurrently (true conflict).
    Concurrent,
}

/// Result of selecting the globally winning version between two [`FileInfo`] records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Winner {
    /// Left record wins without conflict.
    Left,
    /// Right record wins without conflict.
    Right,
    /// Left record wins tie-breaking on a concurrent conflict.
    LeftConflict,
    /// Right record wins tie-breaking on a concurrent conflict.
    RightConflict,
    /// Both records have identical version vectors.
    Equal,
}

/// Computes the partial ordering between `a` and `b`.
#[must_use]
pub fn compare_vectors(a: &Vector, b: &Vector) -> VersionOrdering {
    let mut map: BTreeMap<u64, (u64, u64)> = BTreeMap::new();
    for c in &a.counters {
        let entry = map.entry(c.id).or_insert((0, 0));
        entry.0 = entry.0.max(c.value);
    }
    for c in &b.counters {
        let entry = map.entry(c.id).or_insert((0, 0));
        entry.1 = entry.1.max(c.value);
    }

    let mut a_gt = false;
    let mut b_gt = false;
    for (av, bv) in map.into_values() {
        if av > bv {
            a_gt = true;
        } else if bv > av {
            b_gt = true;
        }
    }

    match (a_gt, b_gt) {
        (false, false) => VersionOrdering::Equal,
        (true, false) => VersionOrdering::Greater,
        (false, true) => VersionOrdering::Lesser,
        (true, true) => VersionOrdering::Concurrent,
    }
}

/// Returns a new canonical [`Vector`] with `short_device_id` incremented by `1`.
#[must_use]
pub fn increment_vector(vec: &Vector, short_device_id: u64) -> Vector {
    let mut map: BTreeMap<u64, u64> = BTreeMap::new();
    for c in &vec.counters {
        let entry = map.entry(c.id).or_insert(0);
        *entry = (*entry).max(c.value);
    }
    let entry = map.entry(short_device_id).or_insert(0);
    *entry = entry.saturating_add(1);
    Vector {
        counters: map
            .into_iter()
            .map(|(id, value)| Counter { id, value })
            .collect(),
    }
}

/// Merges two version vectors by taking the element-wise maximum counter per device.
#[must_use]
pub fn merge_vectors(a: &Vector, b: &Vector) -> Vector {
    let mut map: BTreeMap<u64, u64> = BTreeMap::new();
    for c in a.counters.iter().chain(b.counters.iter()) {
        let entry = map.entry(c.id).or_insert(0);
        *entry = (*entry).max(c.value);
    }
    Vector {
        counters: map
            .into_iter()
            .map(|(id, value)| Counter { id, value })
            .collect(),
    }
}

/// Derives Syncthing's 64-bit short device ID from the first 8 bytes (big-endian)
/// of a 32-byte Device ID digest.
#[must_use]
pub fn short_device_id(id_bytes: &[u8; 32]) -> u64 {
    u64::from_be_bytes([
        id_bytes[0],
        id_bytes[1],
        id_bytes[2],
        id_bytes[3],
        id_bytes[4],
        id_bytes[5],
        id_bytes[6],
        id_bytes[7],
    ])
}

/// Selects the winning [`FileInfo`] according to Syncthing's conflict resolution rules.
///
/// A strictly dominating version vector always wins. On concurrent versions,
/// newer `modified_s`, then `modified_ns`, then higher `modified_by` wins.
#[must_use]
pub fn select_global_winner(left: &FileInfo, right: &FileInfo) -> Winner {
    match compare_vectors(&left.version, &right.version) {
        VersionOrdering::Equal => Winner::Equal,
        VersionOrdering::Greater => Winner::Left,
        VersionOrdering::Lesser => Winner::Right,
        VersionOrdering::Concurrent => {
            let lhs = (left.modified_s, left.modified_ns, left.modified_by);
            let rhs = (right.modified_s, right.modified_ns, right.modified_by);
            if lhs >= rhs {
                Winner::LeftConflict
            } else {
                Winner::RightConflict
            }
        }
    }
}
