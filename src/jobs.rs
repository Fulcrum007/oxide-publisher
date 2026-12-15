//! Background job engine for v1.3 "Production Workflow".
//!
//! The UI thread owns one job at a time. Workers run on detached threads and
//! report progress/outcomes over an `mpsc` channel; `poll_jobs` on the UI thread
//! drains that channel and applies the result. This module deliberately keeps
//! the types/plans/atomic-write helpers independent of the GUI so they can be
//! unit-tested headlessly.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::ElementId;
use crate::win32_media::IdBackdrop;

// ============================================================================
// Job types (public contract — UI reads these)
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    PdfExport,
    Print,
    BackgroundRemoval,
    BatchMerge,
}

impl JobKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::PdfExport => "PDF Export",
            Self::Print => "Print",
            Self::BackgroundRemoval => "Background Removal",
            Self::BatchMerge => "Batch Export",
        }
    }
}

#[derive(Clone, Debug)]
pub struct BackgroundJobStatus {
    pub kind: JobKind,
    pub title: String,
    pub stage: String,
    pub current: usize,
    pub total: usize,
    pub cancellable: bool,
}

impl BackgroundJobStatus {
    pub fn new(kind: JobKind, title: impl Into<String>, cancellable: bool) -> Self {
        Self {
            kind,
            title: title.into(),
            stage: "Preparing...".to_string(),
            current: 0,
            total: 0,
            cancellable,
        }
    }

    /// Fraction complete in 0..=1, or `None` when the total is not known yet
    /// (the UI should show an indeterminate spinner in that case).
    pub fn fraction(&self) -> Option<f32> {
        if self.total == 0 {
            None
        } else {
            Some((self.current as f32 / self.total as f32).clamp(0.0, 1.0))
        }
    }
}

#[derive(Clone, Debug)]
pub enum JobOutcome {
    Pdf {
        path: String,
        open_after: bool,
        summary: String,
    },
    Print {
        message: String,
    },
    BackgroundRemoved {
        tab_idx: usize,
        elem_id: ElementId,
        master: bool,
        output_path: String,
        backdrop: IdBackdrop,
    },
    Batch {
        folder: String,
        files: usize,
        failures: Vec<String>,
    },
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug)]
pub enum JobEvent {
    Progress {
        stage: String,
        current: usize,
        total: usize,
    },
    Finished(JobOutcome),
}

/// Map a worker error string to an outcome, preserving cancellation as
/// `JobOutcome::Cancelled` (PDF/ONNX builders return `Err("Cancelled")`).
pub fn cancelled_or_failed(err: String) -> JobOutcome {
    if is_cancel_error(&err) {
        JobOutcome::Cancelled
    } else {
        JobOutcome::Failed(err)
    }
}

pub fn is_cancel_error(err: &str) -> bool {
    let t = err.trim();
    t.eq_ignore_ascii_case("cancelled") || t.eq_ignore_ascii_case("canceled")
}

// ============================================================================
// Reporter / cancellation helpers used by background workers
// ============================================================================

/// Cloneable progress/cancel reporter handed to a background worker. Once the
/// worker is done it calls `finish`, which consumes the reporter and sends the
/// single terminal `Finished` event.
#[derive(Clone)]
pub struct JobReporter {
    tx: Sender<JobEvent>,
    cancel: Arc<AtomicBool>,
}

impl JobReporter {
    pub fn new(tx: Sender<JobEvent>, cancel: Arc<AtomicBool>) -> Self {
        Self { tx, cancel }
    }

    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn progress(&self, stage: impl Into<String>, current: usize, total: usize) {
        let _ = self.tx.send(JobEvent::Progress {
            stage: stage.into(),
            current,
            total,
        });
    }

    pub fn finish(self, outcome: JobOutcome) {
        let _ = self.tx.send(JobEvent::Finished(outcome));
    }
}

/// Drain all currently queued events for the active job. Progress events update
/// `active`; `Finished` outcomes are returned (and settle the status stage).
/// The bool is true when the worker channel disconnected (worker exited or
/// panicked) — when no `Finished` event was received, the caller should turn
/// that into a `Failed` outcome.
pub fn drain_job_events(
    rx: &Receiver<JobEvent>,
    active: &mut Option<BackgroundJobStatus>,
) -> (Vec<JobOutcome>, bool) {
    let mut outcomes = Vec::new();
    let mut disconnected = false;
    loop {
        match rx.try_recv() {
            Ok(JobEvent::Progress {
                stage,
                current,
                total,
            }) => {
                if let Some(status) = active.as_mut() {
                    status.stage = stage;
                    status.current = current;
                    status.total = total;
                }
            }
            Ok(JobEvent::Finished(outcome)) => {
                if let Some(status) = active.as_mut() {
                    status.stage = match &outcome {
                        JobOutcome::Cancelled => "Cancelled".to_string(),
                        JobOutcome::Failed(_) => "Failed".to_string(),
                        JobOutcome::Pdf { .. } => "Finishing PDF".to_string(),
                        JobOutcome::Print { .. } => "Finishing print job".to_string(),
                        JobOutcome::BackgroundRemoved { .. } => "Finishing image".to_string(),
                        JobOutcome::Batch { .. } => "Finishing batch".to_string(),
                    };
                    status.cancellable = false;
                }
                outcomes.push(outcome);
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                disconnected = true;
                break;
            }
        }
    }
    (outcomes, disconnected)
}

// ============================================================================
// Atomic file writing (shared by workers and the UI thread)
// ============================================================================

/// Write `data` to `path` atomically: a sibling temporary file is written,
/// flushed and fsynced, then renamed over the destination. On any error the
/// temporary file is removed and the previous destination is left untouched.
pub fn atomic_write_file<P: AsRef<Path>>(path: P, data: &[u8]) -> Result<(), String> {
    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    let target = path.as_ref();
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| "invalid target file name".to_string())?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(
        ".{}.tmp-{}-{}-{}",
        file_name,
        std::process::id(),
        nonce,
        seq
    ));

    let write_result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp_path)?;
        use std::io::Write;
        f.write_all(data)?;
        f.flush()?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("could not write temporary file: {}", err));
    }
    if let Err(err) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("could not replace target file: {}", err));
    }
    Ok(())
}

// ============================================================================
// CSV data-merge batch planning
// ============================================================================

/// Format a Unix timestamp (seconds, UTC) as compact `YYYYMMDD_HHMMSS`.
pub fn format_utc_compact(secs_since_epoch: u64) -> String {
    let days = (secs_since_epoch / 86_400) as i64;
    let rem = secs_since_epoch % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{:04}{:02}{:02}_{:02}{:02}{:02}",
        year,
        month,
        day,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Current UTC timestamp in compact `YYYYMMDD_HHMMSS` form.
pub fn utc_timestamp_compact() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_utc_compact(secs)
}

fn documents_dir() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        if !profile.is_empty() {
            return PathBuf::from(profile).join("Documents");
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join("Documents");
        }
    }
    std::env::temp_dir()
}

/// Planned output folder for the CSV data-merge batch:
/// * `Some(csv)` -> `<csv parent>/_merge`
/// * `None` -> `<Documents>/oxide_merge_<UTC timestamp>`
///
/// The worker and the UI hint both use this; pass `csv_source_path` directly to
/// keep them identical.
pub fn csv_merge_output_dir(csv_source_path: Option<&str>) -> String {
    csv_merge_output_dir_at(csv_source_path, &utc_timestamp_compact())
}

/// Deterministic form of [`csv_merge_output_dir`] for tests/plans.
pub fn csv_merge_output_dir_at(csv_source_path: Option<&str>, timestamp_compact: &str) -> String {
    match csv_source_path.map(str::trim).filter(|p| !p.is_empty()) {
        Some(csv) => {
            let parent = Path::new(csv)
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            parent.join("_merge").to_string_lossy().into_owned()
        }
        None => documents_dir()
            .join(format!("oxide_merge_{}", timestamp_compact))
            .to_string_lossy()
            .into_owned(),
    }
}

/// Keep only characters that are safe on Windows/macOS/Linux filesystems and
/// avoid reserved device names. Never returns an empty string.
pub fn sanitize_file_stem(raw: &str) -> String {
    let mut out = String::new();
    let mut last_was_sep = false;
    for ch in raw.chars() {
        if out.chars().count() >= 60 {
            break;
        }
        let keep = ch.is_ascii_alphanumeric() || ch == '-' || ch == '_';
        if keep {
            out.push(ch);
            last_was_sep = ch == '_' || ch == '-';
        } else if !last_was_sep {
            out.push('_');
            last_was_sep = true;
        }
    }
    let mut stem = out
        .trim_matches(|c| c == '_' || c == '-' || c == '.')
        .to_string();
    if stem.is_empty() {
        stem = "document".to_string();
    }
    let upper = stem.to_ascii_uppercase();
    let is_reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        stem.insert(0, '_');
    }
    stem
}

fn csv_stem(csv_source_path: Option<&str>) -> String {
    match csv_source_path.map(str::trim).filter(|p| !p.is_empty()) {
        Some(csv) => Path::new(csv)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(sanitize_file_stem)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "data".to_string()),
        None => "merge".to_string(),
    }
}

/// Safe per-row PDF filename: `<sanitized csv stem>_row_0001.pdf` (1-based,
/// zero-padded to at least four digits; grows for large batches).
pub fn batch_row_filename(csv_source_path: Option<&str>, row_index: usize) -> String {
    let n = row_index.saturating_add(1);
    let width = n.to_string().len().max(4);
    format!(
        "{}_row_{:0width$}.pdf",
        csv_stem(csv_source_path),
        n,
        width = width
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CsvBatchPlan {
    pub output_dir: String,
    pub filenames: Vec<String>,
}

/// Build the output folder + per-row filenames for a batch of `row_count` rows.
pub fn plan_csv_batch(
    csv_source_path: Option<&str>,
    row_count: usize,
    timestamp_compact: &str,
) -> CsvBatchPlan {
    let output_dir = csv_merge_output_dir_at(csv_source_path, timestamp_compact);
    let filenames = (0..row_count)
        .map(|idx| batch_row_filename(csv_source_path, idx))
        .collect();
    CsvBatchPlan {
        output_dir,
        filenames,
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn temp_test_dir(tag: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "oxide_jobs_test_{}_{}_{}",
            tag,
            std::process::id(),
            nonce
        ));
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn atomic_write_replaces_target_and_leaves_no_temp_file() {
        let dir = temp_test_dir("atomic_ok");
        let target = dir.join("project.oxpub");
        std::fs::write(&target, b"old-content").unwrap();

        atomic_write_file(&target, b"new-content").expect("atomic write should succeed");

        assert_eq!(std::fs::read(&target).unwrap(), b"new-content");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(entries.len(), 1, "temporary file leaked: {:?}", entries);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_failure_preserves_target_and_cleans_temp() {
        let dir = temp_test_dir("atomic_fail");
        let target_dir = dir.join("target_dir");
        std::fs::create_dir(&target_dir).unwrap();

        let result = atomic_write_file(&target_dir, b"data");
        assert!(result.is_err());
        assert!(target_dir.is_dir());
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            entries.len(),
            1,
            "temporary file leaked after error: {:?}",
            entries
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_updates_status_and_finished_event_is_drained() {
        let (tx, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let reporter = JobReporter::new(tx, cancel.clone());
        let mut active = Some(BackgroundJobStatus::new(
            JobKind::PdfExport,
            "Export PDF",
            true,
        ));

        reporter.progress("Rendering page 1/2", 1, 2);
        reporter.progress("Rendering page 2/2", 2, 2);
        let (outcomes, disconnected) = drain_job_events(&rx, &mut active);
        assert!(outcomes.is_empty());
        assert!(!disconnected);
        let status = active.as_ref().unwrap();
        assert_eq!(status.current, 2);
        assert_eq!(status.total, 2);
        assert_eq!(status.stage, "Rendering page 2/2");
        assert_eq!(status.fraction(), Some(1.0));

        reporter.finish(JobOutcome::Cancelled);
        let (outcomes, disconnected) = drain_job_events(&rx, &mut active);
        assert!(disconnected);
        assert!(matches!(outcomes.as_slice(), [JobOutcome::Cancelled]));
        assert!(!active.as_ref().unwrap().cancellable);
        assert_eq!(active.as_ref().unwrap().stage, "Cancelled");
    }

    #[test]
    fn cancellation_flag_and_error_mapping() {
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, _rx) = channel();
        let reporter = JobReporter::new(tx, cancel.clone());
        assert!(!reporter.is_cancelled());
        cancel.store(true, Ordering::Relaxed);
        assert!(reporter.is_cancelled());
        assert!(matches!(
            cancelled_or_failed("Cancelled".to_string()),
            JobOutcome::Cancelled
        ));
        assert!(matches!(
            cancelled_or_failed("  canceled ".to_string()),
            JobOutcome::Cancelled
        ));
        assert!(matches!(
            cancelled_or_failed("PDF encode failed".to_string()),
            JobOutcome::Failed(_)
        ));
    }

    #[test]
    fn dropped_worker_without_finish_is_detected_as_disconnected() {
        let (tx, rx) = channel::<JobEvent>();
        let mut active = Some(BackgroundJobStatus::new(JobKind::BatchMerge, "Batch", true));
        tx.send(JobEvent::Progress {
            stage: "Row 1/3".to_string(),
            current: 1,
            total: 3,
        })
        .unwrap();
        drop(tx);
        let (outcomes, disconnected) = drain_job_events(&rx, &mut active);
        assert!(outcomes.is_empty());
        assert!(disconnected);
        assert_eq!(active.as_ref().unwrap().current, 1);
    }

    #[test]
    fn status_fraction_is_indeterminate_until_total_known() {
        let mut status = BackgroundJobStatus::new(JobKind::BackgroundRemoval, "Remove BG", true);
        assert_eq!(status.fraction(), None);
        status.total = 4;
        status.current = 1;
        assert_eq!(status.fraction(), Some(0.25));
        status.current = 99;
        assert_eq!(status.fraction(), Some(1.0));
    }

    #[test]
    fn utc_timestamp_formatting_matches_known_dates() {
        assert_eq!(format_utc_compact(0), "19700101_000000");
        assert_eq!(format_utc_compact(1_700_000_000), "20231114_221320");
        assert_eq!(format_utc_compact(1_704_067_200), "20240101_000000");
        let now = utc_timestamp_compact();
        assert_eq!(now.len(), 15);
        assert_eq!(&now[8..9], "_");
        assert!(now.chars().all(|c| c.is_ascii_digit() || c == '_'));
    }

    #[test]
    fn csv_batch_plan_uses_parent_merge_folder_and_safe_names() {
        let csv = std::env::temp_dir().join("labels.csv");
        let csv_str = csv.to_string_lossy().to_string();
        let plan = plan_csv_batch(Some(&csv_str), 3, "20261215_063800");
        let expected_dir = std::env::temp_dir().join("_merge");
        assert_eq!(Path::new(&plan.output_dir), expected_dir.as_path());
        assert_eq!(
            plan.filenames,
            vec![
                "labels_row_0001.pdf".to_string(),
                "labels_row_0002.pdf".to_string(),
                "labels_row_0003.pdf".to_string()
            ]
        );
    }

    #[test]
    fn csv_batch_plan_fallback_uses_documents_oxide_merge_timestamp() {
        let plan = plan_csv_batch(None, 2, "20261215_063800");
        let p = Path::new(&plan.output_dir);
        assert_eq!(
            p.file_name().and_then(|s| s.to_str()),
            Some("oxide_merge_20261215_063800")
        );
        assert_eq!(
            plan.filenames,
            vec![
                "merge_row_0001.pdf".to_string(),
                "merge_row_0002.pdf".to_string()
            ]
        );
    }

    #[test]
    fn batch_row_filename_sanitizes_reserved_and_unsafe_stems() {
        assert_eq!(
            batch_row_filename(Some("C:/data/CON.csv"), 0),
            "_CON_row_0001.pdf"
        );
        assert_eq!(
            batch_row_filename(Some("C:/data/My Labels!?.csv"), 41),
            "My_Labels_row_0042.pdf"
        );
        assert_eq!(batch_row_filename(None, 9999), "merge_row_10000.pdf");
        assert_eq!(sanitize_file_stem("  ...  "), "document");
        assert_eq!(
            sanitize_file_stem("a/b\\c:d*e?f\"g<h>i|j"),
            "a_b_c_d_e_f_g_h_i_j"
        );
        assert!(sanitize_file_stem(&"x".repeat(200)).len() <= 60);
    }
}
