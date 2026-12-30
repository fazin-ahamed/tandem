// SPDX-License-Identifier: AGPL-3.0-only
//! Gives the Windows program its icon, and the manifest gpui needs to draw sharply on every screen.

fn main() {
    println!("cargo:rerun-if-changed=assets/windows");
    println!("cargo:rerun-if-changed=assets/app/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_resource::compile("assets/windows/app.rc", embed_resource::NONE)
            .manifest_required()
            .expect("the icon and the manifest");
    }
}
