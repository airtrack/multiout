# Multiout Design Spec

Split one stdin stream into two independently-processed outputs in a split-pane TUI.

## Overview

`multiout` reads stdin line-by-line in real time, optionally routes each line through a shell-managed pipe chain for each of two output panes (upper/lower), and renders both outputs in a terminal split-pane TUI with independent scrolling.

## CLI

```
multiout [LOWER_FILTER] [OPTIONS]

OPTIONS:
  -u, --upper <FILTER>     Upper pane filter (passed to sh -c)
  -l, --lower <FILTER>     Lower pane filter (passed to sh -c)
  -h, --help               Print help
  -V, --version            Print version
```

**Parameter rules:**

| Invocation | Behavior |
|---|---|
| `cmd \| multiout` | Full-screen raw output (single pane) |
| `cmd \| multiout "grep ERROR"` | Upper: raw. Lower: grep. Positional arg = `-l` |
| `cmd \| multiout -l "grep ERROR"` | Same as above |
| `cmd \| multiout -u "jq ."` | Upper: jq. Lower: raw |
| `cmd \| multiout -u "jq ." -l "grep ERROR"` | Both panes filtered |

## Architecture

```
stdin ──→ StdinReader ──→ broadcast ──┬──→ UpperProcessor ──→ UpperRingBuffer ──┐
                                       │                                           │
                                       └──→ LowerProcessor ──→ LowerRingBuffer ──┤
                                                                                   │
                         TuiRenderer ←─────────────────────────────────────────────┘
```

### Components

| Component | Responsibility |
|---|---|
| `StdinReader` | Read stdin lines via `tokio::io::BufReader`, send into `tokio::sync::broadcast` |
| `UpperProcessor` | Receive from broadcast. If `-u` set, spawn `sh -c <filter>`, write lines to its stdin, read stdout lines into UpperRingBuffer. If no filter, passthrough. |
| `LowerProcessor` | Same as UpperProcessor but for `-l` / positional filter. Passthrough if no lower filter specified in two-pane mode. Skipped entirely in full-screen mode (no filters at all). |
| `UpperRingBuffer` | `VecDeque<String>` capped at 10_000 lines. Head-pop on overflow. Tracks `scroll_offset`. |
| `LowerRingBuffer` | Same as UpperRingBuffer. |
| `TuiRenderer` | ratatui render loop. Terminal + event handling (keyboard, mouse, resize). |

### Pipe Chain Processing

User filters run as a single shell subprocess:

```
input line → stdin of [sh -c "grep ERROR | awk '{print \$2}' | sort"] → stdout → output line
```

- Shell handles pipe connections, glob expansion, quoting internally
- The processor only manages: write to child stdin, read from child stdout, capture child stderr for error display
- User controls stderr visibility via standard shell redirects (`2>&1`)

### Error Handling

If a filter subprocess fails (non-zero exit or stderr output):
- Error message displayed in that pane
- Other pane continues unaffected
- User sees the error, quits manually, fixes the command, re-runs

## TUI Layout

```
multiout  [Running]                              ← title bar
  Upper: raw  (47 lines)                          ← dimmed label (cyan when active)
  2024-01-15 10:23:45 INFO  Server started
  2024-01-15 10:23:46 INFO  Listening on :8080
  ...
────────────────────────────────────────────────── ← horizontal separator
  Lower: grep ERROR  (12 lines)
  2024-01-15 10:23:50 ERROR Connection refused
  2024-01-15 10:24:01 ERROR Timeout
  ...
  q/Ctrl+C quit | Tab switch | ↑↓/PgUp/PgDn/mouse scroll | End bottom
```

- Split panes use a horizontal `─` separator (no box borders).
- Each pane has a 1-line label showing filter description and line count.
- The active pane label is highlighted in cyan; inactive labels are dimmed.

**Title bar states:**
- While stdin is open: `[Running]`
- After stdin closes: `[Completed] press q to quit`

### Interactions

| Input | Action |
|---|---|
| `Tab` | Switch active pane (label highlighted cyan) |
| `↑` / `↓` | Scroll active pane up/down by 1 line |
| `PgUp` / `PgDn` | Scroll active pane by page |
| `End` | Jump to bottom (resume auto-follow) |
| Mouse scroll | Scroll the pane under the cursor by 3 lines |
| `q` / `Ctrl+C` | Quit |

### Scroll Behavior

- `scroll_offset = 0` means following latest output (auto-scroll on new lines)
- Manual scroll sets `scroll_offset > 0`, stops auto-follow
- When scrolled up, new lines arriving at the bottom do not shift the view — `scroll_offset` increments to keep the same content visible
- Scroll offset is capped at `total - viewport_height` so the viewport never empties
- When buffer fits entirely in the viewport, scrolling is disabled
- `End` resets offset to 0, re-enables auto-follow
- Each pane scrolls independently

### ANSI Color Support

Output lines are parsed for ANSI SGR escape sequences and rendered with ratatui styles:
- 16 standard/bright foreground colours (`30-37`, `90-97`)
- 256-colour palette (`38;5;N`)
- Truecolor (`38;2;R;G;B`)
- Bold modifier (`1`)
- Reset (`0`)

### Full-Screen Mode

When neither `-u` nor `-l` is specified: single pane fills the terminal. No broadcast, no subprocess. Data flows directly from stdin reader to a single ring buffer to the renderer.

## Ring Buffer

- `VecDeque<String>` with capacity 10_000 lines
- FIFO eviction: new line at back pops front when full
- `scroll_offset: usize` — 0 = tail (follow latest), N = scrolled back N lines from tail
- `scroll_up(amount, viewport_height)` — increase offset, clamped so viewport never empties
- `scroll_down(amount)` — decrease offset, bottom at 0
- `scroll_to_bottom()` — reset offset to 0
- `push(line)` — add line; if scrolled up, increment offset to pin view position
- Thread-safe access via `Arc<Mutex<RingBuffer>>`

## Dependencies (Cargo.toml)

| Crate | Purpose |
|---|---|
| `ratatui` | TUI rendering |
| `tokio` | Async runtime, process spawn, broadcast channel |
| `clap` | CLI argument parsing |
| `anyhow` | Error handling |

## Non-Goals (v1)

- Resizable split ratio (fixed 50/50)
- Interactive command editing in-app
- Config file / custom themes
- Multiple upper/lower panes (only 2)
- Background colour (only foreground SGR codes are parsed; background codes like `48;5;N` are skipped)
