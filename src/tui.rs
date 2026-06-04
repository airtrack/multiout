use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
    Frame,
};
use tokio::sync::Mutex;

use crate::app::{App, Mode, Pane};
use crate::ring_buffer::RingBuffer;

pub fn run_tui(
    mut app: App,
    stdin_done: Arc<AtomicBool>,
    upper_error: Arc<Mutex<Option<String>>>,
    lower_error: Arc<Mutex<Option<String>>>,
) -> anyhow::Result<()> {
    let mut terminal = ratatui::init();
    let result = run_loop(&mut terminal, &mut app, stdin_done, upper_error, lower_error);
    ratatui::restore();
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
        // Sync shared state from background async tasks
        app.stdin_done = stdin_done.load(Ordering::SeqCst);
        if let Ok(err) = upper_error.try_lock() {
            app.upper_error = err.clone();
        }
        if let Ok(err) = lower_error.try_lock() {
            app.lower_error = err.clone();
        }

        terminal.draw(|f| render(f, app))?;

        let event = if app.stdin_done {
            // Blocking read — wait for quit key after completion
            Some(crossterm::event::read()?)
        } else {
            // Poll — keep rendering frames while stdin is active
            if crossterm::event::poll(std::time::Duration::from_millis(50))? {
                Some(crossterm::event::read()?)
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
        KeyCode::Up => scroll_active(app, 1, true),
        KeyCode::Down => scroll_active(app, 1, false),
        KeyCode::PageUp => scroll_active(app, 10, true),
        KeyCode::PageDown => scroll_active(app, 10, false),
        KeyCode::End => {
            if let Ok(mut buf) = app.active_buffer().try_lock() {
                buf.scroll_to_bottom();
            }
        }
        _ => {}
    }
}

fn scroll_active(app: &mut App, amount: usize, up: bool) {
    if let Ok(mut buf) = app.active_buffer().try_lock() {
        if up {
            buf.scroll_up(amount);
        } else {
            buf.scroll_down(amount);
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

    render_buffer_content(frame, &app.upper_buffer, &app.upper_error, inner);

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
        render_buffer_content(frame, buf, &None::<String>, inner);
    }
}

fn render_buffer_content(
    frame: &mut Frame,
    buffer: &Arc<Mutex<RingBuffer>>,
    _error: &Option<String>,
    area: Rect,
) {
    let lines: Vec<Line> = if let Ok(buf) = buffer.try_lock() {
        let h = area.height as usize;
        buf.visible_lines(h).into_iter().map(Line::from).collect()
    } else {
        vec![Line::from("...")]
    };

    frame.render_widget(Paragraph::new(lines), area);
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
