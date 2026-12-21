#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod fcm;
mod geocode;
mod login;
mod mobile;
mod qr;
mod riot_api;
#[cfg(any(windows, debug_assertions))]
mod setup;
mod totp;
mod tray;
mod ui;
mod vault;

use rune::{App, AppSpec, ColorScheme};

const APP_ID: &str = "com.riot2fa.rune";
const WINDOW_SIZE: (f32, f32) = (520.0, 640.0);
const MIN_SIZE: (f32, f32) = (440.0, 480.0);

fn headless_init_state() -> ui::State {
    ui::State::with_accounts(Vec::new())
}

fn desktop_init_state() -> ui::State {
    #[cfg(test)]
    {
        headless_init_state()
    }
    #[cfg(not(test))]
    {
        ui::State::load()
    }
}

fn app_spec(headless: bool) -> AppSpec<ui::State> {
    let init: fn() -> ui::State = if headless {
        headless_init_state
    } else {
        desktop_init_state
    };
    AppSpec {
        min_size: Some(MIN_SIZE),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        setup: Some(ui::setup),
        poll: Some(ui::poll),
        on_key: Some(ui::on_key),
        scenes: if headless { ui::SCENES } else { &[] },
        ..AppSpec::new("Riot 2FA", WINDOW_SIZE, init, ui::view)
    }
}

fn main() {
    #[cfg(any(windows, debug_assertions))]
    setup::run_if_asked();
    rune::set_app_id(APP_ID);
    let headless = rune::is_headless();
    if !headless && !rune::single_instance(APP_ID) {
        return;
    }
    let app = App::new(app_spec(headless)).color_scheme(ColorScheme::Dark);
    if headless {
        app.run();
    } else {
        tray::register_app_handle(app.handle());
        tray::attach(app).run();
    }
}

#[cfg(test)]
pub(crate) fn app_with_state(state: ui::State) -> App<ui::State> {
    App::new(app_spec(false))
        .with_state(state)
        .color_scheme(ColorScheme::Dark)
}
