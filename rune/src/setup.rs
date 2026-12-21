use rune::{col, el, icon, row, text, Align, App, AppSpec, ColorScheme, Cx, El, Latest, Tx, Waker};
use rune_kit::{Button, ButtonVariant, Checkbox, ControlSize, Kit, Spinner};
use rune_theme_opencode::icons as ic;

use crate::ui::style::{self, pressable, swap, BODY, PAGE_TITLE, SMALL};

const WINDOW_SIZE: (f32, f32) = (420.0, 400.0);

type InstallResult = Result<(), String>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Stage {
    Welcome,
    Installing,
    Done,
    Failed(String),
}

struct Setup {
    stage: Stage,
    folder: String,
    running: bool,
    desktop_shortcut: bool,
    job: Latest<InstallResult>,
}

impl Setup {
    fn new(folder: String, running: bool) -> Self {
        Self {
            stage: Stage::Welcome,
            folder,
            running,
            desktop_shortcut: true,
            job: Latest::default(),
        }
    }

    fn install(&mut self) {
        if self.stage == Stage::Installing {
            return;
        }
        self.stage = Stage::Installing;
        let desktop_shortcut = self.desktop_shortcut;
        self.job
            .request((), move |_| engine::install(desktop_shortcut));
    }
}

pub fn run_if_asked() {
    if engine::should_open_window() {
        rune::set_app_id("com.riot2fa.rune.setup");
        App::new(app_spec()).color_scheme(ColorScheme::Dark).run();
        std::process::exit(0);
    }
    engine::run_command_line();
}

fn app_spec() -> AppSpec<Setup> {
    AppSpec {
        min_size: Some(WINDOW_SIZE),
        fonts: rune_theme_opencode::FONTS,
        families: rune_theme_opencode::FAMILIES,
        setup: Some(|state, waker: Waker| state.job.set_waker(waker)),
        poll: Some(poll),
        scenes: SCENES,
        ..AppSpec::new("Riot 2FA Setup", WINDOW_SIZE, engine::initial, view)
    }
}

fn poll(state: &mut Setup, _clock: f64, tx: &mut Tx) -> bool {
    let Some(result) = state.job.take() else {
        return false;
    };
    tx.animated();
    state.stage = match result {
        Ok(()) => Stage::Done,
        Err(message) => Stage::Failed(message),
    };
    true
}

fn view(state: &Setup, cx: &mut Cx<Setup>) -> El {
    let k = style::kit();
    cx.focus_ring(2.0, 2.0, k.c.border_focus);
    let (key, page) = match &state.stage {
        Stage::Welcome => ("welcome", welcome(state, k)),
        Stage::Installing => ("installing", installing(state, k)),
        Stage::Done => ("done", done(k)),
        Stage::Failed(message) => ("failed", failed(message, k)),
    };
    let body = col().w_full().h_full().fill(k.c.page).center().child(
        page.key(key)
            .w_full()
            .h_full()
            .max_w(WINDOW_SIZE.0)
            .max_h(WINDOW_SIZE.1)
            .px(28.0)
            .pt(36.0)
            .pb(20.0)
            .items_center()
            .transition(swap()),
    );
    rune_kit::root(body, Vec::new())
}

fn heading(mark: El, title: &str, body: &str, k: &Kit) -> El {
    col()
        .w_full()
        .items_center()
        .gap(6.0)
        .child(el().h(56.0).center().child(mark))
        .child(
            text(title.to_string())
                .font(PAGE_TITLE)
                .color(k.c.text_base)
                .mt(14.0),
        )
        .child(
            text(body.to_string())
                .font(BODY)
                .color(k.c.text_muted)
                .wrap()
                .align(Align::Center)
                .max_w(300.0),
        )
}

fn button(label: &str, variant: ButtonVariant) -> Button {
    Button::new(label)
        .variant(variant)
        .control_size(ControlSize::Large)
        .press_on_return(true)
}

fn close_button(k: &Kit) -> El {
    pressable(
        button("Close", ButtonVariant::Neutral)
            .on_press(|_: &mut Setup, tx: &mut Tx| tx.quit())
            .build(k),
    )
    .key("setup-close")
    .w_full()
}

fn welcome(state: &Setup, k: &Kit) -> El {
    let body = if state.running {
        "Riot 2FA is running. Setup closes it, then installs this version. Your accounts stay as they are."
    } else {
        "Installs for your Windows account only, so it doesn't need administrator rights."
    };
    col()
        .child(heading(
            style::brand_mark(52.0),
            concat!("Install Riot 2FA ", env!("CARGO_PKG_VERSION")),
            body,
            k,
        ))
        .child(el().grow(1.0))
        .child(
            Checkbox::new(state.desktop_shortcut)
                .label("Create a desktop shortcut")
                .on_toggle(|state: &mut Setup| state.desktop_shortcut = !state.desktop_shortcut)
                .build(k)
                .key("setup-desktop-shortcut"),
        )
        .child(
            pressable(
                button(
                    if state.running {
                        "Close and install"
                    } else {
                        "Install"
                    },
                    ButtonVariant::Submit,
                )
                .on_press(|state: &mut Setup| state.install())
                .build(k),
            )
            .key("setup-install")
            .w_full()
            .mt(16.0),
        )
        .child(
            text(state.folder.clone())
                .font(SMALL)
                .color(k.c.text_faint)
                .truncate_middle()
                .max_w(364.0)
                .mt(12.0),
        )
}

fn installing(state: &Setup, k: &Kit) -> El {
    col()
        .role("status")
        .child(heading(
            style::brand_mark(52.0),
            "Installing Riot 2FA",
            if state.running {
                "Closing the running copy first."
            } else {
                "This takes a few seconds."
            },
            k,
        ))
        .child(el().grow(1.0))
        .child(
            Spinner::new()
                .size(20.0)
                .color(k.c.icon_muted)
                .essential(true)
                .build(k),
        )
        .child(el().grow(1.0))
}

fn done(k: &Kit) -> El {
    let mark = el()
        .size(52.0, 52.0)
        .radius(26.0)
        .fill(k.c.success.bg)
        .center()
        .child(icon(&ic::CHECK, 26.0).color(k.c.success.icon));
    col()
        .role("status")
        .child(heading(
            mark,
            "Riot 2FA is installed",
            "You can find it in the Start menu.",
            k,
        ))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(close_button(k).grow(1.0))
                .child(
                    pressable(
                        button("Open Riot 2FA", ButtonVariant::Submit)
                            .on_press(|state: &mut Setup, tx: &mut Tx| match engine::launch() {
                                Ok(()) => tx.quit(),
                                Err(message) => state.stage = Stage::Failed(message),
                            })
                            .build(k),
                    )
                    .key("setup-open")
                    .grow(1.0),
                ),
        )
}

fn failed(message: &str, k: &Kit) -> El {
    col()
        .role("alert")
        .child(heading(
            icon(&ic::WARNING, 32.0).color(k.c.danger.icon),
            "Setup couldn't finish",
            message,
            k,
        ))
        .child(el().grow(1.0))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(close_button(k).grow(1.0))
                .child(
                    pressable(
                        button("Try again", ButtonVariant::Submit)
                            .on_press(|state: &mut Setup| state.install())
                            .build(k),
                    )
                    .key("setup-retry")
                    .grow(1.0),
                ),
        )
}

type Scene = (&'static str, fn(&mut Setup));

const SCENES: &[Scene] = &[
    ("welcome", |_| {}),
    ("running", |s| s.running = true),
    ("installing", |s| s.stage = Stage::Installing),
    ("done", |s| s.stage = Stage::Done),
    ("failed", |s| {
        s.stage = Stage::Failed(
            "Riot 2FA is still running. Quit it from the tray, then try again.".to_string(),
        );
    }),
];

#[cfg(windows)]
mod engine {
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    use rune_update::win_install::{
        read_overlay_from_path, run_if_asked_with_product, InstallLocation, ProductSpec,
    };

    use super::Setup;

    const EXE: &str = "riot2fa-rune.exe";
    const CLOSE_GRACE: Duration = Duration::from_secs(2);
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    fn product() -> ProductSpec {
        ProductSpec::new("Riot 2FA", crate::APP_ID, EXE, env!("CARGO_PKG_VERSION"))
            .with_scheme("")
            .with_publisher("aarsh21")
            .with_homepage("https://github.com/aarsh21/riot2fa-gpui")
            .with_protected_data_dirs(data_dir().into_iter().collect())
    }

    fn data_dir() -> Option<PathBuf> {
        dirs::config_dir().map(|dir| dir.join("Riot2FA-Rune"))
    }

    fn location() -> Result<InstallLocation, String> {
        InstallLocation::resolve(&product(), None)
    }

    pub fn should_open_window() -> bool {
        std::env::args_os().len() == 1
            && std::env::current_exe()
                .is_ok_and(|exe| matches!(read_overlay_from_path(&exe), Ok(Some(_))))
    }

    pub fn run_command_line() {
        run_if_asked_with_product(|| Some(product()), data_dir);
    }

    pub fn initial() -> Setup {
        match location() {
            Ok(location) => Setup::new(location.root().display().to_string(), location.running()),
            Err(_) => Setup::new(String::new(), false),
        }
    }

    pub fn install(desktop_shortcut: bool) -> Result<(), String> {
        if !location()?.close_running(CLOSE_GRACE, true) {
            return Err(
                "Riot 2FA is still running. Quit it from the tray, then try again.".to_string(),
            );
        }
        let exe = std::env::current_exe().map_err(|err| err.to_string())?;
        let mut command = Command::new(exe);
        command.args(["--install-windows", "--no-launch"]);
        if desktop_shortcut {
            command.arg("--desktop-shortcut");
        }
        let output = command
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|err| format!("Setup couldn't start the installation: {err}"))?;
        if output.status.success() {
            return Ok(());
        }
        let detail = String::from_utf8_lossy(&output.stderr);
        let detail = detail.trim().trim_start_matches("error: ");
        Err(if detail.is_empty() {
            format!("The installation stopped with {}.", output.status)
        } else {
            detail.to_string()
        })
    }

    pub fn launch() -> Result<(), String> {
        let exe = location()?.root().join(EXE);
        let mut command = Command::new(&exe);
        if let Some(home) = dirs::home_dir() {
            command.current_dir(home);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Riot 2FA is installed but couldn't be opened: {err}"))
    }
}

#[cfg(not(windows))]
mod engine {
    use super::Setup;

    pub fn should_open_window() -> bool {
        rune::is_headless() && std::env::var_os("RIOT2FA_SETUP_PREVIEW").is_some()
    }

    pub fn run_command_line() {}

    pub fn initial() -> Setup {
        Setup::new(
            r"C:\Users\you\AppData\Local\Programs\Riot 2FA".to_string(),
            false,
        )
    }

    pub fn install(_desktop_shortcut: bool) -> Result<(), String> {
        Err("Setup only runs on Windows.".to_string())
    }

    pub fn launch() -> Result<(), String> {
        Err("Setup only runs on Windows.".to_string())
    }
}
