use std::io::{self, stdout};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Wrap},
    Frame, Terminal,
};
use anyhow::Context as _;
use tokio::sync::Mutex;

use crate::app::{App, Mode, Pane};
use crate::ring_buffer::RingBuffer;

enum ScrollDir {
    Up,
    Down,
}

fn check_tty() -> anyhow::Result<()> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .map(|_| ())
        .map_err(|e| {
            anyhow::anyhow!(
                "cannot access terminal (/dev/tty): {e}\n\
                 multiout requires a real terminal for TUI output. \
                 Make sure you are running from an interactive terminal session."
            )
        })
}

pub fn run_tui(
    mut app: App,
    stdin_done: Arc<AtomicBool>,
    upper_error: Arc<Mutex<Option<String>>>,
    lower_error: Arc<Mutex<Option<String>>>,
) -> anyhow::Result<()> {
    check_tty()?;
    enable_raw_mode()?;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = run_loop(&mut terminal, &mut app, stdin_done, upper_error, lower_error);

    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen)?;

    result
}

fn run_loop(
    terminal: &mut ratatui::Terminal<impl ratatui::backend::Backend>,
    app: &mut App,
    stdin_done: Arc<AtomicBool>,
    upper_error: Arc<Mutex<Option<String>>>,
    lower_error: Arc<Mutex<Option<String>>>,
) -> anyhow::Result<()> {
    loop {
        app.stdin_done = stdin_done.load(Ordering::SeqCst);
        if let Ok(err) = upper_error.try_lock() {
            app.upper_error = err.clone();
        }
        if let Ok(err) = lower_error.try_lock() {
            app.lower_error = err.clone();
        }

        terminal.draw(|f| render(f, app))?;

        let event = if app.stdin_done {
            Some(
                crossterm::event::read()
                    .context("failed to read terminal input — is /dev/tty accessible?")?,
            )
        } else {
            if crossterm::event::poll(Duration::from_millis(50))
                .context("failed to poll terminal events — is /dev/tty accessible?")?
            {
                Some(
                    crossterm::event::read()
                        .context("failed to read terminal input — is /dev/tty accessible?")?,
                )
            } else {
                None
            }
        };

        if let Some(event) = event {
            match event {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    match key.code {
                        KeyCode::Char('q') | KeyCode::Esc => break,
                        KeyCode::Char('c')
                            if key.modifiers.contains(KeyModifiers::CONTROL) =>
                        {
                            break
                        }
                        KeyCode::Tab
                        | KeyCode::Up
                        | KeyCode::Down
                        | KeyCode::PageUp
                        | KeyCode::PageDown
                        | KeyCode::End => handle_key(app, key.code),
                        _ => {}
                    }
                }
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
    Ok(())
}

fn handle_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Tab => {
            if app.mode == Mode::Split {
                app.active_pane = match app.active_pane {
                    Pane::Upper => Pane::Lower,
                    Pane::Lower => Pane::Upper,
                };
            }
        }
        KeyCode::Up => scroll_active(app, 1, ScrollDir::Up),
        KeyCode::Down => scroll_active(app, 1, ScrollDir::Down),
        KeyCode::PageUp => scroll_active(app, 10, ScrollDir::Up),
        KeyCode::PageDown => scroll_active(app, 10, ScrollDir::Down),
        KeyCode::End => {
            if let Ok(mut buf) = app.active_buffer().try_lock() {
                buf.scroll_to_bottom();
            }
        }
        _ => {}
    }
}

fn scroll_active(app: &mut App, amount: usize, dir: ScrollDir) {
    if let Ok(mut buf) = app.active_buffer().try_lock() {
        match dir {
            ScrollDir::Up => buf.scroll_up(amount),
            ScrollDir::Down => buf.scroll_down(amount),
        }
    }
}

fn render(frame: &mut Frame, app: &mut App) {
    match app.mode {
        Mode::FullScreen => render_fullscreen(frame, app),
        Mode::Split => render_split(frame, app),
    }
}

fn render_fullscreen(frame: &mut Frame, app: &mut App) {
    let area = frame.area();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area);

    render_title(frame, app, chunks[0]);

    let block = Block::default().borders(Borders::ALL).title(" stdout ");
    let inner = block.inner(chunks[1]);
    frame.render_widget(block, chunks[1]);

    render_buffer_content(frame, &app.upper_buffer, inner);

    render_help(frame, app, chunks[2]);
}

fn render_split(frame: &mut Frame, app: &mut App) {
    let area = frame.area();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Ratio(1, 2),
            Constraint::Ratio(1, 2),
            Constraint::Length(1),
        ])
        .split(area);

    render_title(frame, app, chunks[0]);
    render_pane(frame, app, chunks[1], Pane::Upper);
    render_pane(frame, app, chunks[2], Pane::Lower);
    render_help(frame, app, chunks[3]);
}

fn render_title(frame: &mut Frame, app: &App, area: Rect) {
    let status = if app.stdin_done {
        Span::styled("[Completed] press q to quit", Style::new().green())
    } else {
        Span::styled("[Running]", Style::new().yellow())
    };
    let title = Line::from(vec![Span::raw("multiout  "), status]);
    frame.render_widget(Paragraph::new(title), area);
}

fn render_pane(frame: &mut Frame, app: &mut App, area: Rect, pane: Pane) {
    let is_active = app.mode == Mode::Split && app.active_pane == pane;

    let border_color = if is_active { Color::Cyan } else { Color::Gray };

    let label = match pane {
        Pane::Upper => &app.upper_label,
        Pane::Lower => &app.lower_label,
    };

    let (buf, error) = match pane {
        Pane::Upper => (&app.upper_buffer, &app.upper_error),
        Pane::Lower => (&app.lower_buffer, &app.lower_error),
    };

    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(" {label} "))
        .border_style(Style::new().fg(border_color));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if let Some(ref err) = error {
        let text: Vec<Line> = err
            .lines()
            .map(|l| Line::from(Span::styled(l.to_string(), Style::new().red())))
            .collect();
        frame.render_widget(Paragraph::new(text), inner);
    } else {
        render_buffer_content(frame, buf, inner);
    }
}

fn render_buffer_content(frame: &mut Frame, buffer: &Arc<Mutex<RingBuffer>>, area: Rect) {
    let lines: Vec<Line> = if let Ok(buf) = buffer.try_lock() {
        let h = area.height as usize;
        buf.visible_lines(h).into_iter().map(Line::from).collect()
    } else {
        vec![Line::from("...")]
    };

    let para = Paragraph::new(lines).wrap(Wrap { trim: false });
    frame.render_widget(para, area);
}

fn render_help(frame: &mut Frame, app: &App, area: Rect) {
    let mut spans = vec![Span::raw(" q/Ctrl+C quit ")];
    if app.mode == Mode::Split {
        spans.push(Span::raw("| "));
        spans.push(Span::raw("Tab switch "));
    }
    spans.push(Span::raw("| "));
    spans.push(Span::raw("\u{2191}\u{2193}/PgUp/PgDn scroll | End bottom"));

    let style = Style::new().fg(Color::DarkGray);
    frame.render_widget(Paragraph::new(Line::from(spans)).style(style), area);
}
