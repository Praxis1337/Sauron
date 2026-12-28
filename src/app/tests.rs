//! App tests, one file per area. Shared fixtures live in support.rs, and
//! what lays out and draws the window without a screen in headless.rs.
//! (`vault_flows` and `home_grid` are named so they don't hide the app's
//! `vault` and `home` modules.)

use super::banner::{render_banner_rgba, BANNER_HEIGHT, BANNER_WIDTH};
use super::subscriptions::browser_watch;
use super::*;
use iced::Subscription;
use sauron::vault::VaultOutcome;
use std::time::Duration;

mod headless;
mod support;
use headless::*;
use support::*;

mod eyes;
mod face;
mod focus_naming;
mod focus_notes;
mod focus_saving;
mod home_grid;
mod logtime;
mod monitoring;
mod palette;
mod reduce_motion;
mod settings;
mod share;
mod shell;
mod stopping;
mod tasks_md;
mod tours;
mod updates;
mod vault_flows;
mod vault_notices;
