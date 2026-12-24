use crate::domain::{EtherError, LifecycleEvent};

pub trait EventSink {
    fn emit(&mut self, event: &LifecycleEvent) -> Result<(), EtherError>;
}
