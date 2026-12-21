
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

pub static PHONE: Icon = Icon {
    name: "device-phone",
    view: 20.0,
    body: r#"<rect x="5.5" y="2.25" width="9" height="15.5" rx="2" stroke="currentColor"/><path d="M8.75 15.25H11.25" stroke="currentColor" stroke-linecap="round"/>"#,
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
