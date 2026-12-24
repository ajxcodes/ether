use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::domain::{EtherError, Manifest};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestDto {
    name: String,
    image: String,
    #[serde(default)]
    worktree: Option<String>,
}

pub struct FileManifestLoader;

impl FileManifestLoader {
    pub fn load(path: impl AsRef<Path>) -> Result<Manifest, EtherError> {
        let path = path.as_ref();
        let content = fs::read_to_string(path)
            .map_err(|error| EtherError::ManifestRead(format!("{}: {error}", path.display())))?;

        let dto: ManifestDto = toml::from_str(&content)
            .map_err(|error| EtherError::ManifestParse(error.to_string()))?;

        Manifest::new(dto.name, dto.image, dto.worktree)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::EtherError;
    use std::io::Write;

    fn write_manifest(contents: &str) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().expect("temp manifest");
        file.write_all(contents.as_bytes()).expect("write manifest");
        file
    }

    #[test]
    fn loads_valid_ether_toml_manifest() {
        let file = write_manifest(
            "name = \"demo\"\nimage = \"ghcr.io/example/demo:1\"\nworktree = \"wt-demo\"\n",
        );

        let manifest = FileManifestLoader::load(file.path()).expect("valid manifest");
        assert_eq!(manifest.name(), "demo");
        assert_eq!(manifest.image(), "ghcr.io/example/demo:1");
        assert_eq!(manifest.worktree(), Some("wt-demo"));
    }

    #[test]
    fn rejects_invalid_manifest_values() {
        let invalid_values = write_manifest("name = \"   \"\nimage = \"ghcr.io/example/demo:1\"\n");
        let error = FileManifestLoader::load(invalid_values.path()).expect_err("invalid manifest");
        assert!(matches!(error, EtherError::InvalidManifest(_)));

        let malformed = write_manifest("name = [\n");
        let error = FileManifestLoader::load(malformed.path()).expect_err("malformed manifest");
        assert!(matches!(error, EtherError::ManifestParse(_)));

        let unknown =
            write_manifest("name = \"demo\"\nimage = \"ghcr.io/example/demo:1\"\nextra = true\n");
        let error = FileManifestLoader::load(unknown.path()).expect_err("unknown field");
        assert!(matches!(error, EtherError::ManifestParse(_)));
    }
}
