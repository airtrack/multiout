use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use anyhow::Context;
use tokio::sync::Mutex;
use crate::app::App;

pub fn run_tui(
    mut _app: App,
    _stdin_done: Arc<AtomicBool>,
    _upper_error: Arc<Mutex<Option<String>>>,
    _lower_error: Arc<Mutex<Option<String>>>,
) -> anyhow::Result<()> {
    println!("TUI placeholder — press Ctrl+C to exit");
    std::thread::sleep(std::time::Duration::from_secs(5));
    Ok(())
}
