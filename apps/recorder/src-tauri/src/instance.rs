// SPDX-License-Identifier: AGPL-3.0-only
//! Keep Tauri's Linux single-instance protocol interoperable across updates.
//! Only the widget/hidden switches matter. Never forward paths or arbitrary arguments.
use tauri::{AppHandle, Manager};
use zbus::{Connection, connection::Builder};

struct Activation(AppHandle);

#[zbus::interface(name = "org.SingleInstance.DBus")]
impl Activation {
    fn execute_callback(&self, args: Vec<String>, _cwd: String) {
        super::reopen(&self.0, &args);
    }
}

pub fn start(app: &AppHandle) -> zbus::Result<()> {
    let name = format!("{}.SingleInstance", app.config().identifier);
    let path = format!("/{}", name.replace('.', "/").replace('-', "_"));
    let claim = Builder::session()
        .serve_at(path.as_str(), Activation(app.clone()))
        .name(name.as_str())
        .replace_existing_names(false)
        .allow_name_replacements(false)
        .build();
    match zbus::block_on(claim) {
        Ok(connection) => {
            app.manage(connection);
        }
        Err(zbus::Error::NameTaken) => {
            let args: Vec<_> = std::env::args_os()
                .filter(|a| a == "--widget" || a == "--hidden")
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let conn = zbus::block_on(Connection::session())?;
            zbus::block_on(conn.call_method(
                Some(name.as_str()),
                path.as_str(),
                Some("org.SingleInstance.DBus"),
                "ExecuteCallback",
                &(args, ""),
            ))?;
            app.cleanup_before_exit();
            std::process::exit(0);
        }
        // A desktop without a session bus can still run the widget.
        Err(_) => eprintln!("Tandem could not register the tray on the session bus."),
    }
    Ok(())
}
