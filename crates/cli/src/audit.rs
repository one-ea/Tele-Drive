//! Periodic joint backup coverage and second-administrator audit workflows.

use std::{
    error::Error,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};
use tele_drive_core::{BackupAuditScheduleInput, Engine, backup::audit_alerts};

use crate::{i18n::Locale, telegram};

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn localized_text(error: &(dyn Error + 'static), locale: Locale) -> String {
    let report = locale.error_json(error);
    let text = report["error"].as_str().unwrap_or("operation failed");
    let code = report["code"].as_str().unwrap_or("error.operation");
    format!("{text} ({code})")
}

/// Create or update a periodic joint audit schedule.
pub fn save_schedule(
    root: &Path,
    id: Option<i64>,
    input: &BackupAuditScheduleInput,
) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    let schedule = engine.save_backup_audit_schedule(id, input)?;
    Ok(serde_json::to_value(schedule)?)
}

/// List periodic joint audit schedules.
pub fn list_schedules(root: &Path) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    Ok(serde_json::to_value(engine.backup_audit_schedules()?)?)
}

/// Delete a periodic joint audit schedule.
pub fn remove_schedule(root: &Path, id: i64) -> Result<Value, Box<dyn Error>> {
    let mut engine = Engine::open(root)?;
    engine.delete_backup_audit_schedule(id)?;
    Ok(json!({"status": "deleted", "id": id}))
}

/// List persisted joint audit runs newest first.
pub fn history(root: &Path, limit: u64) -> Result<Value, Box<dyn Error>> {
    let engine = Engine::open(root)?;
    Ok(serde_json::to_value(engine.backup_audit_runs(limit)?)?)
}

/// Run one periodic joint audit immediately and persist its history/alerts.
pub fn run_schedule(
    library: &Path,
    root: &Path,
    id: i64,
    locale: Locale,
) -> Result<Value, Box<dyn Error>> {
    let schedule = {
        let engine = Engine::open(root)?;
        engine.backup_audit_schedule(id)?
    };
    let coverage = {
        let engine = Engine::open(root)?;
        engine.content_backup_coverage()?
    };
    let second_administrator = match telegram::check_space_admin(
        library,
        root,
        schedule.chat_id,
        schedule.user_id,
        locale,
    ) {
        Ok(report) => report,
        Err(error) => {
            let description = localized_text(error.as_ref(), locale);
            if let Ok(mut engine) = Engine::open(root) {
                let _ = engine.record_backup_audit_failure(id, &description);
            }
            return Err(error);
        }
    };
    let can_manage_space = second_administrator["can_manage_space"].as_bool();
    let alerts = audit_alerts(&coverage, true, can_manage_space);
    let mut engine = Engine::open(root)?;
    let run =
        engine.record_backup_audit_run(Some(id), &coverage, true, can_manage_space, &alerts)?;
    let updated = engine.backup_audit_schedule(id)?;
    Ok(json!({
        "status": "audited",
        "schedule": updated,
        "coverage": coverage,
        "second_administrator": second_administrator,
        "alerts": alerts,
        "run": run,
        "remote_mutations_performed": false
    }))
}

/// Run every enabled joint audit schedule whose interval has elapsed.
pub fn run_due(library: &Path, root: &Path, locale: Locale) -> Result<Value, Box<dyn Error>> {
    let due = {
        let engine = Engine::open(root)?;
        engine.due_backup_audit_schedules(now_seconds())?
    };
    let mut reports = Vec::new();
    for schedule in due {
        match run_schedule(library, root, schedule.id, locale) {
            Ok(report) => reports.push(json!({
                "schedule_id": schedule.id,
                "name": schedule.name,
                "report": report
            })),
            Err(error) => reports.push(json!({
                "schedule_id": schedule.id,
                "name": schedule.name,
                "status": "failed",
                "error": localized_text(error.as_ref(), locale)
            })),
        }
    }
    Ok(json!({"status": "checked", "ran": reports}))
}
