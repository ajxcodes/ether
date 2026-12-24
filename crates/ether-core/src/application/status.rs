use crate::domain::{EtherError, SandboxId, SandboxRecord};
use crate::ports::SandboxStateRepository;

pub struct StatusUseCase<'a, S: SandboxStateRepository> {
    repository: &'a S,
}

impl<'a, S: SandboxStateRepository> StatusUseCase<'a, S> {
    pub fn new(repository: &'a S) -> Self {
        Self { repository }
    }

    pub fn execute(&self, filter: Option<&SandboxId>) -> Result<Vec<SandboxRecord>, EtherError> {
        match filter {
            Some(id) => Ok(self.repository.load(id)?.into_iter().collect()),
            None => self.repository.list(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::test_support::{CallLog, RecordingRepository};
    use crate::domain::SandboxState;

    #[test]
    fn status_lists_records_and_filters_by_id() {
        let calls = CallLog::new();
        let first = SandboxRecord::new(SandboxId::new("sbx-1").expect("id"), SandboxState::Running);
        let second =
            SandboxRecord::new(SandboxId::new("sbx-2").expect("id"), SandboxState::Stopped);
        let repository =
            RecordingRepository::new(calls).with_records(vec![first.clone(), second.clone()]);

        let use_case = StatusUseCase::new(&repository);
        assert_eq!(
            use_case.execute(None).expect("list"),
            vec![first.clone(), second]
        );

        let missing_id = SandboxId::new("sbx-missing").expect("id");
        assert!(use_case
            .execute(Some(&missing_id))
            .expect("filtered")
            .is_empty());
        assert_eq!(
            use_case
                .execute(Some(&first.id))
                .expect("filtered existing"),
            vec![first]
        );
    }
}
