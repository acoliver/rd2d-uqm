//! Opt-in wall-clock spans on the game thread, aligned to automation elapsed time.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::OnceLock;
use std::time::Duration;

static TRACE_ORIGIN: OnceLock<Duration> = OnceLock::new();
const PRESENT_LIMIT: usize = 65_536;
pub(crate) const SLOW: Duration = Duration::from_millis(100);

thread_local! {
    static PRESENT_SOURCES: RefCell<Option<PresentationSources>> = const { RefCell::new(None) };
}

struct PresentationSources {
    origin: Duration,
    limit: usize,
    rows: Vec<PresentationRow>,
    overflow: bool,
}

struct PresentationRow {
    count: u64,
    source: &'static str,
    boundary_us: u64,
    tail: Option<[u64; 5]>,
}

pub(crate) enum TailCheckpoint {
    CaptureDone,
    DisplayDone,
    DisplayRestored,
    ObserverDone,
}

/// Reserve the row at the callback so nested presentations cannot reorder it.
pub(crate) struct PresentationTail {
    index: usize,
    origin: Duration,
    stamps: [u64; 5],
    next: usize,
}

impl PresentationTail {
    pub(crate) fn mark(&mut self, checkpoint: TailCheckpoint) {
        assert_eq!(self.next, checkpoint as usize);
        self.stamps[self.next] = elapsed_us(self.origin);
        self.next += 1;
    }

    pub(crate) fn finish(mut self) {
        assert_eq!(self.next, self.stamps.len() - 1);
        self.stamps[self.next] = elapsed_us(self.origin);
        let recorded = PRESENT_SOURCES.with_borrow_mut(|slot| {
            let Some(slot) = slot.as_mut() else {
                return false;
            };
            let Some(row) = slot.rows.get_mut(self.index) else {
                return false;
            };
            row.tail = Some(self.stamps);
            true
        });
        assert!(recorded, "active presentation report");
    }
}

fn elapsed_us(origin: Duration) -> u64 {
    u64::try_from(crate::host::elapsed().saturating_sub(origin).as_micros())
        .unwrap_or_else(|_| panic!("trace duration fits in u64 microseconds"))
}

impl PresentationSources {
    fn new(origin: Duration, limit: usize) -> Self {
        Self {
            origin,
            limit,
            rows: Vec::with_capacity(limit),
            overflow: false,
        }
    }

    fn begin(&mut self, count: u64, source: &'static str) -> Option<PresentationTail> {
        if self.rows.len() == self.limit {
            self.overflow = true;
            return None;
        }
        let index = self.rows.len();
        self.rows.push(PresentationRow {
            count,
            source,
            boundary_us: elapsed_us(self.origin),
            tail: None,
        });
        Some(PresentationTail {
            index,
            origin: self.origin,
            stamps: [0; 5],
            next: 0,
        })
    }

    fn report(self) -> Result<String, &'static str> {
        if self.overflow {
            return Err("presentation source buffer exhausted");
        }
        let mut report = String::from("UQM_PRESENT_SOURCE: trace_origin_us=0\n");
        for PresentationRow {
            count,
            source,
            boundary_us,
            tail,
        } in self.rows
        {
            let Some([capture, display, restore, observer, swap]) = tail else {
                return Err("presentation source tail not complete");
            };
            writeln!(
                report,
                "UQM_PRESENT_SOURCE: attempt={count} source={source} boundary_us={boundary_us} \
                 capture_done_us={capture} display_done_us={display} display_restored_us={restore} \
                 observer_done_us={observer} swap_done_us={swap}"
            )
            .unwrap_or_else(|_| panic!("formatting into a String"));
        }
        Ok(report)
    }
}

pub(crate) fn begin_presentation_source(
    count: u64,
    source: &'static str,
) -> Option<PresentationTail> {
    PRESENT_SOURCES.with_borrow_mut(|sources| sources.as_mut()?.begin(count, source))
}

/// Take the completed report on the game thread after all callbacks stop.
pub fn take_presentation_source_report() -> Result<Option<String>, &'static str> {
    PRESENT_SOURCES
        .with_borrow_mut(|sources| sources.take().map(PresentationSources::report).transpose())
}

pub(crate) fn origin() -> Option<Duration> {
    TRACE_ORIGIN.get().copied()
}

/// Arm the probe from the automation run's clock origin. Ordinary play and
/// automation without this exact opt-in take no diagnostic clock samples.
pub fn start_trace(origin: Duration, present_source: bool) {
    if TRACE_ORIGIN.set(origin).is_ok() {
        eprintln!("UQM_LOOP_TIMING: trace_origin_us=0 threshold_us=100000");
        if present_source {
            PRESENT_SOURCES.with_borrow_mut(|slot| {
                *slot = Some(PresentationSources::new(origin, PRESENT_LIMIT));
            });
        }
    }
}

pub fn measure<T>(stage: &'static str, work: impl FnOnce() -> T) -> T {
    let Some(origin) = TRACE_ORIGIN.get() else {
        return work();
    };
    let start = crate::host::elapsed();
    let result = work();
    let duration = crate::host::elapsed().saturating_sub(start);
    if duration >= SLOW {
        eprintln!(
            "UQM_LOOP_TIMING: stage={stage} start_us={} duration_us={}",
            start.saturating_sub(*origin).as_micros(),
            duration.as_micros()
        );
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finish_tail(mut tail: PresentationTail) {
        for checkpoint in [
            TailCheckpoint::CaptureDone,
            TailCheckpoint::DisplayDone,
            TailCheckpoint::DisplayRestored,
            TailCheckpoint::ObserverDone,
        ] {
            tail.mark(checkpoint);
        }
        tail.finish();
    }

    #[test]
    fn presentation_source_report_keeps_callback_order_and_is_taken_once() {
        assert_eq!(take_presentation_source_report(), Ok(None));
        PRESENT_SOURCES.with_borrow_mut(|slot| {
            *slot = Some(PresentationSources::new(crate::host::elapsed(), 2));
        });
        let first = begin_presentation_source(10, "pacing_flush").unwrap();
        let second = begin_presentation_source(11, "input_loop_complete").unwrap();
        finish_tail(second);
        finish_tail(first);
        let report = take_presentation_source_report().unwrap().unwrap();
        let lines: Vec<_> = report.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "UQM_PRESENT_SOURCE: trace_origin_us=0");
        assert!(
            lines[1].starts_with("UQM_PRESENT_SOURCE: attempt=10 source=pacing_flush boundary_us=")
        );
        assert!(lines[2]
            .starts_with("UQM_PRESENT_SOURCE: attempt=11 source=input_loop_complete boundary_us="));
        for line in &lines[1..] {
            let stamps: Vec<u64> = line
                .split_whitespace()
                .skip(3)
                .map(|field| field.split_once('=').unwrap().1.parse().unwrap())
                .collect();
            assert_eq!(stamps.len(), 6);
            assert!(stamps.is_sorted());
        }
        assert_eq!(take_presentation_source_report(), Ok(None));
    }

    #[test]
    fn presentation_source_report_refuses_to_publish_an_overflowed_buffer() {
        let mut sources = PresentationSources::new(crate::host::elapsed(), 1);
        assert!(sources.begin(10, "pacing_flush").is_some());
        assert!(sources.begin(11, "input_loop_complete").is_none());
        assert_eq!(sources.rows.len(), 1);
        assert_eq!(
            sources.report(),
            Err("presentation source buffer exhausted")
        );
    }

    #[test]
    fn presentation_source_report_refuses_an_unfinished_tail() {
        let mut sources = PresentationSources::new(crate::host::elapsed(), 1);
        assert!(sources.begin(10, "pacing_flush").is_some());
        assert_eq!(
            sources.report(),
            Err("presentation source tail not complete")
        );
    }
}
