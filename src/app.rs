use std::sync::Arc;

use ratatui::layout::Rect;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, broadcast};

use crate::ring_buffer::RingBuffer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    FullScreen,
    Split,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pane {
    Upper,
    Lower,
}

pub struct App {
    pub mode: Mode,
    pub stdin_done: bool,
    pub upper_buffer: Arc<Mutex<RingBuffer>>,
    pub lower_buffer: Arc<Mutex<RingBuffer>>,
    pub active_pane: Pane,
    pub upper_label: String,
    pub lower_label: String,
    pub upper_error: Option<String>,
    pub lower_error: Option<String>,
    pub upper_area: Rect,
    pub lower_area: Rect,
}

impl App {
    pub fn new(
        mode: Mode,
        upper_buffer: Arc<Mutex<RingBuffer>>,
        lower_buffer: Arc<Mutex<RingBuffer>>,
        upper_label: String,
        lower_label: String,
    ) -> Self {
        Self {
            mode,
            stdin_done: false,
            upper_buffer,
            lower_buffer,
            active_pane: Pane::Lower,
            upper_label,
            lower_label,
            upper_error: None,
            lower_error: None,
            upper_area: Rect::default(),
            lower_area: Rect::default(),
        }
    }

    pub fn active_buffer(&self) -> &Arc<Mutex<RingBuffer>> {
        if self.mode == Mode::FullScreen {
            return &self.upper_buffer;
        }
        match self.active_pane {
            Pane::Upper => &self.upper_buffer,
            Pane::Lower => &self.lower_buffer,
        }
    }
}

pub fn spawn_stdin_reader(tx: broadcast::Sender<String>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let stdin = tokio::io::stdin();
        let mut reader = BufReader::new(stdin).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            if tx.send(line).is_err() {
                break;
            }
        }
    })
}

pub fn spawn_processor(
    rx: broadcast::Receiver<String>,
    buffer: Arc<Mutex<RingBuffer>>,
    filter: Option<String>,
    error_slot: Arc<Mutex<Option<String>>>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if let Some(cmd) = filter {
            run_filter(rx, buffer, cmd, error_slot).await;
        } else {
            passthrough(rx, buffer).await;
        }
    })
}

async fn passthrough(mut rx: broadcast::Receiver<String>, buffer: Arc<Mutex<RingBuffer>>) {
    loop {
        match rx.recv().await {
            Ok(line) => {
                buffer.lock().await.push(line);
            }
            Err(broadcast::error::RecvError::Closed) => break,
            Err(broadcast::error::RecvError::Lagged(n)) => {
                buffer.lock().await.push(format!("[dropped {n} lines]"));
            }
        }
    }
}

async fn run_filter(
    mut rx: broadcast::Receiver<String>,
    buffer: Arc<Mutex<RingBuffer>>,
    filter: String,
    error_slot: Arc<Mutex<Option<String>>>,
) {
    let mut child = match Command::new("sh")
        .arg("-c")
        .arg(&filter)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            *error_slot.lock().await = Some(format!("spawn failed: {e}"));
            while rx.recv().await.is_ok() {}
            return;
        }
    };

    let mut child_stdin = child.stdin.take().expect("stdin piped");
    let child_stdout = child.stdout.take().expect("stdout piped");
    let child_stderr = child.stderr.take().expect("stderr piped");

    let feed = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(mut line) => {
                    line.push('\n');
                    if child_stdin.write_all(line.as_bytes()).await.is_err() {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Closed) => break,
                Err(broadcast::error::RecvError::Lagged(_)) => {}
            }
        }
    });

    let stdout_task = {
        let buf = buffer.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(child_stdout).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                buf.lock().await.push(line);
            }
        })
    };

    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(child_stderr).lines();
        let mut errors = Vec::new();
        while let Ok(Some(line)) = reader.next_line().await {
            errors.push(line);
        }
        errors
    });

    feed.await.ok();
    let status = child.wait().await;
    stdout_task.await.ok();
    let stderr_lines = stderr_task.await.unwrap_or_default();

    if let Ok(s) = status {
        if !s.success() || !stderr_lines.is_empty() {
            let mut msg = String::new();
            if !s.success() {
                use std::fmt::Write;
                let _ = write!(msg, "exit code: {}\n", s);
            }
            if !stderr_lines.is_empty() {
                msg.push_str(&stderr_lines.join("\n"));
                msg.push('\n');
            }
            *error_slot.lock().await = Some(msg);
        }
    }
}
