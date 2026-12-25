// SPDX-License-Identifier: AGPL-3.0-only
//! Explicit, single-sample coverage check. Does not start the daemon or change "windows on".
#[path = "../src/front.rs"]
#[allow(dead_code)]
mod front;

fn main() {
    if std::env::args_os().skip(1).ne(["--experimental-context"]) {
        eprintln!("Disabled. Pass --experimental-context to check the foreground category once.");
        return;
    }
    match front::Front::open().and_then(|mut front| front.surface()) {
        Ok(Some(surface)) => println!("Foreground category {surface:?}."),
        Ok(None) => println!("No recognized foreground category."),
        Err(_) => println!("Foreground source unavailable."),
    }
    println!("Project and interaction duration unknown. No time added.");
}
