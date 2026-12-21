//! Tests for the shared export types.

use super::*;

#[test]
fn export_presets_are_named_and_resolvable() {
    assert_eq!(ExportPreset::ALL.len(), 6);
    let preset = ExportPreset::by_name("1080p30").expect("1080p30 should exist");
    assert_eq!(preset.width, 1920);
    assert_eq!(preset.height, 1080);
    assert_eq!(preset.fps, 30);

    let shorts = ExportPreset::by_name("shorts-1080p").expect("shorts-1080p should exist");
    assert_eq!((shorts.width, shorts.height, shorts.fps), (1080, 1920, 30));

    let square = ExportPreset::by_name("square-1080p").expect("square-1080p should exist");
    assert_eq!((square.width, square.height, square.fps), (1080, 1080, 30));

    assert!(ExportPreset::by_name("missing").is_none());
}
