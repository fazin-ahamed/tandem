// SPDX-License-Identifier: AGPL-3.0-only
//! The tray icon. Linux desktops speak StatusNotifierItem over D-Bus; macOS and Windows have their own.

use futures_channel::mpsc::UnboundedSender;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Said {
    /// The icon was pressed, at this place on the screen when the desktop says.
    Pressed(i32, i32),
    Open,
    Panel,
    Pause(Option<u32>),
    Resume,
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    You,
    Both,
    Off,
    Silent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub icon: Icon,
    pub tip: String,
    pub paused: bool,
}

const MENU: [(&str, Said); 4] = [
    ("Open Tandem", Said::Open),
    ("Show today", Said::Panel),
    ("Pause for 30 minutes", Said::Pause(Some(30))),
    ("Pause until I resume", Said::Pause(None)),
];

/// The lines of the menu now. Resuming takes the place of both ways to pause.
fn menu(paused: bool) -> Vec<(&'static str, Said)> {
    let mut lines = MENU.to_vec();
    if paused {
        lines.truncate(2);
        lines.push(("Resume", Said::Resume));
    }
    lines.push(("Quit Tandem", Said::Quit));
    lines
}

/// Width, height, and red, green, blue and alpha for each pixel.
fn pixels(icon: Icon) -> (u32, u32, Vec<u8>) {
    let file: &[u8] = match icon {
        Icon::You => include_bytes!("../assets/tray/tray-you.png"),
        Icon::Both => include_bytes!("../assets/tray/tray-both.png"),
        Icon::Off => include_bytes!("../assets/tray/tray-off.png"),
        Icon::Silent => include_bytes!("../assets/tray/tray-disconnected.png"),
    };
    let mut reader = png::Decoder::new(std::io::Cursor::new(file))
        .read_info()
        .expect("a bundled icon");
    let mut data = vec![0; reader.output_buffer_size().expect("a small icon")];
    let info = reader.next_frame(&mut data).expect("a bundled icon");
    (info.width, info.height, data)
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use ksni::TrayMethods;

    struct Item {
        shown: Shown,
        said: UnboundedSender<Said>,
    }

    impl ksni::Tray for Item {
        fn id(&self) -> String {
            "tandem".into()
        }
        fn title(&self) -> String {
            "Tandem".into()
        }
        fn activate(&mut self, x: i32, y: i32, _: Option<String>) {
            let _ = self.said.unbounded_send(Said::Pressed(x, y));
        }
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            let (width, height, mut data) = pixels(self.shown.icon);
            // The protocol wants alpha first.
            for pixel in data.as_chunks_mut::<4>().0 {
                pixel.rotate_right(1);
            }
            vec![ksni::Icon {
                width: width as i32,
                height: height as i32,
                data,
            }]
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: self.shown.tip.clone(),
                ..Default::default()
            }
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            let lines = menu(self.shown.paused).into_iter();
            lines
                .map(|(label, said)| {
                    ksni::menu::StandardItem {
                        label: label.into(),
                        activate: Box::new(move |item: &mut Self, _| {
                            let _ = item.said.unbounded_send(said);
                        }),
                        ..Default::default()
                    }
                    .into()
                })
                .collect()
        }
    }

    pub struct Tray(ksni::Handle<Item>);

    impl Tray {
        /// `None` when this desktop has no tray and never will.
        pub async fn start(shown: Shown, said: UnboundedSender<Said>) -> Option<Tray> {
            // A bar that starts after the app still gets the icon.
            let item = Item { shown, said }.assume_sni_available(true);
            match item.spawn().await {
                Ok(handle) => Some(Tray(handle)),
                Err(error) => {
                    eprintln!("tandem: no tray icon: {error}");
                    None
                }
            }
        }

        pub async fn show(&self, shown: Shown) {
            self.0.update(|item| item.shown = shown).await;
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;
    use tray_icon::menu::{Menu, MenuEvent, MenuItem};
    use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

    pub struct Tray(TrayIcon);

    fn image(icon: Icon) -> Option<tray_icon::Icon> {
        let (width, height, data) = pixels(icon);
        tray_icon::Icon::from_rgba(data, width, height).ok()
    }

    fn written(paused: bool) -> Menu {
        let written = Menu::new();
        for (label, said) in menu(paused) {
            let _ = written.append(&MenuItem::with_id(format!("{said:?}"), label, true, None));
        }
        written
    }

    impl Tray {
        /// Must run on the main thread, where both systems keep their icons.
        pub async fn start(shown: Shown, said: UnboundedSender<Said>) -> Option<Tray> {
            let pressed = said.clone();
            TrayIconEvent::set_event_handler(Some(move |event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } = event
                {
                    let at = Said::Pressed(position.x as i32, position.y as i32);
                    let _ = pressed.unbounded_send(at);
                }
            }));
            MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
                let all = menu(false).into_iter().chain(menu(true));
                for (_, line) in all {
                    if event.id.0 == format!("{line:?}") {
                        let _ = said.unbounded_send(line);
                        return;
                    }
                }
            })));
            let built = TrayIconBuilder::new()
                .with_tooltip(&shown.tip)
                .with_menu(Box::new(written(shown.paused)))
                .with_menu_on_left_click(false);
            let built = match image(shown.icon) {
                Some(icon) => built.with_icon(icon),
                None => built,
            };
            match built.build() {
                Ok(icon) => Some(Tray(icon)),
                Err(error) => {
                    eprintln!("tandem: no tray icon: {error}");
                    None
                }
            }
        }

        pub async fn show(&self, shown: Shown) {
            let _ = self.0.set_tooltip(Some(&shown.tip));
            let _ = self.0.set_icon(image(shown.icon));
            self.0.set_menu(Some(Box::new(written(shown.paused))));
        }
    }
}

pub use system::Tray;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_square_and_has_four_bytes_a_pixel() {
        for icon in [Icon::You, Icon::Both, Icon::Off, Icon::Silent] {
            let (w, h, data) = pixels(icon);
            assert_eq!((w, data.len()), (h, (w * h * 4) as usize), "{icon:?}");
        }
    }

    #[test]
    fn resuming_replaces_pausing_in_the_menu() {
        let has = |paused, said| menu(paused).iter().any(|l| l.1 == said);
        assert!(has(true, Said::Resume) && !has(true, Said::Pause(None)));
        assert!(!has(false, Said::Resume) && has(false, Said::Pause(None)));
        assert!(has(true, Said::Quit) && has(false, Said::Quit));
    }
}
