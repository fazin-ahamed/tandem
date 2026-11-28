// SPDX-License-Identifier: AGPL-3.0-only
#![allow(dead_code)]
use ply::model::{segment_key, Batch, Flag, Metric, Origin, SignalFamily, Window, BATCH_DOMAIN, SIGNATURE_ALGORITHM};
use std::collections::BTreeMap;

pub fn human_window(start: i64) -> Window {
    Window::new(start, start + 60, "example/project", Origin::Human)
        .with_count(Metric::KeyboardEvents, 12)
        .with_count(Metric::TypedChars, 10)
        .with_count(Metric::DiffAdded, 2)
        .with_count(Metric::WorkspaceWrites, 1)
        .with_flag(Flag::EditorForeground, true)
        .with_flag(Flag::WorkForeground, true)
        .with_flag(Flag::SameTaskCluster, true)
        .with_flag(Flag::TimestampsMonotonic, true)
        .with_flag(Flag::PointerCoupled, true)
        .with_flag(Flag::ClockSkewBound, true)
        .with_flag(Flag::DeviceSignatureValid, true)
        .with_family(SignalFamily::OsInput)
        .with_family(SignalFamily::BufferDelta)
        .with_family(SignalFamily::Process)
}

pub fn unsigned_batch(key_id: &str, sequence: u64, client_start: i64, client_end: i64) -> Batch {
    let windows = (client_start..client_end).step_by(60).map(human_window).collect::<Vec<_>>();
    let mut segment_roots = BTreeMap::new();
    segment_roots.insert(segment_key(client_start), "11".repeat(32));
    Batch {
        schema_version: 1,
        account_id: "account-a".into(),
        device_id: "device-a".into(),
        key_id: key_id.into(),
        signature_algorithm: SIGNATURE_ALGORITHM.into(),
        sequence,
        previous_receipt_hash: None,
        client_start,
        client_end,
        previous_server_nonce: None,
        segment_roots,
        windows,
        payload_root: "00".repeat(32),
        signature: String::new(),
    }
}

pub fn domain_marker() -> &'static str { BATCH_DOMAIN }
