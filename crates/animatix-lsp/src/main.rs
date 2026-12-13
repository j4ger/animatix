//! LSP server for the Animatix DSL.
//!
//! This binary provides language intelligence (completions, diagnostics, hover, go-to-definition)
//! to external editors like VS Code and Neovim via the Language Server Protocol.

mod handlers;
mod paths;
mod positions;
mod server;

use tower_lsp::{LspService, Server};

use crate::server::Backend;

#[tokio::main]
async fn main() {
    let stdin = tokio::io::stdin();
    let stdout = tokio::io::stdout();

    let (service, socket) = LspService::new(Backend::new);
    Server::new(stdin, stdout, socket).serve(service).await;
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use crate::paths::{has_amx_extension, uri_to_path};

    #[test]
    fn uri_to_path_handles_file_and_rejected_inputs() {
        for (uri, expected) in [
            (
                "file:///home/user/project/main.amx",
                Some(PathBuf::from("/home/user/project/main.amx")),
            ),
            ("http://example.com/file.amx", None),
            ("", None),
        ] {
            assert_eq!(uri_to_path(uri), expected, "URI input: {uri:?}");
        }
    }

    #[test]
    fn watcher_distinguishes_source_from_non_source_paths() {
        assert!(has_amx_extension(Path::new("/p/main.amx")));
        assert!(!has_amx_extension(Path::new("/p/other.toml")));
        assert!(!has_amx_extension(Path::new("/p/notes.txt")));
    }
}
