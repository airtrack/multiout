# multiout

Split one stdin stream into two independently-filtered panes in a terminal TUI.

```
log stream | multiout "grep --color=always ERROR"
```

<img width="100%" src="data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 800 300'%3E%3Crect fill='%231a1a2e' width='800' height='300'/%3E%3Ctext fill='%23f1c40f' x='10' y='18' font-family='monospace' font-size='13'%3Emultiout [Running]%3C/text%3E%3Ctext fill='%23666' x='10' y='38' font-family='monospace' font-size='13'%3E Upper: raw (2,847 lines)%3C/text%3E%3Ctext fill='%232ecc71' x='10' y='56' font-family='monospace' font-size='13'%3E2024-01-15 10:23:45 INFO Server started%3C/text%3E%3Ctext fill='%23fff' x='10' y='74' font-family='monospace' font-size='13'%3E2024-01-15 10:23:46 INFO Listening on :8080%3C/text%3E%3Ctext fill='%23fff' x='10' y='92' font-family='monospace' font-size='13'%3E2024-01-15 10:23:47 DEBUG Accepting connections%3C/text%3E%3Ctext fill='%23fff' x='10' y='110' font-family='monospace' font-size='13'%3E2024-01-15 10:23:48 WARN Connection pool 80%25 full%3C/text%3E%3Ctext fill='%23e74c3c' x='10' y='128' font-family='monospace' font-size='13'%3E2024-01-15 10:23:50 ERROR Connection refused%3C/text%3E%3Ctext fill='%23fff' x='10' y='146' font-family='monospace' font-size='13'%3E2024-01-15 10:23:51 INFO Retrying in 5s%3C/text%3E%3Cline stroke='%23444' x1='0' y1='156' x2='800' y2='156'/%3E%3Ctext fill='%2300bcd4' x='10' y='174' font-family='monospace' font-size='13'%3E Lower: grep ERROR (12 lines)%3C/text%3E%3Ctext fill='%23e74c3c' x='10' y='192' font-family='monospace' font-size='13'%3E2024-01-15 10:23:50 ERROR Connection refused%3C/text%3E%3Ctext fill='%23e74c3c' x='10' y='210' font-family='monospace' font-size='13'%3E2024-01-15 10:24:01 ERROR Timeout%3C/text%3E%3Ctext fill='%23e74c3c' x='10' y='228' font-family='monospace' font-size='13'%3E2024-01-15 10:24:15 ERROR TLS handshake failed%3C/text%3E%3Ctext fill='%23666' x='10' y='278' font-family='monospace' font-size='12'%3Eq/Ctrl+C quit | Tab switch | arrow/mouse scroll | End bottom%3C/text%3E%3C/svg%3E">

## Install

```bash
cargo install --path .
```

## Usage

Pipe any command into `multiout`. The upper pane shows raw output; the lower pane shows filtered output.

```bash
# Upper: raw log stream. Lower: only errors.
log stream | multiout "grep --color=always ERROR"

# Tail a log file, highlight errors in the lower pane.
tail -f /var/log/app.log | multiout "grep --color=always -i error"

# Both panes filtered: upper shows JSON prettified, lower shows errors.
kubectl logs -f my-pod | multiout -u "jq ." -l "grep ERROR"

# Without arguments: full-screen raw output.
cat large_file.txt | multiout
```

Filter arguments are passed to `sh -c`, so pipe chains and shell syntax work:

```bash
access.log | multiout "grep 500 | awk '{print \$1,\$7}' | sort -u"
```

## Keys

| Key | Action |
|---|---|
| `q` / `Ctrl+C` / `Esc` | Quit |
| `Tab` | Switch active pane |
| `↑` / `↓` | Scroll active pane 1 line |
| `PgUp` / `PgDn` | Scroll active pane 1 page |
| `End` | Jump to bottom (follow latest) |
| Mouse scroll | Scroll pane under cursor 3 lines |

The active pane label is highlighted in cyan. Scroll position is pinned when you scroll up — new data won't shift the view. Press `End` to resume following the latest output.

## ANSI Colors

grep's `--color=always` and `log stream` coloured output are preserved. Supported codes:

- 16 standard and bright foreground colours (`30-37`, `90-97`)
- 256-colour palette (`38;5;N`)
- Truecolor (`38;2;R;G;B`)
- Bold

## How It Works

```
stdin ──→ StdinReader ──→ broadcast ──┬──→ passthrough ────→ UpperRingBuffer ──┐
                                       │                                          │
                                       └──→ sh -c "filter" ──→ LowerRingBuffer ──┤
                                                                                   │
                              TUI (ratatui) ←──────────────────────────────────────┘
```

A background thread reads stdin lines and broadcasts them. Each pane has a processor that either passes lines through directly or pipes them through a shell filter subprocess. Both processors write to independent ring buffers (10,000 lines each). The main thread runs a ratatui render loop with independent scrolling per pane.
