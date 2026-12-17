use crate::common;

use std::process::Command;

#[test]
fn reparent_warning_locates_both_component_instances_in_an_imported_scene() {
    let (dir, entry) = common::temp_project(
        "component-reparent",
        "import \"chapter.amx\" as chapter\n# Intro\n#0s\n#1s\nplay chapter::Galaxies\n",
    );
    let chapter = dir.path().join("chapter.amx");
    std::fs::write(dir.path().join("parts.amx"), "pub component Disk() { star: Ellipse }\n")
        .unwrap();
    std::fs::write(
        &chapter,
        "import \"parts.amx\"\n# Galaxies\n#0s\na: Group {\n  disk: Disk\n}\nb: Group {\n  disk: Disk\n}\n#1s\n",
    )
    .unwrap();

    let check = |format| {
        let result = Command::new(env!("CARGO_BIN_EXE_animatix"))
            .args(["check", "--format", format])
            .arg(&entry)
            .output()
            .unwrap();
        assert!(!result.status.success(), "{result:?}");
        String::from_utf8(result.stdout).unwrap()
    };
    let report: serde_json::Value = serde_json::from_str(&check("json")).unwrap();
    assert_eq!(report["passed"], false);
    let warnings = report["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["code"] == "duplicate-label")
        .collect::<Vec<_>>();
    assert_eq!(warnings.len(), 1, "{report}");
    let warning = warnings[0];
    assert_eq!(warning["severity"], "error");
    assert_eq!(warning["scene"], "chapter::Galaxies");
    for (location, line) in [(warning, 8), (&warning["previous_declaration"], 5)] {
        assert_eq!(location["file"], chapter.to_str().unwrap());
        assert_eq!(location["line"], line);
        assert_eq!(location["col"], 3);
        assert_eq!(location["end_line"], line);
        assert_eq!(location["end_col"], 7);
    }
    let text = check("text");
    assert!(text.contains(&format!("{}:8:3", chapter.display())), "{text}");
    assert!(
        text.contains(&format!("previous declaration: {}:5:3", chapter.display())),
        "{text}"
    );
}
