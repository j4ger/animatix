use std::path::{Path, PathBuf};

use tower_lsp::lsp_types::Url;

pub(crate) fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let url = url::Url::parse(uri).ok()?;
    url.to_file_path().ok()
}

pub(crate) fn path_to_uri(path: &str) -> Option<Url> {
    Url::from_file_path(path).ok()
}

pub(crate) fn has_amx_extension(path: &Path) -> bool {
    path.extension().is_some_and(|ext| ext == "amx")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_to_uri_roundtrips_spaces_hash_and_unicode() {
        let dir = Path::new("/tmp/My Project/场景 #1.amx");
        let uri = path_to_uri(dir.to_str().unwrap()).expect("valid file URI");
        assert!(uri.as_str().contains("%231.amx"), "hash must be percent-encoded: {uri}");
        assert_eq!(uri_to_path(uri.as_str()).as_deref(), Some(dir));
    }

    #[test]
    fn path_to_uri_rejects_relative_paths() {
        assert_eq!(path_to_uri("scenes/intro.amx"), None);
    }
}
