use std::collections::BTreeMap;

use rune::TextEdit;

use crate::fcm::FcmStatus;
use crate::login::{LoginProgress, LoginStage};
use crate::mobile::FlowAction;
use crate::vault::{self, Account};

use super::state::{CopyFeedback, Modal, PromptPhase, State, Tab, ToastKind};

const NAMES: [&str; 9] = [
    "Demo Account",
    "Smurf Account",
    "Alt Account",
    "Practice Account",
    "Duo Queue",
    "Weekend Alt",
    "Scrim Account",
    "Backup Account",
    "Test Server",
];

const SEEDS: [&str; 9] = [
    "OJUW65BSMZQS2ZDFNVXS2MBQGA",
    "OJUW65BSMZQS2ZDFNVXS2MBQGE",
    "OJUW65BSMZQS2ZDFNVXS2MBQGI",
    "OJUW65BSMZQS2ZDFNVXS2MBQGM",
    "OJUW65BSMZQS2ZDFNVXS2MBQGQ",
    "OJUW65BSMZQS2ZDFNVXS2MBQGU",
    "OJUW65BSMZQS2ZDFNVXS2MBQGY",
    "OJUW65BSMZQS2ZDFNVXS2MBQG4",
    "OJUW65BSMZQS2ZDFNVXS2MBQHA",
];

fn synthetic(count: usize) -> State {
    let accounts = NAMES
        .iter()
        .zip(SEEDS.iter())
        .take(count)
        .map(|(name, seed)| Account::new(*name, *seed))
        .collect();
    State::with_accounts(accounts)
}

fn android_synthetic() -> State {
    let mut state = synthetic(3);
    state.fcm_status = FcmStatus::Ready;
    if let Some(first) = state.accounts.first_mut() {
        first.puuid = Some("demo-puuid-001".to_string());
        first.sso = Some(BTreeMap::from([
            ("ssid".to_string(), "demo-session".to_string()),
            ("tdid".to_string(), "demo-device".to_string()),
        ]));
        first.access_token = Some("demo-access-token".to_string());
    }
    state
}

type Scene = (&'static str, fn(&mut State));

fn push_scene(s: &mut State, phase: PromptPhase) {
    *s = android_synthetic();
    s.tab = Tab::Android;
    s.modal = Some(Modal::MfaPrompt {
        account_index: 0,
        suuid: "demo-suuid".to_string(),
        cluster: "usw2".to_string(),
        puuid: "demo-puuid-001".to_string(),
        who: "Demo Account#EUW".to_string(),
        location: "Mumbai, India".to_string(),
        geo: Some(("19.076".to_string(), "72.8777".to_string())),
        location_id: 1,
        time: "12:34:56".to_string(),
        phase,
    });
}

fn login_scene(s: &mut State, stage: LoginStage) {
    *s = android_synthetic();
    s.tab = Tab::Android;
    let progress = LoginProgress::new(Default::default());
    progress.advance(stage);
    s.show_login(progress);
}

pub const SCENES: &[Scene] = &[
    ("default", |_| {}),
    ("empty", |s| *s = synthetic(0)),
    ("accounts", |s| *s = synthetic(3)),
    ("revealed", |s| {
        *s = synthetic(3);
        s.revealed[0] = true;
    }),
    ("copy-feedback", |s| {
        *s = synthetic(3);
        s.revealed[0] = true;
        s.copy_feedback = Some(CopyFeedback {
            seed: s.accounts[0].seed.clone(),
            until_ms: s.clock.wall_ms.saturating_add(60_000),
        });
        s.show_toast(ToastKind::Success, "Copied code for Demo Account");
    }),
    ("menu", |s| {
        *s = synthetic(3);
        s.menu_open = Some(0);
    }),
    ("manual-dialog", |s| {
        *s = synthetic(3);
        s.open_manual();
        s.manual_name = TextEdit::new("Weekend Alt");
        s.manual_secret = TextEdit::new("OJUW65BSMZQS2ZDFNVXS2MBQGU");
    }),
    ("manual-error", |s| {
        *s = synthetic(3);
        s.open_manual();
        s.manual_name = TextEdit::new("Demo Account");
        s.manual_secret = TextEdit::new("OJUW65BSMZQS2ZDFNVXS2MBQGA");
        s.submit_manual();
    }),
    ("import-dialog", |s| {
        *s = synthetic(3);
        s.open_import();
    }),
    ("import-error", |s| {
        *s = synthetic(3);
        s.open_import();
        s.import_code = TextEdit::new("not-a-share-code");
        s.submit_import();
    }),
    ("secret-dialog", |s| {
        *s = synthetic(3);
        s.open_secret(0);
    }),
    ("secret-copy-error", |s| {
        *s = synthetic(3);
        s.open_secret(0);
        s.secret_copy_error = Some(
            "The clipboard didn't accept the secret (denied by clipboard). Try again.".to_string(),
        );
    }),
    ("share-dialog", |s| {
        *s = synthetic(3);
        let code = vault::export(&s.accounts[0]);
        s.modal = Some(Modal::Share { index: 0, code });
    }),
    ("share-copy-error", |s| {
        *s = synthetic(3);
        let code = vault::export(&s.accounts[0]);
        s.modal = Some(Modal::Share { index: 0, code });
        s.share_copy_error = Some(
            "The clipboard didn't accept the share code (denied by clipboard). Try again."
                .to_string(),
        );
    }),
    ("remove-dialog", |s| {
        *s = synthetic(3);
        s.ask_remove(0);
    }),
    ("remove-error", |s| {
        *s = synthetic(3);
        s.modal = Some(Modal::ConfirmRemove {
            index: 0,
            error: Some(
                "Couldn't save your accounts: Could not save /home/user/.config/Riot2FA-Rune/accounts.json: Permission denied. No changes were made."
                    .to_string(),
            ),
        });
    }),
    ("android", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
    }),
    ("android-empty", |s| {
        *s = synthetic(0);
        s.fcm_status = FcmStatus::Ready;
        s.tab = Tab::Android;
    }),
    ("android-push", |s| push_scene(s, PromptPhase::Waiting)),
    ("android-qr-pick", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        if let Some(second) = s.accounts.get_mut(1) {
            second.puuid = Some("demo-puuid-002".to_string());
            second.sso = Some(BTreeMap::from([(
                "ssid".to_string(),
                "demo-session-2".to_string(),
            )]));
        }
        s.modal = Some(Modal::QrPick {
            usable: vec![0, 1],
            suuid: "demo-suuid".to_string(),
            cluster: "usw2".to_string(),
        });
    }),
    ("android-qr-confirm", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        s.modal = Some(Modal::QrConfirm {
            account_index: 0,
            name: "Demo Account".to_string(),
            suuid: "demo-suuid".to_string(),
            cluster: "usw2".to_string(),
            token: "demo-token".to_string(),
            location: "Mumbai, India".to_string(),
            geo: Some(("19.076".to_string(), "72.8777".to_string())),
            location_id: 1,
            time: Some("12:34:56".to_string()),
            busy: false,
        });
    }),
    ("android-login-opening", |s| {
        login_scene(s, LoginStage::Opening)
    }),
    ("android-login-busy", |s| {
        login_scene(s, LoginStage::SigningIn)
    }),
    ("android-login-linking", |s| {
        login_scene(s, LoginStage::Linking)
    }),
    ("android-linked", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        s.modal = Some(Modal::Linked {
            name: "Demo Account#EUW".to_string(),
            approvals: Ok(()),
            short_session: false,
            warn: None,
        });
    }),
    ("android-linked-partial", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        s.modal = Some(Modal::Linked {
            name: "Demo Account#EUW".to_string(),
            approvals: Err("This app isn't connected to Riot's push service.".to_string()),
            short_session: true,
            warn: None,
        });
    }),
    ("android-push-answering", |s| {
        push_scene(s, PromptPhase::Answering { approve: true })
    }),
    ("android-push-failed", |s| {
        push_scene(
            s,
            PromptPhase::Failed("Riot couldn't be reached".to_string()),
        )
    }),
    ("android-push-expired", |s| {
        push_scene(s, PromptPhase::Expired)
    }),
    ("android-qr-missing", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        s.modal = Some(Modal::Error {
            title: "No QR code found".to_string(),
            message:
                "Show the sign-in QR code from the Riot client on this screen, then scan again."
                    .to_string(),
            details: None,
            show_details: false,
            action: Some(FlowAction::ScanAgain),
        });
    }),
    ("android-error", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        s.modal = Some(Modal::Error {
            title: "Sign-in failed".to_string(),
            message: "CloudSession expired".to_string(),
            details: Some(
                "Request: POST https://authenticate.riotgames.com/api/v1/session/authentication\nStatus: 401 Unauthorized\n\nResponse body:\n{\n  \"error\": \"session expired\"\n}"
                    .to_string(),
            ),
            show_details: true,
            action: Some(FlowAction::ScanAgain),
        });
    }),
    ("load-error", |s| {
        *s = synthetic(0);
        s.load_error = Some(
            "Could not parse /home/user/.config/Riot2FA-Rune/accounts.json: expected value at line 1 column 2"
                .to_string(),
        );
    }),
    ("android-guide", |s| {
        *s = android_synthetic();
        s.tab = Tab::Android;
        s.phone_guide_open = true;
    }),
    ("android-unavailable", |s| {
        *s = android_synthetic();
        s.fcm_status = FcmStatus::Unavailable(
            "This copy has no push key. Codes and QR sign-in still work.".to_string(),
        );
        s.tab = Tab::Android;
    }),
    ("many-accounts", |s| *s = synthetic(9)),
    ("awkward-names", |s| {
        *s = synthetic(5);
        for (account, name) in s.accounts.iter_mut().zip([
            "The Longest Riot Account Name Anyone Could Possibly Type Into This Field#EUWEST",
            "x",
            "🐉 Dragon",
            "疾風迅雷#JP1",
            "Mário Ñandú",
        ]) {
            account.name = name.to_string();
        }
        s.revealed[0] = true;
        s.revealed[3] = true;
    }),
    ("update-available", |s| {
        *s = synthetic(3);
        s.update.preview("9.9.0");
    }),
];
