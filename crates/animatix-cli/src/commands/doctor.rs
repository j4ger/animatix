//! `animatix doctor` command: capability report in text or JSON.

use animatix_render::delivery::{DoctorCheck, DoctorReport, doctor_report};
use clap::Args as ClapArgs;

use crate::diagnostics::OutputFormat;

/// CLI argument bundle for `animatix doctor`.
#[derive(ClapArgs, Debug)]
pub struct DoctorArgs {
    /// Output format (text or json)
    #[arg(long, value_enum, default_value = "text")]
    pub format: OutputFormat,
}

/// Run the doctor and return whether every required check passed.
pub fn run(args: DoctorArgs) -> bool {
    let report = doctor_report();
    match args.format {
        OutputFormat::Text => print_text(&report),
        OutputFormat::Json => println!("{}", report_json(&report)),
    }
    report.ok
}

fn print_text(report: &DoctorReport) {
    for check in &report.checks {
        match (check.ok, check.optional, &check.detail) {
            (true, _, Some(detail)) => println!("OK      {}: {detail}", check.name),
            (true, _, None) => println!("OK      {}", check.name),
            (false, true, Some(detail)) => println!("SKIP    {}: {detail}", check.name),
            (false, true, None) => println!("SKIP    {}", check.name),
            (false, false, Some(detail)) => println!("MISSING {}: {detail}", check.name),
            (false, false, None) => println!("MISSING {}", check.name),
        }
    }
    println!(
        "Environment: {}/{} • video={} • gpu={}",
        report.environment.os,
        report.environment.arch,
        if report.environment.video_feature {
            "enabled"
        } else {
            "disabled"
        },
        report.environment.gpu_backend,
    );
}

fn report_json(report: &DoctorReport) -> serde_json::Value {
    serde_json::json!({
        "schema_version": 1,
        "kind": "doctor",
        "ok": report.ok,
        "environment": {
            "os": report.environment.os,
            "arch": report.environment.arch,
            "video_feature": report.environment.video_feature,
            "gpu_backend": report.environment.gpu_backend,
        },
        "checks": report.checks.iter().map(check_json).collect::<Vec<_>>(),
    })
}

fn check_json(check: &DoctorCheck) -> serde_json::Value {
    serde_json::json!({
        "id": check.id,
        "name": check.name,
        "ok": check.ok,
        "optional": check.optional,
        "detail": check.detail,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_report_has_a_stable_versioned_schema() {
        let report = DoctorReport {
            ok: false,
            environment: animatix_render::delivery::DoctorEnvironment {
                os: "linux",
                arch: "x86_64",
                video_feature: true,
                gpu_backend: "vulkan".to_string(),
            },
            checks: vec![DoctorCheck {
                id: "gpu",
                name: "GPU preview and rendering",
                ok: false,
                optional: false,
                detail: Some("no adapter".to_string()),
            }],
        };
        let value = report_json(&report);
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["kind"], "doctor");
        assert_eq!(value["ok"], false);
        assert_eq!(value["environment"]["gpu_backend"], "vulkan");
        assert_eq!(value["environment"]["video_feature"], true);
        assert_eq!(value["checks"][0]["id"], "gpu");
        assert_eq!(value["checks"][0]["ok"], false);
        assert_eq!(value["checks"][0]["optional"], false);
        assert_eq!(value["checks"][0]["detail"], "no adapter");
    }
}
