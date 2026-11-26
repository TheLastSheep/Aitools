//! Keep the wake span close callback off both persistence locks.

use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use super::{next_seq, now_micros_utc, LogRecord, RollingJsonlWriter, TelemetryError};

pub(super) const WAKE_QUEUE_CAPACITY: usize = 128;
const PANIC_FLUSH_BUDGET: Duration = Duration::from_secs(1);

pub(super) struct LogStorage {
    pub(super) writer: Mutex<RollingJsonlWriter>,
    ring: Mutex<VecDeque<LogRecord>>,
    ring_capacity: usize,
}

impl LogStorage {
    pub(super) fn new(writer: RollingJsonlWriter, ring_capacity: usize) -> Self {
        Self {
            writer: Mutex::new(writer),
            ring: Mutex::new(VecDeque::with_capacity(ring_capacity)),
            ring_capacity,
        }
    }

    pub(super) fn recent(&self, limit: usize) -> Vec<LogRecord> {
        let ring = self.ring.lock().expect("ring buffer mutex poisoned");
        ring.iter()
            .skip(ring.len().saturating_sub(limit))
            .cloned()
            .collect()
    }

    pub(super) fn append(&self, record: LogRecord) -> Result<(), TelemetryError> {
        {
            let mut ring = self
                .ring
                .lock()
                .map_err(|_| io::Error::other("log ring poisoned"))?;
            if ring.len() == self.ring_capacity {
                ring.pop_front();
            }
            ring.push_back(record.clone());
        }
        self.writer
            .lock()
            .map_err(|_| io::Error::other("log writer poisoned"))?
            .write_record(&record)
    }

    fn flush(&self) -> Result<(), TelemetryError> {
        self.writer
            .lock()
            .map_err(|_| io::Error::other("log writer poisoned"))?
            .flush()
    }
}

enum Work {
    Persist(LogRecord),
    Flush {
        fatal: Option<LogRecord>,
        reply: SyncSender<Result<(), TelemetryError>>,
    },
}

pub(super) struct WakeWriter {
    queue: SyncSender<Work>,
    dropped: Arc<AtomicU64>,
    thread_id: ThreadId,
}

impl WakeWriter {
    pub(super) fn start(storage: Arc<LogStorage>) -> io::Result<Self> {
        let (queue, commands) = mpsc::sync_channel(WAKE_QUEUE_CAPACITY);
        let dropped = Arc::new(AtomicU64::new(0));
        let worker_drops = Arc::clone(&dropped);
        let worker = thread::Builder::new()
            .name("aitools-wake-log".into())
            .spawn(move || {
                let mut pending_error = None;
                for work in commands {
                    match work {
                        Work::Persist(record) => {
                            if let Err(error) = storage.append(record) {
                                pending_error.get_or_insert(error);
                            }
                        }
                        Work::Flush { fatal, reply } => {
                            let dropped = report_drops(&storage, &worker_drops);
                            let fatal = fatal.map_or(Ok(()), |record| storage.append(record));
                            let flushed = storage.flush();
                            let result = dropped.and(fatal).and(flushed);
                            let _ = reply.send(pending_error.take().map_or(result, Err));
                        }
                    }
                }
                let _ = report_drops(&storage, &worker_drops);
            })?;
        Ok(Self {
            queue,
            dropped,
            thread_id: worker.thread().id(),
        })
    }

    pub(super) fn offer(&self, record: LogRecord) {
        if self.queue.try_send(Work::Persist(record)).is_err() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(super) fn flush(&self) -> Result<(), TelemetryError> {
        let (reply, result) = mpsc::sync_channel(1);
        let unavailable =
            || io::Error::new(io::ErrorKind::BrokenPipe, "wake log worker unavailable");
        self.queue
            .send(Work::Flush { fatal: None, reply })
            .map_err(|_| unavailable())?;
        result.recv().map_err(|_| unavailable())?
    }

    pub(super) fn flush_panic(&self, fatal: LogRecord) {
        if thread::current().id() == self.thread_id {
            return;
        }
        // A panicking thread may still hold a persistence lock until the hook returns.
        // Bound both the queue admission and reply waits; never acquire those locks here.
        let deadline = Instant::now() + PANIC_FLUSH_BUDGET;
        let (reply, done) = mpsc::sync_channel(1);
        let mut work = Work::Flush {
            fatal: Some(fatal),
            reply,
        };
        loop {
            match self.queue.try_send(work) {
                Ok(()) => break,
                Err(TrySendError::Disconnected(_)) => return,
                Err(TrySendError::Full(retry)) => work = retry,
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            thread::sleep(remaining.min(Duration::from_millis(1)));
        }
        let _ = done.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }
}

fn report_drops(storage: &LogStorage, dropped: &AtomicU64) -> Result<(), TelemetryError> {
    let count = dropped.swap(0, Ordering::Relaxed);
    if count == 0 {
        return Ok(());
    }
    let record = LogRecord {
        seq: next_seq(),
        ts: now_micros_utc(),
        level: "WARN".into(),
        trace_id: None,
        source: "aitools_telemetry::wake_writer".into(),
        plugin_id: None,
        span: None,
        duration_us: None,
        perf_anomaly: false,
        msg: "wake span records dropped before persistence".into(),
        fields: Map::from_iter([("dropped_wake_records".into(), Value::from(count))]),
    };
    storage.append(record).inspect_err(|_| {
        dropped.fetch_add(count, Ordering::Relaxed);
    })
}
