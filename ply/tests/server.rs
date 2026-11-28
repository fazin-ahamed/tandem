// SPDX-License-Identifier: AGPL-3.0-only
mod support;

use ply::audit::{create_segment, fulfill_opening, ServerOpening};
use ply::evidence::*;
use ply::integration;
use ply::model::{Batch, ServerReceipt};
use ply::server::PlyService;
use ply::store::Store;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;
use support::unsigned_batch;

struct Response {
    status: u16,
    body: Value,
}

fn call<T: Serialize>(port: u16, method: &str, path: &str, token: Option<&str>, body: T) -> Response {
    let payload = serde_json::to_string(&body).unwrap();
    let authorization = token.map(|token| format!("Authorization: Bearer {token}\r\n")).unwrap_or_default();
    let bootstrap = if path == "/v1/accounts" { "X-Ply-Bootstrap: synthetic-bootstrap-token-32-characters\r\n".to_string() }
        else if path == "/v1/admin/reviewers" { "X-Ply-Admin: synthetic-administrator-token-32-characters\r\n".to_string() }
        else { String::new() };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n{authorization}{bootstrap}\r\n{payload}",
        payload.len()
    );
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("service connects");
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split_whitespace().nth(1).unwrap_or("0").parse().unwrap_or(0);
    let body = response.split("\r\n\r\n").nth(1).unwrap_or("{}");
    let body = serde_json::from_str(body).unwrap_or_else(|_| json!({"raw": body}));
    Response { status, body }
}

fn account(port: u16, handle: &str, reviewer: bool) -> (String, String) {
    let response = call(port, "POST", if reviewer { "/v1/admin/reviewers" } else { "/v1/accounts" }, None, json!({"handle": handle}));
    assert_eq!(response.status, 200, "{:?}", response.body);
    (response.body["account"]["account_id"].as_str().unwrap().to_string(), response.body["account_token"].as_str().unwrap().to_string())
}

fn batch(account: &str, device: &DeviceSecret, device_id: &str, sequence: u64, start: i64, previous: Option<&ServerReceipt>) -> Batch {
    let mut batch = unsigned_batch(&device.key_id, sequence, start, start + 60);
    batch.account_id = account.into();
    batch.device_id = device_id.into();
    if let Some(previous) = previous {
        batch.previous_receipt_hash = Some(previous.receipt_hash.clone());
        batch.previous_server_nonce = Some(previous.nonce.clone());
    }
    sign_batch(batch, device).unwrap()
}

fn start_service(database: &str) -> (u16, thread::JoinHandle<Result<(), String>>) {
    let mut store = Store::connect(database).unwrap();
    store.migrate().unwrap();
    let server = DeviceSecret::generate("service-server");
    integration::install_receipt_chain(ReceiptChain::new(server)).unwrap();
    let service = PlyService {
        store,
        issue_batch: integration::issue_batch,
        select_audit: integration::select_audit,
        verify_opening: integration::verify_opening,
        bootstrap_token: "synthetic-bootstrap-token-32-characters".into(),
        admin_token: "synthetic-administrator-token-32-characters".into(),
        ui_origin: "http://127.0.0.1:8765".into(),
        clock: PlyService::system_time,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let handle = thread::spawn(move || service.serve(&format!("127.0.0.1:{port}")));
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return (port, handle);
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("service did not bind");
}

#[test]
fn real_postgres_http_receipts_audits_and_isolation() {
    let Ok(database) = std::env::var("PLY_TEST_DATABASE_URL") else {
        eprintln!("PLY_TEST_DATABASE_URL is not set, skipping disposable database integration");
        return;
    };
    {
        let mut store = Store::connect(&database).unwrap();
        store.raw_client().batch_execute(
            "DROP TABLE IF EXISTS ply_audit_events, ply_audit_requests, ply_transparency_checkpoints, ply_credit_receipts, ply_commit_receipts, ply_heartbeats, ply_batches, ply_upload_daily, ply_device_keys, ply_devices, ply_account_tokens, ply_accounts CASCADE",
        ).unwrap();
        store.migrate().unwrap();
    }
    let (port, _handle) = start_service(&database);
    let (builder_id, builder_token) = account(port, "builder", false);
    let (_reviewer_id, reviewer_token) = account(port, "reviewer", true);
    let (_other_id, other_token) = account(port, "other", false);
    assert_eq!(call(port, "POST", "/v1/accounts", None, json!({"handle": "attacker", "reviewer": true})).status, 400);
    let device = DeviceSecret::generate("device-key");
    let response = call(port, "POST", "/v1/devices", Some(&builder_token), json!({
        "device_id": "laptop",
        "key_id": device.key_id,
        "public_key_hex": device.public_key_hex,
        "trust_tier": "software"
    }));
    assert_eq!(response.status, 200, "{:?}", response.body);
    let response = call(port, "POST", "/v1/heartbeats", Some(&builder_token), json!({
        "device_id": "laptop",
        "heartbeats": [{"time": 100.0, "project": "example/project", "is_write": true}]
    }));
    assert_eq!(response.status, 200);
    assert_eq!(response.body["credit"], "claims_only");

    let start = PlyService::system_time() - 120;
    let first = batch(&builder_id, &device, "laptop", 1, start, None);
    let response = call(port, "POST", "/v1/batches", Some(&builder_token), &first);
    assert_eq!(response.status, 200, "{:?}", response.body);
    let first_receipt: ServerReceipt = serde_json::from_value(response.body["receipt"].clone()).unwrap();
    assert_eq!(first_receipt.sequence, 1);
    assert_eq!(call(port, "POST", "/v1/batches", Some(&builder_token), &first).status, 400);
    assert_eq!(call(port, "POST", "/v1/batches", Some(&other_token), &first).status, 403);

    let second = batch(&builder_id, &device, "laptop", 2, start + 60, Some(&first_receipt));
    let left = second.clone();
    let right = second.clone();
    let left_token = builder_token.clone();
    let right_token = builder_token.clone();
    let left_thread = thread::spawn(move || call(port, "POST", "/v1/batches", Some(&left_token), &left));
    let right_thread = thread::spawn(move || call(port, "POST", "/v1/batches", Some(&right_token), &right));
    let left = left_thread.join().unwrap();
    let right = right_thread.join().unwrap();
    assert_eq!(usize::from(left.status == 200) + usize::from(right.status == 200), 1, "left={} right={}", left.status, right.status);
    let successful = if left.status == 200 { left } else { right };
    let second_receipt: ServerReceipt = serde_json::from_value(successful.body["receipt"].clone()).unwrap();

    let rotated = DeviceSecret::generate("device-key-2");
    let response = call(port, "POST", "/v1/devices/rotate", Some(&builder_token), json!({
        "device_id": "laptop",
        "key_id": rotated.key_id,
        "public_key_hex": rotated.public_key_hex,
        "trust_tier": "software"
    }));
    assert_eq!(response.status, 200, "{:?}", response.body);
    let old_key = batch(&builder_id, &device, "laptop", 3, start + 120, Some(&second_receipt));
    assert_ne!(call(port, "POST", "/v1/batches", Some(&builder_token), &old_key).status, 200);
    let third = batch(&builder_id, &rotated, "laptop", 3, start + 120, Some(&second_receipt));
    let response = call(port, "POST", "/v1/batches", Some(&builder_token), &third);
    assert_eq!(response.status, 200, "{:?}", response.body);

    assert_eq!(call(port, "GET", "/v1/public/builder", None, json!({})).status, 404);
    assert_eq!(call(port, "PUT", "/v1/profile", Some(&builder_token), json!({"public": true})).status, 200);
    assert_eq!(call(port, "GET", "/v1/public/builder", None, json!({})).status, 200);
    assert_eq!(call(port, "GET", "/v1/stats", Some(&other_token), json!({})).status, 200);

    let response = call(port, "POST", "/v1/audits", Some(&builder_token), json!({
        "reason": "synthetic audit",
        "claimed_hours": 1.5,
        "uncertain_segments": ["0-600"]
    }));
    assert_eq!(response.status, 200, "{:?}", response.body);
    let audit = response.body["audit"].clone();
    let audit_id = audit["id"].as_str().unwrap();
    assert_eq!(call(port, "GET", &format!("/v1/audits/{audit_id}"), Some(&other_token), json!({})).status, 404);
    let reviewer_view = call(port, "GET", &format!("/v1/audits/{audit_id}"), Some(&reviewer_token), json!({}));
    assert_eq!(reviewer_view.status, 200);
    let requests: Vec<ServerOpening> = audit["selection"]["requests"].as_array().unwrap().iter().map(|item| serde_json::from_value(item["request"].clone()).unwrap()).collect();
    let first_batch: Batch = first;
    let local = create_segment(&builder_id, &first_batch.windows, &[7; 32], &mut rand::rngs::OsRng).unwrap();
    let index = requests.iter().position(|request| request.segment_id == local.commitment.metadata.segment_id).expect("first segment selected");
    let opened = fulfill_opening(&local, requests[index].clone(), PlyService::system_time()).unwrap();
    let opening_path = format!("/v1/audits/{audit_id}/open");
    let opening = opened.opening.clone().unwrap();
    let response = call(port, "POST", &opening_path, Some(&builder_token), &opening);
    assert_eq!(response.status, 200, "{:?}", response.body);
    assert!(response.body["recorded"].to_string().contains("verified"));

    let decision_path = format!("/v1/audits/{audit_id}/decision");
    assert_eq!(call(port, "POST", &decision_path, Some(&builder_token), json!({"outcome": "passed", "reason": "not a reviewer"})).status, 403);
    let response = call(port, "POST", &decision_path, Some(&reviewer_token), json!({"outcome": "passed", "reason": "synthetic opening verified"}));
    assert_eq!(response.status, 200, "{:?}", response.body);
    assert_eq!(call(port, "POST", &opening_path, Some(&builder_token), &opening).status, 409);
    assert_eq!(call(port, "GET", "/v1/audits", Some(&other_token), json!({})).status, 200);
}

#[test]
fn remote_plaintext_postgres_is_rejected_before_network_access() {
    let error = Store::connect("postgres://user:password@example.com/postgres?sslmode=disable");
    assert!(error.is_err());
}
