use std::path::Path;

use animatix::composition::BuildTarget;
use tracing::error;

use crate::build::{print_build_diagnostics, try_load_and_build};
use crate::extensions::CliExtensions;

pub fn run(input: &Path) {
    let (target, diagnostics) = match try_load_and_build(input, &CliExtensions::default(), &[]) {
        Ok(result) => result,
        Err(message) => {
            error!("{message}");
            std::process::exit(1);
        },
    };
    print_build_diagnostics(&diagnostics);
    if diagnostics.iter().any(|diagnostic| diagnostic.is_error()) {
        std::process::exit(1);
    }

    match target {
        BuildTarget::MultiScene(comp) => {
            let summary = comp.summary();
            println!(
                "{:<4} {:<14} {:>8} {:>9}  transition -> next",
                "#", "scene", "start(s)", "dur(s)"
            );
            for (i, (name, start, dur, explicit)) in summary.scenes.iter().enumerate() {
                let next = summary
                    .edges
                    .iter()
                    .find(|(from, _, _, _)| from == name)
                    .map(|(_, to, id, ms)| format!("{} [{}, {}ms]", to, id, ms))
                    .unwrap_or_else(|| "-".to_string());
                println!(
                    "{:<4} {:<14} {:>8.2} {:>9.2}  {}{}",
                    i + 1,
                    name,
                    start,
                    dur,
                    next,
                    if explicit.is_some() {
                        ""
                    } else {
                        " (inferred)"
                    }
                );
            }
            println!("total: {:.2}s", summary.total_duration_s);
        },
        BuildTarget::SingleScene(_) => {
            println!("single-timeline file (no `# Scene` declarations)");
        },
    }
}
