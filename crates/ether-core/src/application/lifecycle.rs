use super::redaction;
use crate::domain::{
    format_iso8601_utc, EtherError, LifecycleEvent, LifecycleEventKind, SandboxId,
};
use crate::ports::{Clock, EventSink};

pub(crate) fn emit(
    events: &mut dyn EventSink,
    id: &SandboxId,
    kind: LifecycleEventKind,
    timestamp_ms: u64,
    duration_ms: Option<u64>,
    detail: Option<String>,
) -> Result<(), EtherError> {
    let mut event = LifecycleEvent::new(id.clone(), kind, format_iso8601_utc(timestamp_ms));
    if let Some(duration_ms) = duration_ms {
        event = event.with_duration_ms(duration_ms);
    }
    if let Some(detail) = detail {
        event = event.with_detail(detail);
    }
    events.emit(&event)
}

pub(crate) fn emit_redacted(
    events: &mut dyn EventSink,
    id: &SandboxId,
    kind: LifecycleEventKind,
    timestamp_ms: u64,
    duration_ms: Option<u64>,
    detail: Option<String>,
    secrets: &[&str],
) -> Result<(), EtherError> {
    emit(
        events,
        id,
        kind,
        timestamp_ms,
        duration_ms,
        detail.map(|detail| redaction::redact_detail(&detail, secrets)),
    )
}

pub(crate) fn emit_error_redacted(
    events: &mut dyn EventSink,
    clock: &dyn Clock,
    id: &SandboxId,
    start_ms: u64,
    error: &EtherError,
    secrets: &[&str],
) -> Result<(), EtherError> {
    let now_ms = clock.now_unix_millis();
    emit(
        events,
        id,
        LifecycleEventKind::SandboxError,
        now_ms,
        Some(now_ms.saturating_sub(start_ms)),
        Some(redaction::redact_text(&error.to_string(), secrets)),
    )
}
