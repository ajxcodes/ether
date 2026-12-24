use std::fs;
use std::io::ErrorKind;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::domain::{EtherError, SandboxId, SandboxRecord, SandboxState};
use crate::infrastructure::state_paths::sandbox_state_path;
use crate::ports::SandboxStateRepository;

#[derive(Debug, Serialize, Deserialize)]
struct SandboxRecordDto {
    schema_version: u32,
    id: String,
    state: String,
    container_id: Option<String>,
    container_name: Option<String>,
    network_id: Option<String>,
    network_name: Option<String>,
    endpoint_url: Option<String>,
    port: Option<u16>,
    image: Option<String>,
    started_at_unix_secs: Option<u64>,
    updated_at_unix_secs: Option<u64>,
    seeded_buckets: Vec<String>,
    seeded_tables: Vec<String>,
    #[serde(default)]
    warnings: Vec<String>,
    #[serde(default)]
    nested_containers: bool,
    #[serde(default)]
    runtime_socket: Option<String>,
}

impl SandboxRecordDto {
    fn from_record(record: &SandboxRecord) -> Self {
        Self {
            schema_version: 1,
            id: record.id.as_str().to_string(),
            state: record.state.as_str().to_string(),
            container_id: record.container_id.clone(),
            container_name: record.container_name.clone(),
            network_id: record.network_id.clone(),
            network_name: record.network_name.clone(),
            endpoint_url: record.endpoint_url.clone(),
            port: record.port,
            image: record.image.clone(),
            started_at_unix_secs: record.started_at_unix_secs,
            updated_at_unix_secs: record.updated_at_unix_secs,
            seeded_buckets: record.seeded_buckets.clone(),
            seeded_tables: record.seeded_tables.clone(),
            warnings: record.warnings.clone(),
            nested_containers: record.nested_containers,
            runtime_socket: record.runtime_socket.clone(),
        }
    }

    fn into_record(self) -> Result<SandboxRecord, EtherError> {
        let id = SandboxId::new(self.id)?;
        let state = parse_state(&self.state)?;
        let mut record = SandboxRecord::new(id, state);
        record.container_id = self.container_id;
        record.container_name = self.container_name;
        record.network_id = self.network_id;
        record.network_name = self.network_name;
        record.endpoint_url = self.endpoint_url;
        record.port = self.port;
        record.image = self.image;
        record.started_at_unix_secs = self.started_at_unix_secs;
        record.updated_at_unix_secs = self.updated_at_unix_secs;
        record.seeded_buckets = self.seeded_buckets;
        record.seeded_tables = self.seeded_tables;
        record.warnings = self.warnings;
        record.nested_containers = self.nested_containers;
        record.runtime_socket = self.runtime_socket;
        Ok(record)
    }
}

fn parse_state(raw: &str) -> Result<SandboxState, EtherError> {
    match raw {
        "DEFINED" => Ok(SandboxState::Defined),
        "RUNNING" => Ok(SandboxState::Running),
        "DEGRADED" => Ok(SandboxState::Degraded),
        "STOPPED" => Ok(SandboxState::Stopped),
        "FAILED" => Ok(SandboxState::Failed),
        other => Err(EtherError::State(format!(
            "unknown sandbox state in checkpoint: {other}"
        ))),
    }
}

pub struct FileSandboxStateRepository {
    root: PathBuf,
}

impl FileSandboxStateRepository {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn path(&self, id: &SandboxId) -> PathBuf {
        sandbox_state_path(&self.root, id)
    }
}

impl SandboxStateRepository for FileSandboxStateRepository {
    fn load(&self, id: &SandboxId) -> Result<Option<SandboxRecord>, EtherError> {
        let path = self.path(id);
        match fs::read_to_string(&path) {
            Ok(contents) => {
                let dto: SandboxRecordDto = serde_json::from_str(&contents)
                    .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
                dto.into_record().map(Some)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(EtherError::State(format!("{}: {error}", path.display()))),
        }
    }

    fn save(&mut self, record: &SandboxRecord) -> Result<(), EtherError> {
        let path = self.path(&record.id);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| EtherError::State(format!("{}: {error}", parent.display())))?;
        }
        let dto = SandboxRecordDto::from_record(record);
        let serialized =
            serde_json::to_string(&dto).map_err(|error| EtherError::State(error.to_string()))?;
        let temp_path = path.with_extension("json.tmp");
        fs::write(&temp_path, serialized.as_bytes())
            .map_err(|error| EtherError::State(format!("{}: {error}", temp_path.display())))?;
        fs::rename(&temp_path, &path)
            .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
        Ok(())
    }

    fn remove(&mut self, id: &SandboxId) -> Result<(), EtherError> {
        let path = self.path(id);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            Err(error) => Err(EtherError::State(format!("{}: {error}", path.display()))),
        }
    }

    fn list(&self) -> Result<Vec<SandboxRecord>, EtherError> {
        let dir = self.root.join(".ether").join("sandboxes");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(EtherError::State(format!("{}: {error}", dir.display()))),
        };
        let mut records = Vec::new();
        for entry in entries {
            let entry =
                entry.map_err(|error| EtherError::State(format!("{}: {error}", dir.display())))?;
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let contents = fs::read_to_string(&path)
                .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
            let dto: SandboxRecordDto = serde_json::from_str(&contents)
                .map_err(|error| EtherError::State(format!("{}: {error}", path.display())))?;
            records.push(dto.into_record()?);
        }
        records.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        Ok(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::SandboxState;

    #[test]
    fn file_repository_round_trips_checkpoint_and_lists_sorted() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let sbx_1 = SandboxId::new("sbx-1").expect("id");
        let sbx_2 = SandboxId::new("sbx-2").expect("id");

        let record = SandboxRecord::new(sbx_1.clone(), SandboxState::Running)
            .with_container("ctr-1", "ether-sandbox-sbx-1-ministack")
            .with_network("net-1", "ether-net-sbx-1")
            .with_endpoint("http://localhost:4566", 4566)
            .with_image("ministackorg/ministack:latest")
            .with_seeding(vec!["bucket".to_string()], vec!["table".to_string()])
            .with_timestamps(Some(10), Some(20));

        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        assert!(path.exists());
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"state\":\"RUNNING\""), "{raw}");
        for key in [
            "\"schema_version\":1",
            "\"container_id\":\"ctr-1\"",
            "\"container_name\":\"ether-sandbox-sbx-1-ministack\"",
            "\"network_id\":\"net-1\"",
            "\"network_name\":\"ether-net-sbx-1\"",
            "\"endpoint_url\":\"http://localhost:4566\"",
            "\"port\":4566",
            "\"image\":\"ministackorg/ministack:latest\"",
            "\"started_at_unix_secs\":10",
            "\"updated_at_unix_secs\":20",
            "\"seeded_buckets\":[\"bucket\"]",
            "\"seeded_tables\":[\"table\"]",
        ] {
            assert!(raw.contains(key), "missing {key} in {raw}");
        }

        assert_eq!(repository.load(&sbx_1).expect("load"), Some(record));
        repository
            .save(&SandboxRecord::new(sbx_2.clone(), SandboxState::Stopped))
            .expect("save sbx-2");
        let ids: Vec<String> = repository
            .list()
            .expect("list")
            .into_iter()
            .map(|record| record.id.as_str().to_string())
            .collect();
        assert_eq!(ids, vec!["sbx-1".to_string(), "sbx-2".to_string()]);

        repository.remove(&sbx_1).expect("remove");
        assert!(!path.exists());
        repository.remove(&sbx_1).expect("idempotent remove");
    }

    #[test]
    fn file_repository_round_trips_nested_runtime_fields() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut repository = FileSandboxStateRepository::new(dir.path());
        let record =
            SandboxRecord::new(SandboxId::new("sbx-1").expect("id"), SandboxState::Running)
                .with_nested_runtime(true, Some("/var/run/docker.sock".to_string()))
                .with_warnings(vec!["fallback warning".to_string()]);

        repository.save(&record).expect("save record");
        let path = dir.path().join(".ether/sandboxes/sbx-1.json");
        let raw = fs::read_to_string(&path).expect("read checkpoint");
        assert!(raw.contains("\"nested_containers\":true"), "{raw}");
        assert!(
            raw.contains("\"runtime_socket\":\"/var/run/docker.sock\""),
            "{raw}"
        );
        assert!(raw.contains("\"warnings\":[\"fallback warning\"]"), "{raw}");
        assert_eq!(repository.load(&record.id).expect("load"), Some(record));
    }
}
