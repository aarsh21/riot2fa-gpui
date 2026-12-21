
use rune::TextEdit;

use crate::vault::{self, Account};

use super::state::{CopyFeedback, Modal, State, Tab, ToastKind};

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
        .map(|(name, seed)| Account {
            name: (*name).to_string(),
            seed: (*seed).to_string(),
        })
        .collect();
    State::with_accounts(accounts)
}

type Scene = (&'static str, fn(&mut State));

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
            "The clipboard didn't accept the secret (denied by clipboard). Try again."
                .to_string(),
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
    ("mobile", |s| {
        *s = synthetic(3);
        s.tab = Tab::Mobile;
    }),
    ("load-error", |s| {
        *s = synthetic(0);
        s.load_error = Some(
            "Could not parse /home/user/.config/Riot2FA-Rune/accounts.json: expected value at line 1 column 2"
                .to_string(),
        );
    }),
    ("many-accounts", |s| *s = synthetic(9)),
    ("update-available", |s| {
        *s = synthetic(3);
        s.update.preview("2.2.0");
    }),
];
