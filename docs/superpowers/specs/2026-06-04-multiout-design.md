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
┌─────────────────────────────────────────────────┐
│  multiout   [Running: <source command>]          │ ← title bar
├─────────────────────────────────────────────────┤
│  Upper: (filter or "raw")             lines: N   │ ← pane header
│                                                   │
│  2024-01-15 10:23:45 INFO  Server started        │
│  2024-01-15 10:23:46 INFO  Listening on :8080    │
│  ...                                             │
│                                                   │
├─────────────────────────────────────────────────┤ ← fixed 50/50 split (v1)
│  Lower: grep ERROR                    lines: M   │ ← pane header
│                                                   │
│  2024-01-15 10:23:50 ERROR Connection refused    │
│  2024-01-15 10:24:01 ERROR Timeout               │
│  ...                                             │
├─────────────────────────────────────────────────┤
│  Ctrl+C/q quit | ↑↓ scroll | Tab switch pane     │ ← help bar
└─────────────────────────────────────────────────┘
```

**Title bar states:**
- While stdin is open: `[Running]`
- After stdin closes: `[Completed] press q to quit`

### Interactions

| Key | Action |
|---|---|
| `Tab` | Switch active pane (highlighted border) |
| `↑` / `↓` | Scroll active pane up/down by 1 line |
| `PgUp` / `PgDn` | Scroll active pane by page |
| `End` | Jump to bottom (resume auto-follow) |
| `q` / `Ctrl+C` | Quit |

### Scroll Behavior

- `scroll_offset = 0` means following latest output (auto-scroll on new lines)
- Manual scroll sets `scroll_offset > 0`, stops auto-follow
- `End` resets offset to 0, re-enables auto-follow
- Each pane scrolls independently

### Full-Screen Mode

When neither `-u` nor `-l` is specified: single pane fills the terminal. No broadcast, no subprocess. Data flows directly from stdin reader to a single ring buffer to the renderer.

## Ring Buffer

- `VecDeque<String>` with capacity 10_000 lines
- FIFO eviction: new line at back pops front when full
- `scroll_offset: usize` — 0 = tail, N = scrolled back N lines from tail
- Thread-safe access via `Arc<RwLock<RingBuffer>>`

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
- Mouse scroll support
- Syntax highlighting
- Config file / custom themes
- Multiple upper/lower panes (only 2)
