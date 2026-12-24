use crate::domain::{
    EtherError, EventBusRecord, EventBusRequest, EventRuleRecord, EventRuleRequest,
    EventTargetRecord, EventTargetRequest, EventTargetSource, QueueRecord, QueueRequest,
    ResourcesConfig, ResourcesRecord, SecretRecord, SecretRequest, SubscriptionRecord,
    SubscriptionRequest, TopicRecord, TopicRequest,
};
use crate::ports::CloudProvisioner;

pub(crate) fn provision_resources(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    config: &ResourcesConfig,
    record: &mut ResourcesRecord,
) -> Result<(), EtherError> {
    for secret in config.secrets() {
        let request = SecretRequest {
            name: secret.name().to_string(),
            description: secret.description().map(str::to_string),
            value: secret.value().to_string(),
            local_dummy_credentials: secret.local_dummy_credentials(),
        };
        let instance = cloud.ensure_secret(endpoint, &request)?;
        record
            .secrets
            .push(SecretRecord::from_instance(&request, &instance));
    }

    for queue in config.queues() {
        let dead_letter_queue_arn = match queue.dead_letter_queue() {
            Some(name) => Some(
                record
                    .queues
                    .iter()
                    .find(|existing| existing.name == name)
                    .map(|existing| existing.queue_arn.clone())
                    .ok_or_else(|| {
                        EtherError::Runtime(format!(
                            "queue {name:?} was not provisioned before it was referenced as a dead-letter queue"
                        ))
                    })?,
            ),
            None => None,
        };
        let request = QueueRequest {
            name: queue.name().to_string(),
            fifo: queue.fifo(),
            content_based_deduplication: queue.content_based_deduplication(),
            visibility_timeout_seconds: queue.visibility_timeout_seconds(),
            message_retention_seconds: queue.message_retention_seconds(),
            delay_seconds: queue.delay_seconds(),
            receive_wait_time_seconds: queue.receive_wait_time_seconds(),
            dead_letter_queue_arn,
            max_receive_count: queue.resolved_max_receive_count(),
        };
        let instance = cloud.ensure_queue(endpoint, &request)?;
        record
            .queues
            .push(QueueRecord::from_instance(&request, &instance));
    }

    for topic in config.topics() {
        let request = TopicRequest {
            name: topic.name().to_string(),
        };
        let instance = cloud.ensure_topic(endpoint, &request)?;
        record
            .topics
            .push(TopicRecord::from_instance(&request, &instance));
    }

    for subscription in config.subscriptions() {
        let topic_arn = record
            .topics
            .iter()
            .find(|topic| topic.name == subscription.topic())
            .map(|topic| topic.topic_arn.clone())
            .ok_or_else(|| {
                EtherError::Runtime(format!(
                    "topic {:?} was not provisioned before it was referenced by a subscription",
                    subscription.topic()
                ))
            })?;
        let queue_arn = record
            .queues
            .iter()
            .find(|queue| queue.name == subscription.queue())
            .map(|queue| queue.queue_arn.clone())
            .ok_or_else(|| {
                EtherError::Runtime(format!(
                    "queue {:?} was not provisioned before it was referenced by a subscription",
                    subscription.queue()
                ))
            })?;
        let request = SubscriptionRequest {
            topic: subscription.topic().to_string(),
            queue: subscription.queue().to_string(),
            topic_arn,
            queue_arn,
            raw_message_delivery: subscription.raw_message_delivery(),
        };
        let instance = cloud.ensure_subscription(endpoint, &request)?;
        record
            .subscriptions
            .push(SubscriptionRecord::from_instance(&request, &instance));
    }

    for bus in config.event_buses() {
        let request = EventBusRequest {
            name: bus.name().to_string(),
        };
        let instance = cloud.ensure_event_bus(endpoint, &request)?;
        record
            .event_buses
            .push(EventBusRecord::from_instance(&request, &instance));
    }

    for rule in config.event_rules() {
        let request = EventRuleRequest {
            bus: rule.bus().to_string(),
            name: rule.name().to_string(),
            event_pattern: rule.event_pattern().to_string(),
            state: rule.state(),
            description: rule.description().map(str::to_string),
        };
        let instance = cloud.ensure_event_rule(endpoint, &request)?;
        record
            .event_rules
            .push(EventRuleRecord::from_instance(&request, &instance));
    }

    for target in config.event_targets() {
        let target_arn = match target.source() {
            EventTargetSource::Queue(name) => record
                .queues
                .iter()
                .find(|queue| queue.name == *name)
                .map(|queue| queue.queue_arn.clone())
                .ok_or_else(|| {
                    EtherError::Runtime(format!(
                        "queue {name:?} was not provisioned before it was referenced by event target {:?}",
                        target.id()
                    ))
                })?,
            EventTargetSource::Topic(name) => record
                .topics
                .iter()
                .find(|topic| topic.name == *name)
                .map(|topic| topic.topic_arn.clone())
                .ok_or_else(|| {
                    EtherError::Runtime(format!(
                        "topic {name:?} was not provisioned before it was referenced by event target {:?}",
                        target.id()
                    ))
                })?,
            EventTargetSource::Arn(arn) => arn.clone(),
        };
        let request = EventTargetRequest {
            bus: target.bus().to_string(),
            rule: target.rule().to_string(),
            id: target.id().to_string(),
            target_arn,
            input: target.input().map(str::to_string),
        };
        let instance = cloud.ensure_event_target(endpoint, &request)?;
        record
            .event_targets
            .push(EventTargetRecord::from_instance(&request, &instance));
    }

    Ok(())
}

pub(crate) fn cleanup_resources(
    cloud: &dyn CloudProvisioner,
    endpoint: &str,
    record: &mut ResourcesRecord,
    continue_on_error: bool,
) -> Result<(), EtherError> {
    let mut first_error: Option<EtherError> = None;

    for target in record.event_targets.iter_mut().rev() {
        if target.status == "deleted" {
            continue;
        }
        match cloud.delete_event_target(endpoint, &target.bus, &target.rule, &target.id) {
            Ok(_) => target.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for rule in record.event_rules.iter_mut().rev() {
        if rule.status == "deleted" {
            continue;
        }
        match cloud.delete_event_rule(endpoint, &rule.bus, &rule.name) {
            Ok(_) => rule.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for bus in record.event_buses.iter_mut().rev() {
        if bus.status == "deleted" {
            continue;
        }
        match cloud.delete_event_bus(endpoint, &bus.name) {
            Ok(_) => bus.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for subscription in record.subscriptions.iter_mut().rev() {
        if subscription.status == "deleted" {
            continue;
        }
        match cloud.delete_subscription(endpoint, &subscription.subscription_arn) {
            Ok(_) => subscription.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for topic in record.topics.iter_mut().rev() {
        if topic.status == "deleted" {
            continue;
        }
        match cloud.delete_topic(endpoint, &topic.topic_arn) {
            Ok(_) => topic.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for queue in record.queues.iter_mut().rev() {
        if queue.status == "deleted" {
            continue;
        }
        match cloud.delete_queue(endpoint, &queue.queue_url) {
            Ok(_) => queue.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }
    for secret in record.secrets.iter_mut().rev() {
        if secret.status == "deleted" {
            continue;
        }
        match cloud.delete_secret(endpoint, &secret.name) {
            Ok(_) => secret.mark_deleted(),
            Err(error) => handle_cleanup_error(&mut first_error, error, continue_on_error)?,
        }
    }

    match first_error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn handle_cleanup_error(
    first_error: &mut Option<EtherError>,
    error: EtherError,
    continue_on_error: bool,
) -> Result<(), EtherError> {
    if continue_on_error {
        if first_error.is_none() {
            *first_error = Some(error);
        }
        Ok(())
    } else {
        Err(error)
    }
}

pub(crate) fn pending_resources_exist(record: &ResourcesRecord) -> bool {
    record.secrets.iter().any(|item| item.status != "deleted")
        || record.queues.iter().any(|item| item.status != "deleted")
        || record.topics.iter().any(|item| item.status != "deleted")
        || record
            .subscriptions
            .iter()
            .any(|item| item.status != "deleted")
        || record
            .event_buses
            .iter()
            .any(|item| item.status != "deleted")
        || record
            .event_rules
            .iter()
            .any(|item| item.status != "deleted")
        || record
            .event_targets
            .iter()
            .any(|item| item.status != "deleted")
}

pub(crate) fn resources_cleanup_complete(record: &ResourcesRecord) -> bool {
    !pending_resources_exist(record)
}
