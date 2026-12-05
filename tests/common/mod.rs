//! Shared by the live test files.

/// The live tests need a running local test server, so they run only with `MUMBLE_LIVE=1`; any
/// other value, or none, skips them. They are also `#[ignore]`d, so `--ignored` selects them.
pub fn live() -> bool {
    let on = std::env::var("MUMBLE_LIVE").is_ok_and(|v| v == "1");
    if !on {
        eprintln!("skipped: set MUMBLE_LIVE=1 and start the matching testenv server");
    }
    on
}
