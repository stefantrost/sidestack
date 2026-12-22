//! The icon in the top bar. It stays when the window is closed.

use rune::login_item::LoginItemStatus;
use rune::{AppHandle, Tray, TrayError, TrayEvent, TrayIcon, TrayItem, TraySpec};
use sidestack_core::describe::risks;

use crate::state::App;

const PROJECTS: usize = 5;
/// Menu ids: `PROJECT` is followed by the project's key.
const PROJECT: &str = "project:";
const OPEN: &str = "open";
const LOGIN: &str = "login";
const QUIT: &str = "quit";

/// Must be called on the main thread.
pub fn new(app: AppHandle<App>) -> Result<Tray, TrayError> {
    let spec = TraySpec::new("de.techscene.sidestack", "Sidestack", icon())
        .tooltip("Sidestack")
        .menu(vec![TrayItem::action(OPEN, "Open Sidestack"), TrayItem::action(QUIT, "Quit Sidestack")])
        .menu_on_primary_click(true);
    Tray::new(spec, move |event| match event {
        // The menu shows what is known, and is brought up to date while it is open.
        TrayEvent::MenuOpened => app.update_if(|s, _| {
            s.scan();
            false
        }),
        TrayEvent::Activate { .. } => app.open(),
        TrayEvent::Menu(id) => match id.as_str() {
            OPEN => app.open(),
            LOGIN => app.update(|s, _| s.toggle_login()),
            QUIT => app.quit(),
            id => {
                if let Some(key) = id.strip_prefix(PROJECT).map(str::to_owned) {
                    app.update(|s, _| s.select(key));
                    app.open();
                }
            }
        },
        _ => {}
    })
}

pub fn menu(s: &App) -> Vec<TrayItem> {
    let projects = s.projects.as_deref().unwrap_or_default();
    let mut menu = Vec::new();
    if s.projects.is_some() {
        let at_risk: Vec<_> = projects.iter().filter(|f| f.work_at_risk()).collect();
        let title = if at_risk.is_empty() {
            "No work at risk in recent projects"
        } else {
            "Work that could get lost"
        };
        menu.push(TrayItem::action("title", title).enabled(false));
        for facts in at_risk.iter().take(PROJECTS) {
            let name = &facts.project.name;
            let shared = projects.iter().filter(|f| f.project.name == *name).count() > 1;
            let name = if shared { facts.project.key() } else { name.clone() };
            let label = format!("{name}: {}", risks(facts).join(", "));
            menu.push(TrayItem::action(format!("{PROJECT}{}", facts.project.key()), label));
        }
        if at_risk.len() > PROJECTS {
            let more = format!("{} more in Sidestack", at_risk.len() - PROJECTS);
            menu.push(TrayItem::action("more", more).enabled(false));
        }
        menu.push(TrayItem::Separator);
    }
    menu.push(TrayItem::action(OPEN, "Open Sidestack"));
    // Only an installed app can start at login.
    let known =
        s.login.is_some_and(|l| !matches!(l, LoginItemStatus::NotFound | LoginItemStatus::Unsupported));
    let on = s.login.is_some_and(LoginItemStatus::is_enabled);
    menu.push(TrayItem::check(LOGIN, "Start at Login", on).enabled(known));
    menu.push(TrayItem::Separator);
    menu.push(TrayItem::action(QUIT, "Quit Sidestack"));
    menu
}

/// The app icon's three bars. The system colors it to suit the top bar.
fn icon() -> TrayIcon {
    const SIZE: u32 = 44;
    /// Left edge and top edge of each bar, in pixels.
    const BARS: [(f32, f32); 3] = [(6.0, 9.0), (13.0, 18.5), (6.0, 28.0)];
    const HALF: (f32, f32) = (12.5, 3.5);
    const RADIUS: f32 = 2.5;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            // How far the pixel's center is inside the nearest bar's rounded outline.
            let inside = BARS.iter().map(|(left, top)| {
                let dx = ((x as f32 + 0.5) - (left + HALF.0)).abs() - (HALF.0 - RADIUS);
                let dy = ((y as f32 + 0.5) - (top + HALF.1)).abs() - (HALF.1 - RADIUS);
                RADIUS - dx.max(0.0).hypot(dy.max(0.0)) - dx.max(dy).min(0.0)
            });
            let alpha = (inside.fold(f32::MIN, f32::max) + 0.5).clamp(0.0, 1.0);
            pixels.extend([0, 0, 0, (alpha * 255.0).round() as u8]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels).template(true)
}
