//! App tests, one file per area; shared fixtures live in support.rs.
//! (`vault_flows` and `home_grid` are named so they don't hide the app's
//! `vault` and `home` modules.)

use super::banner::{render_banner_rgba, BANNER_HEIGHT, BANNER_WIDTH};
use super::subscriptions::browser_watch;
use super::*;
use iced::Subscription;
use sauron::vault::VaultOutcome;
use std::time::Duration;

mod support;
use support::*;

mod eyes;
mod face;
mod focus_notes;
mod home_grid;
mod logtime;
mod monitoring;
mod palette;
mod reduce_motion;
mod regressions;
mod share;
mod shell;
mod tasks_md;
mod updates;
mod vault_flows;
