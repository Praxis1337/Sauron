//! The integration tests, built as one test program: each file used to be
//! its own, and every one linked the whole of Sauron again. Run one group
//! with a filter, e.g. `cargo test --test integration m1_vault::`.

mod m1_config_audit_cli;
mod m1_net_watch;
mod m1_vault;
