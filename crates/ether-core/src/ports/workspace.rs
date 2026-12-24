use std::path::Path;

use crate::domain::EtherError;

pub trait WorkspaceFiles {
    fn read_file(&self, path: &Path) -> Result<Option<String>, EtherError>;
    fn write_file(&mut self, path: &Path, content: &str) -> Result<(), EtherError>;
}
