//! `--progress`: how far a live sequence is, rendered on stderr (never on stdout, so neither the image nor `--json`
//! is touched).
//!
//! * A terminal gets one updating line (`\r`, cleared at the end): phase, done/total with the unit, percent and the
//!   elapsed time.
//! * Anything else (a pipe, a file, CI) gets one plain line per phase change and one per 10 % step, so a log stays
//!   short.
//!
//! The renderer holds no clock and no stream: the caller passes the elapsed time and the writer, which keeps it
//! testable in both modes.

use std::io::Write;
use std::time::Duration;

use jayt_core::protocol::session::Progress;

/// Clear from the cursor to the end of the line (ANSI).
const CLEAR_LINE: &str = "\r\x1b[K";

pub struct ProgressLine {
    terminal: bool,
    /// The run being shown: phase and total (a phase can run more than once with another total).
    key: Option<(&'static str, usize)>,
    /// The last 10 % step printed in plain mode (10 = complete).
    decile: Option<usize>,
    drawn: bool,
}

fn percent(p: &Progress) -> usize {
    (p.done * 100).checked_div(p.total).unwrap_or(100)
}

/// `1m05s` or `7.3s`.
fn elapsed_text(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s >= 60.0 {
        format!("{}m{:02}s", d.as_secs() / 60, d.as_secs() % 60)
    } else {
        format!("{s:.1}s")
    }
}

impl ProgressLine {
    pub fn new(terminal: bool) -> ProgressLine {
        ProgressLine {
            terminal,
            key: None,
            decile: None,
            drawn: false,
        }
    }

    /// Show one report. `elapsed` is the time since the sequence started.
    pub fn update(&mut self, out: &mut dyn Write, p: &Progress, elapsed: Duration) {
        let pct = percent(p);
        let line = format!("{}: {}/{} {} ({pct}%)", p.phase, p.done, p.total, p.unit);
        if self.terminal {
            let _ = write!(out, "{CLEAR_LINE}{line}  {}", elapsed_text(elapsed));
            let _ = out.flush();
            self.drawn = true;
            return;
        }
        let key = (p.phase, p.total);
        let new_run = self.key != Some(key);
        let decile = pct / 10;
        if new_run || self.decile.is_none_or(|d| decile > d) {
            let _ = writeln!(out, "{line}");
            self.decile = Some(decile);
        }
        self.key = Some(key);
    }

    /// The sequence ended: a terminal line is cleared, so the messages that follow start on a clean line.
    pub fn finish(&mut self, out: &mut dyn Write) {
        if self.terminal && self.drawn {
            let _ = write!(out, "{CLEAR_LINE}");
            let _ = out.flush();
            self.drawn = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(phase: &'static str, done: usize, total: usize) -> Progress {
        Progress {
            phase,
            unit: "blocks",
            done,
            total,
        }
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn a_terminal_gets_one_updating_line_that_is_cleared_at_the_end() {
        let mut line = ProgressLine::new(true);
        let mut out = Vec::new();
        line.update(&mut out, &p("read", 1, 4), secs(2));
        line.update(&mut out, &p("read", 2, 4), secs(75));
        let text = String::from_utf8(out.clone()).unwrap();
        assert_eq!(text.matches('\r').count(), 2);
        assert!(!text.contains('\n'));
        assert!(text.contains("read: 1/4 blocks (25%)  2.0s"), "{text:?}");
        assert!(text.ends_with("read: 2/4 blocks (50%)  1m15s"), "{text:?}");
        line.finish(&mut out);
        assert!(String::from_utf8(out.clone())
            .unwrap()
            .ends_with(CLEAR_LINE));
        // a second finish writes nothing more
        let len = out.len();
        line.finish(&mut out);
        assert_eq!(out.len(), len);
    }

    #[test]
    fn a_terminal_that_never_drew_writes_nothing_at_the_end() {
        let mut out = Vec::new();
        ProgressLine::new(true).finish(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_plain_stream_gets_a_line_per_phase_and_per_ten_percent() {
        let mut line = ProgressLine::new(false);
        let mut out = Vec::new();
        for done in 1..=126 {
            line.update(&mut out, &p("read", done, 126), secs(1));
        }
        line.update(&mut out, &p("settings", 1, 2), secs(2));
        line.update(&mut out, &p("settings", 2, 2), secs(2));
        // the same phase again with another total starts a new run
        line.update(&mut out, &p("settings", 1, 22), secs(3));
        let text = String::from_utf8(out.clone()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(!text.contains('\r') && !text.contains('\x1b'));
        assert_eq!(lines[0], "read: 1/126 blocks (0%)");
        // 0 %, then 10 % .. 100 % of the read
        assert_eq!(lines.iter().filter(|l| l.starts_with("read:")).count(), 11);
        assert_eq!(lines[10], "read: 126/126 blocks (100%)");
        assert_eq!(lines[11], "settings: 1/2 blocks (50%)");
        assert_eq!(lines[12], "settings: 2/2 blocks (100%)");
        assert_eq!(lines[13], "settings: 1/22 blocks (4%)");
        // finish() writes nothing in plain mode
        let len = out.len();
        line.finish(&mut out);
        assert_eq!(out.len(), len);
    }

    #[test]
    fn an_empty_total_counts_as_complete() {
        let mut out = Vec::new();
        ProgressLine::new(false).update(&mut out, &p("write", 0, 0), secs(0));
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "write: 0/0 blocks (100%)\n"
        );
    }
}
