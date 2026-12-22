use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use rune::{
    App, AppHandle, CloseResponse, QuitResponse, SvgRasterOptions, Tray, TrayEvent, TrayIcon,
    TrayItem, TraySpec, Tx,
};

use crate::ui;

static HOST_SHOWN: AtomicBool = AtomicBool::new(false);
static APP_HANDLE: OnceLock<AppHandle<ui::State>> = OnceLock::new();

pub fn register_app_handle(handle: AppHandle<ui::State>) {
    let _ = APP_HANDLE.set(handle);
}

pub fn show_main_window() {
    if let Some(handle) = APP_HANDLE.get() {
        handle.open();
    }
}

pub fn hide_main_window() {
    if let Some(handle) = APP_HANDLE.get() {
        handle.hide();
    }
}

pub fn attach(app: App<ui::State>) -> App<ui::State> {
    let handle = app.handle();
    let mut tray: Option<Tray> = None;
    let mut attempted = false;
    HOST_SHOWN.store(false, Ordering::Release);
    app.keep_running()
        .release_gpu_when_closed()
        .on_close_request(on_close_request)
        .on_quit_request(on_quit_request)
        .on_visibility(on_visibility)
        .on_ready(move |_| {
            if attempted || tray.is_some() {
                return;
            }
            attempted = true;
            let event_handle = handle.clone();
            let spec = TraySpec::new(crate::APP_ID, "Riot 2FA", tray_icon())
                .tooltip("Riot 2FA")
                .menu(vec![
                    TrayItem::action("show", "Show"),
                    TrayItem::action("hide", "Hide"),
                    TrayItem::Separator,
                    TrayItem::action("quit", "Quit"),
                ]);
            match Tray::new(spec, move |event| on_event(&event_handle, event)) {
                Ok(created) => {
                    HOST_SHOWN.store(created.host_shown() == Some(true), Ordering::Release);
                    tray = Some(created);
                }
                Err(_) => HOST_SHOWN.store(false, Ordering::Release),
            }
        })
}

fn on_event(handle: &AppHandle<ui::State>, event: TrayEvent) {
    match event {
        TrayEvent::Activate { token } => {
            if HOST_SHOWN.load(Ordering::Acquire)
                && handle.is_visible()
                && handle.is_minimized() != Some(true)
            {
                handle.hide();
            } else if let Some(token) = token.filter(|token| !token.is_empty()) {
                handle.activate(token);
            } else {
                handle.open();
            }
        }
        TrayEvent::Menu(id) => match id.as_str() {
            "show" => handle.open(),
            "hide" if HOST_SHOWN.load(Ordering::Acquire) => handle.hide(),
            "hide" => handle.show(),
            "quit" => handle.request_quit(),
            _ => {}
        },
        TrayEvent::HostChanged(shown) => {
            HOST_SHOWN.store(shown, Ordering::Release);
            if !shown {
                handle.show();
            }
        }
        _ => {}
    }
}

fn on_close_request(state: &mut ui::State, tx: &mut Tx) -> CloseResponse {
    if HOST_SHOWN.load(Ordering::Acquire) {
        CloseResponse::Close
    } else {
        if state.ready_to_quit() {
            tx.quit();
        }
        CloseResponse::Defer
    }
}

fn on_quit_request(state: &mut ui::State, _tx: &mut Tx) -> QuitResponse {
    if state.ready_to_quit() {
        QuitResponse::Quit
    } else {
        show_main_window();
        QuitResponse::Defer
    }
}

fn on_visibility(state: &mut ui::State, _visible: bool, _tx: &mut Tx) {
    state.revealed.fill(false);
    if matches!(
        state.modal.as_ref(),
        Some(ui::state::Modal::ViewSecret { .. } | ui::state::Modal::Share { .. })
    ) {
        state.dismiss_modal_for_hide();
    }
}

fn tray_icon() -> TrayIcon {
    let shield = rune_theme_opencode::icons::SHIELD
        .body
        .replace("currentColor", "#ffffff");
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 20 20"><rect x="1" y="1" width="18" height="18" rx="5" fill="#d9363e"/><g transform="translate(4 4) scale(0.6)">{shield}</g></svg>"##
    );
    let render = |side: u32| {
        rune::svg_rgba_with_options(svg.as_bytes(), &SvgRasterOptions::new(side))
            .expect("tray icon SVG renders")
    };
    let (width, height, pixels) = render(22);
    let (wide_width, wide_height, wide_pixels) = render(44);
    TrayIcon::rgba(width, height, pixels)
        .with_rgba(wide_width, wide_height, wide_pixels)
        .point_size(22.0, 22.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::login::{LoginProgress, LoginStage};
    use crate::ui::state::{Modal, State};
    use rune::Tx;

    #[test]
    fn tray_icon_renders_two_scales() {
        let icon = tray_icon();
        assert_eq!((icon.width, icon.height), (22, 22));
        assert_eq!(icon.rgba.len(), 22 * 22 * 4);
        assert_eq!(icon.variants.len(), 1);
        assert_eq!((icon.variants[0].width, icon.variants[0].height), (44, 44));
        assert_eq!(icon.variants[0].rgba.len(), 44 * 44 * 4);
        assert!(icon.rgba.chunks_exact(4).any(|p| p[3] == 255 && p[0] > 200));
    }

    #[test]
    fn close_hides_only_when_the_host_is_shown() {
        let mut state = State::with_accounts(Vec::new());
        HOST_SHOWN.store(true, Ordering::Release);
        assert_eq!(
            on_close_request(&mut state, &mut Tx::default()),
            CloseResponse::Close
        );
        HOST_SHOWN.store(false, Ordering::Release);
        assert_eq!(
            on_close_request(&mut state, &mut Tx::default()),
            CloseResponse::Defer
        );
    }

    #[test]
    fn quitting_waits_while_riot_is_turning_on_2fa() {
        let mut state = State::with_accounts(Vec::new());
        let quit = |state: &mut State| on_quit_request(state, &mut Tx::default());
        assert_eq!(quit(&mut state), QuitResponse::Quit);

        let linking = LoginProgress::new(Default::default());
        state.show_login(linking.clone());
        assert!(linking.advance(LoginStage::Linking));
        assert_eq!(quit(&mut state), QuitResponse::Defer);

        let signing_in = LoginProgress::new(Default::default());
        state.show_login(signing_in.clone());
        assert!(signing_in.advance(LoginStage::SigningIn));
        assert_eq!(quit(&mut state), QuitResponse::Quit);
        assert!(!signing_in.advance(LoginStage::Linking));
    }

    #[test]
    fn visibility_change_masks_secrets() {
        let mut state = State::with_accounts(Vec::new());
        state.revealed = vec![true, true];
        state.modal = Some(Modal::ViewSecret { index: 0 });
        on_visibility(&mut state, false, &mut Tx::default());
        assert!(state.revealed.iter().all(|revealed| !revealed));
        assert!(state.modal.is_none());

        state.revealed = vec![true];
        state.modal = Some(Modal::Share {
            index: 0,
            code: "RIOT2FA1-secret".into(),
        });
        on_visibility(&mut state, true, &mut Tx::default());
        assert!(state.revealed.iter().all(|revealed| !revealed));
        assert!(state.modal.is_none());
    }
}
