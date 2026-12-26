//! Latency log for the benchmark, only in builds with the `latency-log` feature.
//! Volume keys only: no other key is ever written down.
use crate::keys::qpc;
use std::sync::Mutex;
use windows::Win32::System::Performance::QueryPerformanceFrequency;

struct Row {
    event_ms: u32,
    hook: i64,
    set: i64,
    frame: Option<i64>,
}

static ROWS: Mutex<Vec<Row>> = Mutex::new(Vec::new());

/// The volume has just changed for a key that reached the hook at `hook`.
pub fn volume_set(event_ms: u32, hook: i64) {
    ROWS.lock().unwrap().push(Row { event_ms, hook, set: qpc(), frame: None });
}

/// A frame with everything so far is on its way to the screen.
pub fn presented() {
    let now = qpc();
    ROWS.lock().unwrap().iter_mut().for_each(|r| {
        r.frame.get_or_insert(now);
    });
}

/// Called when the flyout is hidden, so writing the file delays nothing.
pub fn write() {
    use std::io::Write;
    let mut per_second = 1;
    let _ = unsafe { QueryPerformanceFrequency(&mut per_second) };
    let ms = |from: i64, to: i64| (to - from) as f64 * 1000.0 / per_second as f64;
    let path = std::env::current_exe().unwrap().with_file_name("latency.csv");
    let new = !path.exists();
    let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    if new {
        let _ = writeln!(file, "event_ms,set_ms,frame_ms");
    }
    for r in ROWS.lock().unwrap().drain(..) {
        if let Some(frame) = r.frame {
            let _ =
                writeln!(file, "{},{:.2},{:.2}", r.event_ms, ms(r.hook, r.set), ms(r.hook, frame));
        }
    }
}
