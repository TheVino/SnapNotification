# Performance

The app exists because another flyout made volume keys wait many seconds while the processor was busy. These are the targets set before the first line of code, and what was measured.

## Results

One Windows 11 machine, real presses of the volume keys, on 2026-12-26.

The finished app, 99 presses in one test session. The log does not record which of them were made while `benchmark/stress.rs` kept every core busy:

| From the key press to | Median | 95th percentile | Worst | Target (95th percentile) |
|---|---|---|---|---|
| Volume changed | 0.9 ms | 1.1 ms | 1.2 ms | under 30 ms |
| First frame handed to Windows | 2.1 ms | 4.1 ms | 5.4 ms | under 100 ms |

An early prototype with the same thread design, 136 presses, including runs with every core busy and with a real workload:

| From the key press to | 95th percentile | Worst |
|---|---|---|
| Volume changed | 1.4 ms | 2.6 ms |
| Frame composed by Windows | 10.9 ms | 31.4 ms |

The two frame rows end at different moments, so they cannot be compared with each other.

With the settings window closed, after the app had started:

| | Measured |
|---|---|
| Processor time in 60 s | 47 ms (0.08% of one core) |
| Private memory (private working set) | 15.5 MB, aim under 20 MB |
| WebView2 processes | none |

These are single runs on a single machine, so take them as an indication.

### Version 1.1

On 2026-12-28, with the taskbar widget and the sound visualizer turned on. 103 presses, all while `benchmark/stress.rs` kept every core busy:

| From the key press to | Median | 95th percentile | Worst | Target (95th percentile) |
|---|---|---|---|---|
| Volume changed | 1.3 ms | 1.8 ms | 18.2 ms | under 30 ms |
| First frame handed to Windows | 3.5 ms | 4.1 ms | 20.6 ms | under 100 ms |

With both options on, the taskbar hidden and the settings window closed after having been used:

| | Measured |
|---|---|
| Processor time in 60 s | 47 ms (0.08% of one core), aim under 0.5% |
| Private memory (private working set) | 28.5 MB |

## What keeps it fast

- The keyboard hook runs on its own time-critical thread. For each key it only decides "ours or not", posts a message and returns.
- Volume and media are handled on a second thread. Calls to a media player never wait for its answer, so a stuck player cannot hold back a volume key.
- The flyout is a native window drawn with Direct2D on a third thread. A held key leaves it only the newest state, never a queue.
- The first drawing is the slowest one, so it is made at startup, hidden.
- WebView2 is loaded only while the settings window is open.
- Nothing is redrawn while the flyout is hidden. The progress bar is updated once per second, only while it is on screen.
- If Windows removes the hook, the next keys that arrive by another route (raw input) reveal it, and the app installs it again.

## Measuring it yourself

```
npm run build
cargo build --manifest-path src-tauri/Cargo.toml --features latency-log
cargo run --release --manifest-path src-tauri/Cargo.toml --example stress -- 90
python benchmark/summary.py src-tauri/target/debug/latency.csv
```

Quit any running copy, start `src-tauri/target/debug/snapnotification.exe`, press the volume keys while the third command runs, and let the flyout disappear before the last one: the log is written at that moment. Builds without `latency-log` contain no logging.
