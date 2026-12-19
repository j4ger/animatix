#![allow(unused_imports, dead_code)]

pub(super) use std::path::PathBuf;
pub(super) use std::sync::Arc;

pub(super) use animatix::composition::BuildTarget;
pub(super) use animatix::renderer::text::FontContext;
pub(super) use animatix::timeline::BuildQuality;

pub(super) use super::super::*;

pub(super) const HELLO: &str = r#"
import "../lib/theme.amx"
#0s
dot: Ellipse, at: (100, 100), size: (40, 40), color: theme.color.accent
#1s
"#;
pub(super) const MOTION: &str = include_str!("../../../tests/fixtures/amx/basics/03_timing.amx");
pub(super) const MULTISCENE: &str =
    include_str!("../../../tests/fixtures/amx/composition/14_multiscene.amx");

pub(super) fn example_modules() -> Vec<(PathBuf, String)> {
    let theme =
        include_str!("../../../../animatix/examples/web_present_driver/fixtures/lib/theme.amx");
    let stage =
        include_str!("../../../../animatix/examples/web_present_driver/fixtures/lib/stage.amx");
    let prefix = "../../../../../animatix/examples/web_present_driver/fixtures/lib";
    vec![
        (PathBuf::from("../lib/theme.amx"), theme.into()),
        (PathBuf::from(format!("{prefix}/theme.amx")), theme.into()),
        (PathBuf::from(format!("{prefix}/stage.amx")), stage.into()),
    ]
}
