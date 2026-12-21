use rune::{Color, El, Icon, Shadow, TextStyle};
use rune_kit::Kit;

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

pub const APP_TITLE: TextStyle = TextStyle::new(17.0, 620.0).lh(22.0).tracking(-0.2);
pub const APP_SUBTITLE: TextStyle = TextStyle::new(11.0, 450.0).lh(15.0).tracking(0.04);
pub const PAGE_TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0).tracking(-0.12);
pub const ROW_NAME: TextStyle = TextStyle::new(14.0, 540.0).lh(20.0).tracking(-0.06);
pub const SECTION: TextStyle = TextStyle::new(13.0, 540.0).lh(16.0).tracking(-0.04);
pub const BODY: TextStyle = TextStyle::new(12.5, 440.0).lh(19.0).tracking(-0.02);
pub const SMALL: TextStyle = TextStyle::new(11.0, 450.0).lh(16.0).tracking(0.04);
pub const OVERLINE: TextStyle = TextStyle::new(10.5, 560.0).lh(14.0).tracking(0.09);
pub const CODE: TextStyle = TextStyle::new(27.0, 560.0).mono().lh(32.0).tracking(0.9);
pub const TIMER: TextStyle = TextStyle::new(11.0, 500.0).mono().lh(16.0).tracking(0.02);
pub const SECRET_MONO: TextStyle = TextStyle::new(11.0, 450.0).mono().lh(16.0).tracking(0.5);
pub const CODE_BOX: TextStyle = TextStyle::new(12.0, 450.0).mono().lh(18.0).tracking(0.1);
pub const STEP_NUMBER: TextStyle = TextStyle::new(11.0, 600.0).lh(14.0).tracking(0.02);
pub const STEP_TITLE: TextStyle = TextStyle::new(13.5, 540.0).lh(19.0).tracking(-0.05);

pub static ANDROID: Icon = Icon {
    name: "android",
    view: 20.0,
    body: r#"<path d="M6.2 8.2H13.8V13.2C13.8 14.5 12.7 15.5 11.4 15.5H8.6C7.3 15.5 6.2 14.5 6.2 13.2V8.2Z" stroke="currentColor"/><path d="M6.2 8.2C6.2 6 8 4.3 10 4.3C12 4.3 13.8 6 13.8 8.2" stroke="currentColor"/><path d="M8.2 3.2L7.2 4.6M11.8 3.2L12.8 4.6" stroke="currentColor" stroke-linecap="round"/><circle cx="8.4" cy="9.8" r="0.8" fill="currentColor"/><circle cx="11.6" cy="9.8" r="0.8" fill="currentColor"/>"#,
};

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

pub fn divider(k: &Kit) -> El {
    rune::el().w_full().h(0.5).fill(k.c.border_base)
}

pub fn brand_mark(k: &Kit, size: f32) -> El {
    let radius = size * 0.28;
    rune::el()
        .size(size, size)
        .radius(radius)
        .fill(brand_red())
        .center()
        .box_shadow(Shadow {
            y: 4.0,
            blur: 12.0,
            color: k.alpha(brand_red(), 0.24),
            ..Shadow::default()
        })
        .child(rune::icon(&rune_theme_opencode::icons::SHIELD, size * 0.56).color(Color::WHITE))
}
