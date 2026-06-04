mod app;
mod ring_buffer;
mod tui;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use clap::Parser;
use tokio::sync::{Mutex, broadcast};

use crate::app::{App, Mode, spawn_processor, spawn_stdin_reader};
use crate::ring_buffer::RingBuffer;

#[derive(Parser, Debug)]
#[command(
    name = "multiout",
    version,
    about = "Split stdin into two TUI panes with optional filters"
)]
struct Cli {
    /// Lower pane filter (shell pipe chain via sh -c)
    #[arg()]
    lower_positional: Option<String>,

    /// Upper pane filter (shell pipe chain via sh -c)
    #[arg(short = 'u', long = "upper")]
    upper_filter: Option<String>,

    /// Lower pane filter (shell pipe chain via sh -c)
    #[arg(short = 'l', long = "lower")]
    lower_filter: Option<String>,
}

impl Cli {
    fn upper(&self) -> Option<&str> {
        self.upper_filter.as_deref()
    }

    fn lower(&self) -> Option<&str> {
        self.lower_filter
            .as_deref()
            .or(self.lower_positional.as_deref())
    }

    fn is_fullscreen(&self) -> bool {
        self.upper().is_none() && self.lower().is_none()
    }
}

fn make_label(name: &str, filter: Option<&str>) -> String {
    match filter {
        Some(f) => format!("{name}: {f}"),
        None => format!("{name}: raw"),
    }
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let mode = if cli.is_fullscreen() {
        Mode::FullScreen
    } else {
        Mode::Split
    };

    let upper_buffer = Arc::new(Mutex::new(RingBuffer::default()));
    let lower_buffer = Arc::new(Mutex::new(RingBuffer::default()));

    let upper_label = make_label("Upper", cli.upper());
    let lower_label = make_label("Lower", cli.lower());

    let upper_error = Arc::new(Mutex::new(None::<String>));
    let lower_error = Arc::new(Mutex::new(None::<String>));

    let stdin_done = Arc::new(AtomicBool::new(false));

    let stdin_done_bg = stdin_done.clone();
    let upper_buf_bg = upper_buffer.clone();
    let lower_buf_bg = lower_buffer.clone();
    let upper_err_bg = upper_error.clone();
    let lower_err_bg = lower_error.clone();
    let mode_bg = mode;
    let upper_filt = cli.upper().map(String::from);
    let lower_filt = cli.lower().map(String::from);

    let _bg = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");

        rt.block_on(async move {
            let (tx, _) = broadcast::channel::<String>(256);

            if mode_bg == Mode::Split {
                spawn_processor(
                    tx.subscribe(),
                    upper_buf_bg.clone(),
                    upper_filt,
                    upper_err_bg.clone(),
                );
                spawn_processor(
                    tx.subscribe(),
                    lower_buf_bg.clone(),
                    lower_filt,
                    lower_err_bg.clone(),
                );
            } else {
                spawn_processor(
                    tx.subscribe(),
                    upper_buf_bg.clone(),
                    None,
                    upper_err_bg.clone(),
                );
            }

            spawn_stdin_reader(tx).await.ok();
            // Give filter subprocesses time to flush remaining output after stdin closes.
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            stdin_done_bg.store(true, Ordering::SeqCst);
        });
    });

    let app = App::new(mode, upper_buffer, lower_buffer, upper_label, lower_label);
    tui::run_tui(app, stdin_done, upper_error, lower_error)?;

    Ok(())
}
