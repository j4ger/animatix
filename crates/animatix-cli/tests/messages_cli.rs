use std::process::Command;

use crate::common;

#[test]
fn bilingual_fluent_scene_checks_in_both_languages() {
    let (project, input) = common::temp_project(
        "bilingual-scene",
        r#"
copy: FluentResources, source: "copy.ftl"
#0s
  title: Text(copy.title), at: (320, 120)
  readout: Text(copy.speed(rpm: 60)), at: (320, 200)
"#,
    );
    for (locale, ftl) in [
        (
            "en",
            "title = Rolling Wheel
speed = { $rpm } rpm
",
        ),
        (
            "zh-Hans",
            "title = 旋转的车轮
speed = { $rpm } 转/分
",
        ),
    ] {
        let dir = project.path().join("locales").join(locale);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("copy.ftl"), ftl).unwrap();
    }
    for locale in ["en", "zh-Hans"] {
        let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .arg("check")
            .arg(&input)
            .args(["--locale", locale, "--format", "json"])
            .output()
            .expect("check the bilingual fluent scene");
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success(), "{locale}: {report}");
        assert_eq!(report["passed"], true, "{locale}: {report}");
    }
}

#[test]
fn check_reports_missing_message_arguments() {
    let (project, input) = common::temp_project(
        "bad-message",
        r#"
copy: FluentResources, source: "copy.ftl"
#0s
headline: Text, text: copy.speed(typo: 66)
"#,
    );
    let catalogs = project.path().join("locales/en");
    std::fs::create_dir_all(&catalogs).unwrap();
    std::fs::write(catalogs.join("copy.ftl"), "speed = { $rpm } rpm\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("check")
        .arg(input)
        .args(["--format", "json"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["passed"], false, "{report}");
    assert!(
        report["errors"].as_array().unwrap().iter().any(|diagnostic| {
            let message = diagnostic["message"].as_str().unwrap();
            message.contains("cannot format 'speed'") && message.contains("rpm")
        }),
        "{report}"
    );
}

#[test]
fn imported_scene_resolves_catalogs_beside_its_own_amx_file() {
    let (project, input) = common::temp_project(
        "imported-fluent",
        r#"
import "chapter/scene.amx" as chapter
# Start
config { duration: 1 }
#1s
play chapter::End [cut, 0s]
"#,
    );
    let chapter = project.path().join("chapter");
    let catalogs = chapter.join("locales");
    for (locale, heading) in [("fr", "Vélo"), ("zh-Hans", "自行车")] {
        let path = catalogs.join(locale).join("copy");
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("titles.ftl"), format!("title = {heading}\n")).unwrap();
    }
    std::fs::write(
        chapter.join("scene.amx"),
        r#"
copy: FluentResources, source: "copy/titles.ftl", default_locale: "fr"
# End
config { duration: 1 }
#0s
headline: Text, text: copy.title
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_animatix"))
        .arg("check")
        .arg(input)
        .args(["--locale", "zh-Hans", "--format", "json"])
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{report}");
    assert_eq!(report["passed"], true, "{report}");
}
