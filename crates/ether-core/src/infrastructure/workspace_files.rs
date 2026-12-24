use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use crate::domain::EtherError;
use crate::ports::WorkspaceFiles;

#[derive(Debug, Default)]
pub struct SystemWorkspaceFiles;

impl SystemWorkspaceFiles {
    pub fn new() -> Self {
        Self
    }
}

impl WorkspaceFiles for SystemWorkspaceFiles {
    fn read_file(&self, path: &Path) -> Result<Option<String>, EtherError> {
        match fs::read_to_string(path) {
            Ok(contents) => Ok(Some(contents)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(EtherError::Workspace(format!(
                "{}: {error}",
                path.display()
            ))),
        }
    }

    fn write_file(&mut self, path: &Path, content: &str) -> Result<(), EtherError> {
        fs::write(path, content)
            .map_err(|error| EtherError::Workspace(format!("{}: {error}", path.display())))
    }
}
