//! System-tray controls for unattended dashboard operation.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum TrayAction {
    ToggleDashboard,
    OpenSettings,
    Quit,
}

#[cfg(windows)]
pub struct TrayController {
    _icon: tray_icon::TrayIcon,
    toggle_id: tray_icon::menu::MenuId,
    settings_id: tray_icon::menu::MenuId,
    quit_id: tray_icon::menu::MenuId,
}

#[cfg(windows)]
impl TrayController {
    pub fn new() -> anyhow::Result<Self> {
        use tray_icon::menu::{Menu, MenuItem};
        use tray_icon::{Icon, TrayIconBuilder};

        let toggle = MenuItem::new("Show / hide dashboard", true, None);
        let settings = MenuItem::new("Open settings", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::with_items(&[&toggle, &settings, &quit])?;
        let icon = Icon::from_rgba(icon_pixels(), 32, 32)?;
        let tray = TrayIconBuilder::new()
            .with_tooltip("Ampy")
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .build()?;
        Ok(Self {
            _icon: tray,
            toggle_id: toggle.id().clone(),
            settings_id: settings.id().clone(),
            quit_id: quit.id().clone(),
        })
    }

    pub fn poll(&self) -> Option<TrayAction> {
        let event = tray_icon::menu::MenuEvent::receiver().try_recv().ok()?;
        if event.id == self.toggle_id {
            Some(TrayAction::ToggleDashboard)
        } else if event.id == self.settings_id {
            Some(TrayAction::OpenSettings)
        } else if event.id == self.quit_id {
            Some(TrayAction::Quit)
        } else {
            None
        }
    }
}

/// Ampy98-skin Ampy (idle frame), embedded at 32x32 for the notification area.
#[cfg(windows)]
fn icon_pixels() -> Vec<u8> {
    static ICON: &[u8] = include_bytes!("../assets/tray-32.png");
    tiny_skia::Pixmap::decode_png(ICON)
        .map(|pixmap| pixmap.take())
        .unwrap_or_else(|_| vec![0; 32 * 32 * 4])
}

#[cfg(not(windows))]
pub struct TrayController;

#[cfg(not(windows))]
impl TrayController {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self)
    }

    pub fn poll(&self) -> Option<TrayAction> {
        None
    }
}
