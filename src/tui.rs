use std::io::{self, stdout};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};
use ratatui::{Frame, Terminal};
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
    execute!(stdout, EnterAlternateScreen, crossterm::event::EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result = run_loop(&mut terminal, &mut app, stdin_done, upper_error, lower_error);

    execute!(io::stdout(), crossterm::event::DisableMouseCapture)?;
    disable_raw_mode()?;
    execute!(io::stdout(), LeaveAlternateScreen)?;

    result
}

fn run_loop(
    terminal: &mut Terminal<impl ratatui::backend::Backend>,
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
                Event::Mouse(mouse) => match mouse.kind {
                    MouseEventKind::ScrollDown => {
                        scroll_mouse_pane(app, 3, ScrollDir::Down, mouse.row);
                    }
                    MouseEventKind::ScrollUp => {
                        scroll_mouse_pane(app, 3, ScrollDir::Up, mouse.row);
                    }
                    _ => {}
                },
                Event::Resize(_, _) => {}
                _ => {}
            }
        }
    }
    Ok(())
}

fn pane_at(app: &App, row: u16) -> Pane {
    if app.mode == Mode::Split && row >= app.lower_area.y {
        Pane::Lower
    } else {
        Pane::Upper
    }
}

fn pane_viewport_height(app: &App, pane: Pane) -> usize {
    let area = if app.mode == Mode::FullScreen {
        app.upper_area
    } else {
        match pane {
            Pane::Upper => app.upper_area,
            Pane::Lower => app.lower_area,
        }
    };
    // Split mode panes have a 1-line label, subtract it for the content area.
    let label = if app.mode == Mode::Split { 1 } else { 0 };
    area.height.saturating_sub(label) as usize
}

fn scroll_mouse_pane(app: &mut App, amount: usize, dir: ScrollDir, row: u16) {
    let pane = pane_at(app, row);
    let vh = pane_viewport_height(app, pane);
    let buf = match pane {
        Pane::Upper => &app.upper_buffer,
        Pane::Lower => &app.lower_buffer,
    };
    if let Ok(mut buf) = buf.try_lock() {
        match dir {
            ScrollDir::Up => buf.scroll_up(amount, vh),
            ScrollDir::Down => buf.scroll_down(amount),
        }
    }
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
    let vh = pane_viewport_height(app, app.active_pane);
    if let Ok(mut buf) = app.active_buffer().try_lock() {
        match dir {
            ScrollDir::Up => buf.scroll_up(amount, vh),
            ScrollDir::Down => buf.scroll_down(amount),
        }
    }
}

// ---- rendering ----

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
            Constraint::Length(1), // title
            Constraint::Min(1),    // content
            Constraint::Length(1), // help
        ])
        .split(area);

    render_title(frame, app, chunks[0]);
    render_buffer_content(frame, &app.upper_buffer, chunks[1]);
    render_help(frame, app, chunks[2]);

    app.upper_area = chunks[1];
}

fn render_split(frame: &mut Frame, app: &mut App) {
    let area = frame.area();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),       // title
            Constraint::Ratio(1, 2),     // upper pane
            Constraint::Length(1),       // separator
            Constraint::Ratio(1, 2),     // lower pane
            Constraint::Length(1),       // help
        ])
        .split(area);

    app.upper_area = chunks[1];
    app.lower_area = chunks[3];

    render_title(frame, app, chunks[0]);
    render_pane(frame, app, chunks[1], Pane::Upper);
    render_separator(frame, area.width as usize, chunks[2]);
    render_pane(frame, app, chunks[3], Pane::Lower);
    render_help(frame, app, chunks[4]);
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
    let highlight = if is_active {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::DarkGray)
    };

    let label = match pane {
        Pane::Upper => &app.upper_label,
        Pane::Lower => &app.lower_label,
    };
    let (buf, error) = match pane {
        Pane::Upper => (&app.upper_buffer, &app.upper_error),
        Pane::Lower => (&app.lower_buffer, &app.lower_error),
    };

    let header_h = 1;
    let content_area = Rect {
        y: area.y + header_h,
        height: area.height.saturating_sub(header_h),
        ..area
    };

    let line_count = buf.try_lock().map(|b| b.len()).unwrap_or(0);
    let label_span = Span::styled(
        format!(" {label}  ({line_count} lines)"),
        highlight,
    );
    frame.render_widget(Paragraph::new(Line::from(label_span)), area);

    if let Some(ref err) = error {
        let text: Vec<Line> = err
            .lines()
            .map(|l| Line::from(Span::styled(l.to_string(), Style::new().red())))
            .collect();
        frame.render_widget(Paragraph::new(text), content_area);
    } else {
        render_buffer_content(frame, buf, content_area);
    }
}

fn render_separator(frame: &mut Frame, width: usize, area: Rect) {
    let line = "─".repeat(width);
    frame.render_widget(
        Paragraph::new(line).style(Style::new().fg(Color::DarkGray)),
        area,
    );
}

fn render_buffer_content(frame: &mut Frame, buffer: &Arc<Mutex<RingBuffer>>, area: Rect) {
    let lines: Vec<Line> = if let Ok(buf) = buffer.try_lock() {
        let h = area.height as usize;
        buf.visible_lines(h)
            .into_iter()
            .map(|raw| parse_ansi_line(&raw))
            .collect()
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
    spans.push(Span::raw("↑↓/PgUp/PgDn/mouse scroll | End bottom"));

    let style = Style::new().fg(Color::DarkGray);
    frame.render_widget(Paragraph::new(Line::from(spans)).style(style), area);
}

// ---- ANSI SGR parser ----

fn parse_ansi_line(raw: &str) -> Line<'static> {
    if raw.is_empty() {
        return Line::default();
    }

    let bytes = raw.as_bytes();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut pos = 0;

    while pos < bytes.len() {
        if bytes[pos] == b'\x1b' && pos + 1 < bytes.len() && bytes[pos + 1] == b'[' {
            let start = pos;
            pos += 2; // skip ESC [
            while pos < bytes.len() && !matches!(bytes[pos], b'A'..=b'Z' | b'a'..=b'z') {
                pos += 1;
            }
            if pos < bytes.len() {
                let params = &raw[start + 2..pos]; // between [ and final char
                let final_char = bytes[pos];
                pos += 1;
                if final_char == b'm' {
                    style = apply_sgr(params, style);
                }
                // Non-SGR sequences are ignored for simplicity.
            }
        } else {
            let text_start = pos;
            while pos < bytes.len() && bytes[pos] != b'\x1b' {
                pos += 1;
            }
            let text = &raw[text_start..pos];
            spans.push(Span::styled(text.to_string(), style));
        }
    }

    if spans.is_empty() {
        Line::default()
    } else {
        Line::from(spans)
    }
}

fn apply_sgr(params: &str, current: Style) -> Style {
    if params.is_empty() {
        return Style::reset();
    }

    let nums: Vec<u8> = params.split(';').filter_map(|s| s.parse().ok()).collect();
    let mut style = current;
    let mut i = 0;
    while i < nums.len() {
        match nums[i] {
            0 => style = Style::reset(),
            1 => style = style.add_modifier(Modifier::BOLD),
            22 => style = style.remove_modifier(Modifier::BOLD),
            30..=37 => style = style.fg(basic_color(nums[i] - 30)),
            38 => {
                // Extended foreground: 38;5;N (256-color) or 38;2;R;G;B (truecolor)
                if i + 2 < nums.len() && nums[i + 1] == 5 {
                    style = style.fg(color_256(nums[i + 2]));
                    i += 2;
                } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                    style = style.fg(Color::Rgb(nums[i + 2], nums[i + 3], nums[i + 4]));
                    i += 4;
                }
            }
            39 => style = style.fg(Color::Reset),
            48 => {
                // Extended background (same sub-codes as 38)
                if i + 2 < nums.len() && nums[i + 1] == 5 {
                    i += 2; // skip silently for now
                } else if i + 4 < nums.len() && nums[i + 1] == 2 {
                    i += 4;
                }
            }
            90..=97 => style = style.fg(bright_color(nums[i] - 90)),
            _ => {}
        }
        i += 1;
    }
    style
}

fn basic_color(code: u8) -> Color {
    match code {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Green,
        3 => Color::Yellow,
        4 => Color::Blue,
        5 => Color::Magenta,
        6 => Color::Cyan,
        7 => Color::White,
        _ => Color::Reset,
    }
}

fn bright_color(code: u8) -> Color {
    match code {
        0 => Color::Gray,
        1 => Color::LightRed,
        2 => Color::LightGreen,
        3 => Color::LightYellow,
        4 => Color::LightBlue,
        5 => Color::LightMagenta,
        6 => Color::LightCyan,
        7 => Color::White,
        _ => Color::Reset,
    }
}

fn color_256(code: u8) -> Color {
    match code {
        0..=7 => basic_color(code),
        8..=15 => bright_color(code - 8),
        16..=231 => {
            // 216-colour cube
            let n = code - 16;
            Color::Rgb((n / 36) * 51, ((n / 6) % 6) * 51, (n % 6) * 51)
        }
        232..=255 => {
            // 24-step grayscale
            let g = (code - 232) * 11;
            Color::Rgb(g, g, g)
        }
    }
}
