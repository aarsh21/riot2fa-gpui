use std::sync::OnceLock;

use rune::{Color, Curve, Easing, El, Icon, Shadow, Spring, SpringPair, TextStyle, Transition};
use rune_kit::{CheckboxColors, Kit, StateColors};

pub fn group_seed(seed: &str) -> String {
    let mut out = String::with_capacity(seed.len() + seed.len() / 4);
    for (index, ch) in seed.chars().enumerate() {
        if index > 0 && index % 4 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

pub const RIOT_ACCOUNT_URL: &str = "https://account.riotgames.com/";

pub fn brand_red() -> Color {
    Color::srgb(0xd9363e)
}

pub fn kit() -> &'static Kit {
    static KITS: [OnceLock<Kit>; 2] = [const { OnceLock::new() }; 2];
    KITS[usize::from(rune::theme::blends_srgb())].get_or_init(|| {
        let mut k = rune_theme_opencode::kit(true).clone();
        let tone = |ink: u32| {
            let ink = Color::srgb(ink);
            StateColors {
                bg: rune_kit::over(k.alpha(ink, 0.08), k.c.layer_01),
                fg: ink,
                border: rune_kit::over(k.alpha(ink, 0.18), k.c.layer_01),
                icon: ink,
            }
        };
        let (success, warning, danger, info) = (
            tone(0x6cc495),
            tone(0xe3b265),
            tone(0xf0837f),
            tone(0xa9b4c4),
        );
        k.c.success = success;
        k.c.warning = warning;
        k.c.danger = danger;
        k.c.info = info;
        k.metrics.checkbox = Some(CheckboxColors {
            fill: k.c.text_base,
            border: k.c.text_base,
            mark: k.c.page,
            unchecked_border: Some(k.c.border_strong),
            ..CheckboxColors::kit(&k)
        });
        k.motion = k
            .motion
            .hover_motion(Curve::tween(0.12, EASE_OUT), Curve::tween(0.18, EASE_OUT));
        k
    })
}

pub const EASE_OUT: Easing = Easing::cubic(0.23, 1.0, 0.32, 1.0);
const PRESS_SCALE: f32 = 0.97;

pub fn pressable(control: El) -> El {
    control
        .press_scale(PRESS_SCALE)
        .press_motion(Curve::tween(0.1, EASE_OUT), Curve::tween(0.16, EASE_OUT))
}

pub fn swap() -> Transition {
    Transition::blur_replace().springs(SpringPair::new(
        Spring::new(0.2, 0.0),
        Spring::new(0.14, 0.0),
    ))
}

pub fn from_bottom() -> Transition {
    Transition::offset(0.0, 16.0)
        .combined(Transition::scale(0.97))
        .springs(SpringPair::new(
            Spring::new(0.3, 0.0),
            Spring::new(0.18, 0.0),
        ))
}

pub const APP_TITLE: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0).tracking(-0.12);
pub const PAGE_TITLE: TextStyle = TextStyle::new(16.0, 600.0).lh(22.0).tracking(-0.2);
pub const ROW_NAME: TextStyle = TextStyle::new(13.5, 520.0).lh(20.0).tracking(-0.06);
pub const SECTION: TextStyle = TextStyle::new(13.0, 560.0).lh(18.0).tracking(-0.05);
pub const BODY: TextStyle = TextStyle::new(13.0, 420.0).lh(20.0).tracking(-0.03);
pub const SMALL: TextStyle = TextStyle::new(12.0, 430.0).lh(17.0).tracking(-0.01);
pub const CODE: TextStyle = TextStyle::new(21.0, 500.0).mono().lh(28.0).tracking(0.2);
pub const TIMER: TextStyle = TextStyle::new(12.0, 450.0).mono().lh(17.0);
pub const CODE_BOX: TextStyle = TextStyle::new(12.5, 450.0).mono().lh(20.0).tracking(0.1);
pub const STEP_NUMBER: TextStyle = TextStyle::new(12.0, 500.0).mono().lh(20.0);

pub static QR_SCAN: Icon = Icon {
    name: "qr-scan",
    view: 20.0,
    body: r#"<path d="M3 6.5V4.5C3 3.7 3.7 3 4.5 3H6.5M13.5 3H15.5C16.3 3 17 3.7 17 4.5V6.5M17 13.5V15.5C17 16.3 16.3 17 15.5 17H13.5M6.5 17H4.5C3.7 17 3 16.3 3 15.5V13.5" stroke="currentColor" stroke-linecap="round"/><rect x="6.5" y="6.5" width="7" height="7" rx="1" stroke="currentColor"/><path d="M8.5 8.5H11.5V11.5H8.5Z" fill="currentColor"/>"#,
};

pub fn inset_ring(k: &Kit) -> Shadow {
    Shadow {
        spread: 0.5,
        color: k.c.border_muted,
        inset: true,
        ..Shadow::default()
    }
}

pub fn card(k: &Kit) -> El {
    rune::col()
        .w_full()
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .box_shadow(inset_ring(k))
}

pub fn brand_mark(size: f32) -> El {
    rune::el()
        .size(size, size)
        .radius(size * 0.28)
        .fill(brand_red())
        .center()
        .child(rune::icon(&rune_theme_opencode::icons::SHIELD, size * 0.6).color(Color::WHITE))
        .a11y_hidden()
}

pub fn countdown_ring(k: &Kit, size: f32, remaining: f32, ink: Color) -> El {
    let remaining = remaining.clamp(0.0, 1.0);
    let track = k.c.layer_03;
    rune::el()
        .size(size, size)
        .radius(size * 0.5)
        .fill(track)
        .conic_gradient(
            [0.5, 0.5],
            0.0,
            [
                (0.0, ink),
                (remaining, ink),
                (remaining, track),
                (1.0, track),
            ],
        )
        .center()
        .child(
            rune::el()
                .size(size - 5.0, size - 5.0)
                .radius((size - 5.0) * 0.5)
                .fill(k.c.page),
        )
        .a11y_hidden()
}
