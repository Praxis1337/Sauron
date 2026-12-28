//! Settings › Share: where received files go, encrypted or not, and what
//! nearby posts see.

use super::Groups;
use crate::{
    app::{
        view::{widgets::*, El},
        App, Msg, Switch,
    },
    icons::Icon,
    theme::{Btn, Colors},
};
use iced::{widget::row, Alignment};

impl App {
    /// Settings › Share: where files go, and what other posts see.
    pub(super) fn share_settings(&self, k: Colors) -> Groups<'_> {
        let save_dir = self.share_effective_save_dir();
        let save_sub = if self.share_uses_vault() {
            format!("{} (Vault encrypted)", save_dir.display())
        } else {
            save_dir.display().to_string()
        };
        let transfers = vec![
            setting(
                k,
                "Save received files to",
                Some(save_sub),
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::Folder),
                    "Choose…",
                    (!self.share.choosing).then_some(Msg::ShareChooseSaveDir),
                )
                .into(),
            ),
            self.toggle_row(
                k,
                "Auto-accept from paired posts",
                "Once you accept a file under your current code, accept further files and snippets from that post automatically.".into(),
                self.c.share_auto_accept,
                Switch::ShareAutoAccept,
            ),
        ];
        let privacy = vec![self.toggle_row(
            k,
            "Hide my username on cluster",
            "Broadcast only this post's hostname (for example c2r9p4) to nearby posts.".into(),
            self.c.share_hide_user,
            Switch::ShareHideUser,
        )];
        let mut groups = vec![("Transfers", transfers), ("Privacy", privacy)];
        // Keep an existing preference visible if the helper becomes unavailable.
        if self.c.share_encrypt_vault || self.share_vault_enabled() {
            groups.push(("Vault encryption", vec![self.share_vault_setting_row(k)]));
        }
        groups
    }

    /// Settings row for encrypting received Cluster Share files using Vault
    /// (`gocryptfs`).
    fn share_vault_setting_row(&self, k: Colors) -> El<'_> {
        let dir = self.share_vault_dir();
        let on = self.c.share_encrypt_vault;
        let locked = on && self.share_vault_locked();
        let sub = if on && !self.share_vault_enabled() {
            "Vault unavailable. Incoming files are blocked until Vault is available or you turn this off.".into()
        } else if !on {
            format!(
                "Save received Share files inside a gocryptfs Vault folder ({}) so they stay encrypted at rest when locked.",
                dir.display()
            )
        } else if locked {
            format!(
                "On ({}) · Vault is currently locked. Unlock Vault to save encrypted files.",
                dir.display()
            )
        } else {
            format!(
                "On ({}) · unlocked and encrypting received Share files with gocryptfs.",
                dir.display()
            )
        };
        let sw = switch(
            k,
            on,
            18,
            self.flip("share_vault_encrypt"),
            Msg::ShareToggleVaultEncrypt,
        );
        let control: El = if locked {
            row![
                btn(
                    k,
                    Btn::Push,
                    Some(Icon::LockOpen),
                    "Unlock",
                    (!self.busy).then_some(Msg::ShareUnlockVault),
                ),
                sw,
            ]
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        } else {
            sw
        };
        setting(k, "Encrypt saved Share files (Vault)", Some(sub), control)
    }
}
