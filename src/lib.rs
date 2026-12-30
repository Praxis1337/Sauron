/// The name short-lived background threads get; the long-running watchers
/// each have their own (`sauron-devices`, `sauron-shots`, …) so `top -H`
/// shows which one is busy.
pub const THREAD_NAME: &str = "worker";

pub mod audit;
pub mod browsers;
pub mod cli;
pub mod config;
pub mod desktop;
pub mod devices;
pub mod eye_comfort;
pub mod face;
pub mod focus;
pub mod foreign;
pub mod home_layout;
mod inotify;
pub mod instance;
pub mod logins;
pub mod logtime;
pub mod net_watch;
pub mod overview;
pub mod phone;
pub mod procs;
pub mod report;
pub mod screenshots;
pub mod share;
pub mod shutdown;
pub mod sidebar;
#[cfg(test)]
mod test_dir;
pub mod tools;
pub mod updates;
pub mod vault;
