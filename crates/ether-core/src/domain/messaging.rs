use std::collections::{BTreeMap, BTreeSet};

use super::EtherError;

pub const LOCAL_DUMMY_SECRET_VALUE: &str = "ether-local";
pub const DEFAULT_QUEUE_VISIBILITY_TIMEOUT_SECONDS: u32 = 30;
pub const DEFAULT_QUEUE_MESSAGE_RETENTION_SECONDS: u32 = 345_600;
pub const DEFAULT_QUEUE_DELAY_SECONDS: u32 = 0;
pub const DEFAULT_QUEUE_RECEIVE_WAIT_TIME_SECONDS: u32 = 0;
pub const DEFAULT_QUEUE_MAX_RECEIVE_COUNT: u16 = 5;
pub const DEFAULT_EVENT_RULE_STATE: &str = "ENABLED";
pub const DEFAULT_MESSAGING_SUBSCRIPTION_PROTOCOL: &str = "sqs";

/// Normalize a resource name into an uppercase environment variable key.
///
/// Every maximal run of characters that are not ASCII alphanumeric collapses
/// to a single underscore, and leading/trailing underscores are trimmed.
pub fn normalize_env_key(name: &str) -> String {
    let mut key = String::new();
    let mut in_separator = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            key.push(ch.to_ascii_uppercase());
            in_separator = false;
        } else if !in_separator && !key.is_empty() {
            key.push('_');
            in_separator = true;
        }
    }
    while key.ends_with('_') {
        key.pop();
    }
    key
}

fn trim_non_empty(field: &str, raw: impl Into<String>) -> Result<String, EtherError> {
    let trimmed = raw.into().trim().to_string();
    if trimmed.is_empty() {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must not be empty"
        )));
    }
    Ok(trimmed)
}

fn optional_non_empty(field: &str, raw: Option<String>) -> Result<Option<String>, EtherError> {
    match raw {
        Some(value) => Ok(Some(trim_non_empty(field, value)?)),
        None => Ok(None),
    }
}

fn validate_ascii_name(
    field: &str,
    name: &str,
    max_len: usize,
    extra: &[char],
) -> Result<(), EtherError> {
    if name.is_empty() || name.len() > max_len {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must be 1..={max_len} characters"
        )));
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || extra.contains(&ch))
    {
        let allowed: String = extra.iter().collect();
        return Err(EtherError::InvalidManifest(format!(
            "{field} may only contain ASCII letters, digits, or {allowed:?} (got {name:?})"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretConfig {
    name: String,
    description: Option<String>,
    value: String,
    local_dummy_credentials: bool,
}

impl SecretConfig {
    pub fn new(
        name: impl Into<String>,
        description: Option<String>,
        value: impl Into<String>,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        validate_ascii_name(
            "[secrets].name",
            &name,
            512,
            &['/', '_', '+', '=', '.', '@', '-'],
        )?;
        if normalize_env_key(&name).is_empty() {
            return Err(EtherError::InvalidManifest(format!(
                "[secrets].name {name:?} cannot derive an environment variable key"
            )));
        }
        let description = optional_non_empty("[secrets].description", description)?;
        let value = value.into();
        if value.is_empty() {
            return Err(EtherError::InvalidManifest(format!(
                "[secrets].value for secret {name:?} must not be empty"
            )));
        }
        if value.len() > 65_536 {
            return Err(EtherError::InvalidManifest(format!(
                "[secrets].value for secret {name:?} must be at most 65536 bytes"
            )));
        }
        let local_dummy_credentials = value == LOCAL_DUMMY_SECRET_VALUE;
        Ok(Self {
            name,
            description,
            value,
            local_dummy_credentials,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    pub fn value(&self) -> &str {
        &self.value
    }

    pub fn local_dummy_credentials(&self) -> bool {
        self.local_dummy_credentials
    }

    pub fn env_key(&self) -> String {
        normalize_env_key(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueConfig {
    name: String,
    fifo: bool,
    content_based_deduplication: bool,
    visibility_timeout_seconds: u32,
    message_retention_seconds: u32,
    delay_seconds: u32,
    receive_wait_time_seconds: u32,
    dead_letter_queue: Option<String>,
    max_receive_count: Option<u16>,
}

impl QueueConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        name: impl Into<String>,
        fifo: bool,
        content_based_deduplication: bool,
        visibility_timeout_seconds: Option<i64>,
        message_retention_seconds: Option<i64>,
        delay_seconds: Option<i64>,
        receive_wait_time_seconds: Option<i64>,
        dead_letter_queue: Option<String>,
        max_receive_count: Option<i64>,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        if name.is_empty() || name.len() > 80 {
            return Err(EtherError::InvalidManifest(
                "[queues].name must be 1..=80 characters".to_string(),
            ));
        }
        if fifo {
            let Some(base) = name.strip_suffix(".fifo") else {
                return Err(EtherError::InvalidManifest(format!(
                    "[queues].name {name:?} must end with .fifo when [queues].fifo = true"
                )));
            };
            if base.is_empty() {
                return Err(EtherError::InvalidManifest(format!(
                    "[queues].name {name:?} must have a name before .fifo"
                )));
            }
            if !base
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            {
                return Err(EtherError::InvalidManifest(format!(
                    "[queues].name {name:?} may only contain ASCII letters, digits, '_' or '-' before .fifo"
                )));
            }
        } else {
            if name.ends_with(".fifo") {
                return Err(EtherError::InvalidManifest(format!(
                    "[queues].name {name:?} must not end with .fifo when [queues].fifo = false"
                )));
            }
            if !name
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
            {
                return Err(EtherError::InvalidManifest(format!(
                    "[queues].name {name:?} may only contain ASCII letters, digits, '_' or '-'"
                )));
            }
        }
        if content_based_deduplication && !fifo {
            return Err(EtherError::InvalidManifest(format!(
                "[queues].content_based_deduplication for {name:?} requires [queues].fifo = true"
            )));
        }
        let visibility_timeout_seconds = validate_queue_range(
            "[queues].visibility_timeout_seconds",
            visibility_timeout_seconds,
            i64::from(DEFAULT_QUEUE_VISIBILITY_TIMEOUT_SECONDS),
            0,
            43_200,
        )?;
        let message_retention_seconds = validate_queue_range(
            "[queues].message_retention_seconds",
            message_retention_seconds,
            i64::from(DEFAULT_QUEUE_MESSAGE_RETENTION_SECONDS),
            60,
            1_209_600,
        )?;
        let delay_seconds = validate_queue_range(
            "[queues].delay_seconds",
            delay_seconds,
            i64::from(DEFAULT_QUEUE_DELAY_SECONDS),
            0,
            900,
        )?;
        let receive_wait_time_seconds = validate_queue_range(
            "[queues].receive_wait_time_seconds",
            receive_wait_time_seconds,
            i64::from(DEFAULT_QUEUE_RECEIVE_WAIT_TIME_SECONDS),
            0,
            20,
        )?;
        let dead_letter_queue =
            optional_non_empty("[queues].dead_letter_queue", dead_letter_queue)?;
        let max_receive_count = match (max_receive_count, dead_letter_queue.is_some()) {
            (Some(_), false) => {
                return Err(EtherError::InvalidManifest(format!(
                    "[queues].max_receive_count for {name:?} requires [queues].dead_letter_queue"
                )))
            }
            (Some(value), true) => {
                if !(1..=1000).contains(&value) {
                    return Err(EtherError::InvalidManifest(format!(
                        "[queues].max_receive_count must be in range 1..=1000 (got {value})"
                    )));
                }
                Some(value as u16)
            }
            (None, _) => None,
        };
        Ok(Self {
            name,
            fifo,
            content_based_deduplication,
            visibility_timeout_seconds,
            message_retention_seconds,
            delay_seconds,
            receive_wait_time_seconds,
            dead_letter_queue,
            max_receive_count,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn fifo(&self) -> bool {
        self.fifo
    }

    pub fn content_based_deduplication(&self) -> bool {
        self.content_based_deduplication
    }

    pub fn visibility_timeout_seconds(&self) -> u32 {
        self.visibility_timeout_seconds
    }

    pub fn message_retention_seconds(&self) -> u32 {
        self.message_retention_seconds
    }

    pub fn delay_seconds(&self) -> u32 {
        self.delay_seconds
    }

    pub fn receive_wait_time_seconds(&self) -> u32 {
        self.receive_wait_time_seconds
    }

    pub fn dead_letter_queue(&self) -> Option<&str> {
        self.dead_letter_queue.as_deref()
    }

    pub fn max_receive_count(&self) -> Option<u16> {
        if self.dead_letter_queue.is_some() {
            Some(
                self.max_receive_count
                    .unwrap_or(DEFAULT_QUEUE_MAX_RECEIVE_COUNT),
            )
        } else {
            None
        }
    }

    pub fn resolved_max_receive_count(&self) -> Option<u16> {
        self.max_receive_count()
    }

    pub fn env_key(&self) -> String {
        normalize_env_key(&self.name)
    }
}

fn validate_queue_range(
    field: &str,
    value: Option<i64>,
    default: i64,
    min: i64,
    max: i64,
) -> Result<u32, EtherError> {
    let value = value.unwrap_or(default);
    if !(min..=max).contains(&value) {
        return Err(EtherError::InvalidManifest(format!(
            "{field} must be in range {min}..={max} (got {value})"
        )));
    }
    Ok(value as u32)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicConfig {
    name: String,
}

impl TopicConfig {
    pub fn new(name: impl Into<String>) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        validate_ascii_name("[topics].name", &name, 256, &['_', '-'])?;
        Ok(Self { name })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn env_key(&self) -> String {
        normalize_env_key(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionConfig {
    topic: String,
    queue: String,
    raw_message_delivery: bool,
}

impl SubscriptionConfig {
    pub fn new(
        topic: impl Into<String>,
        queue: impl Into<String>,
        raw_message_delivery: bool,
    ) -> Result<Self, EtherError> {
        Ok(Self {
            topic: trim_non_empty("[subscriptions].topic", topic)?,
            queue: trim_non_empty("[subscriptions].queue", queue)?,
            raw_message_delivery,
        })
    }

    pub fn topic(&self) -> &str {
        &self.topic
    }

    pub fn queue(&self) -> &str {
        &self.queue
    }

    pub fn raw_message_delivery(&self) -> bool {
        self.raw_message_delivery
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBusConfig {
    name: String,
}

impl EventBusConfig {
    pub fn new(name: impl Into<String>) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        validate_ascii_name("[event_buses].name", &name, 256, &['.', '_', '-'])?;
        if name == "default" {
            return Err(EtherError::InvalidManifest(
                "[event_buses].name must not be \"default\"".to_string(),
            ));
        }
        if name.to_ascii_lowercase().starts_with("aws") {
            return Err(EtherError::InvalidManifest(format!(
                "[event_buses].name {name:?} must not start with \"aws\""
            )));
        }
        Ok(Self { name })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn env_key(&self) -> String {
        normalize_env_key(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EventRuleState {
    #[default]
    Enabled,
    Disabled,
}

impl EventRuleState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "ENABLED",
            Self::Disabled => "DISABLED",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, EtherError> {
        match raw {
            "ENABLED" => Ok(Self::Enabled),
            "DISABLED" => Ok(Self::Disabled),
            _ => Err(EtherError::InvalidManifest(format!(
                "[event_rules].state must be \"ENABLED\" or \"DISABLED\" (got {raw:?})"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRuleConfig {
    bus: String,
    name: String,
    event_pattern: String,
    state: EventRuleState,
    description: Option<String>,
}

impl EventRuleConfig {
    pub fn new(
        bus: impl Into<String>,
        name: impl Into<String>,
        event_pattern: impl Into<String>,
        state: EventRuleState,
        description: Option<String>,
    ) -> Result<Self, EtherError> {
        let bus = trim_non_empty("[event_rules].bus", bus)?;
        let name = name.into().trim().to_string();
        validate_ascii_name("[event_rules].name", &name, 64, &['.', '_', '-'])?;
        let event_pattern = trim_non_empty("[event_rules].event_pattern", event_pattern)?;
        let description = optional_non_empty("[event_rules].description", description)?;
        Ok(Self {
            bus,
            name,
            event_pattern,
            state,
            description,
        })
    }

    pub fn bus(&self) -> &str {
        &self.bus
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn event_pattern(&self) -> &str {
        &self.event_pattern
    }

    pub fn state(&self) -> EventRuleState {
        self.state
    }

    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventTargetSource {
    Queue(String),
    Topic(String),
    Arn(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTargetConfig {
    bus: String,
    rule: String,
    id: String,
    source: EventTargetSource,
    input: Option<String>,
}

impl EventTargetConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn from_parts(
        bus: impl Into<String>,
        rule: impl Into<String>,
        id: impl Into<String>,
        queue: Option<String>,
        topic: Option<String>,
        arn: Option<String>,
        input: Option<String>,
    ) -> Result<Self, EtherError> {
        let bus = trim_non_empty("[event_targets].bus", bus)?;
        let rule = trim_non_empty("[event_targets].rule", rule)?;
        let id = id.into().trim().to_string();
        validate_ascii_name("[event_targets].id", &id, 64, &['.', '_', '-'])?;
        let provided = usize::from(queue.is_some())
            + usize::from(topic.is_some())
            + usize::from(arn.is_some());
        if provided != 1 {
            return Err(EtherError::InvalidManifest(format!(
                "[event_targets].queue, [event_targets].topic, or [event_targets].arn must set exactly one target source for target {id:?} (got {provided})"
            )));
        }
        let source = if let Some(queue) = queue {
            EventTargetSource::Queue(trim_non_empty("[event_targets].queue", queue)?)
        } else if let Some(topic) = topic {
            EventTargetSource::Topic(trim_non_empty("[event_targets].topic", topic)?)
        } else if let Some(arn) = arn {
            let arn = trim_non_empty("[event_targets].arn", arn)?;
            if !arn.contains(':') {
                return Err(EtherError::InvalidManifest(format!(
                    "[event_targets].arn must contain ':' (got {arn:?})"
                )));
            }
            EventTargetSource::Arn(arn)
        } else {
            unreachable!("validated exactly one target source")
        };
        let input = optional_non_empty("[event_targets].input", input)?;
        Ok(Self {
            bus,
            rule,
            id,
            source,
            input,
        })
    }

    pub fn new(
        bus: impl Into<String>,
        rule: impl Into<String>,
        id: impl Into<String>,
        source: EventTargetSource,
        input: Option<String>,
    ) -> Result<Self, EtherError> {
        let (queue, topic, arn) = match source {
            EventTargetSource::Queue(name) => (Some(name), None, None),
            EventTargetSource::Topic(name) => (None, Some(name), None),
            EventTargetSource::Arn(arn) => (None, None, Some(arn)),
        };
        Self::from_parts(bus, rule, id, queue, topic, arn, input)
    }

    pub fn bus(&self) -> &str {
        &self.bus
    }

    pub fn rule(&self) -> &str {
        &self.rule
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn source(&self) -> &EventTargetSource {
        &self.source
    }

    pub fn input(&self) -> Option<&str> {
        self.input.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResourcesConfig {
    secrets: Vec<SecretConfig>,
    queues: Vec<QueueConfig>,
    topics: Vec<TopicConfig>,
    subscriptions: Vec<SubscriptionConfig>,
    event_buses: Vec<EventBusConfig>,
    event_rules: Vec<EventRuleConfig>,
    event_targets: Vec<EventTargetConfig>,
}

impl ResourcesConfig {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        mut secrets: Vec<SecretConfig>,
        mut queues: Vec<QueueConfig>,
        mut topics: Vec<TopicConfig>,
        mut subscriptions: Vec<SubscriptionConfig>,
        mut event_buses: Vec<EventBusConfig>,
        mut event_rules: Vec<EventRuleConfig>,
        mut event_targets: Vec<EventTargetConfig>,
    ) -> Result<Self, EtherError> {
        reject_duplicates(
            secrets.iter().map(|item| item.name().to_string()),
            "[[secrets]] contains duplicate secret name",
        )?;
        reject_duplicates(
            queues.iter().map(|item| item.name().to_string()),
            "[[queues]] contains duplicate queue name",
        )?;
        reject_duplicates(
            topics.iter().map(|item| item.name().to_string()),
            "[[topics]] contains duplicate topic name",
        )?;
        reject_duplicates(
            subscriptions
                .iter()
                .map(|item| format!("{}->{}", item.topic(), item.queue())),
            "[[subscriptions]] contains duplicate subscription",
        )?;
        reject_duplicates(
            event_buses.iter().map(|item| item.name().to_string()),
            "[[event_buses]] contains duplicate event bus name",
        )?;
        reject_duplicates(
            event_rules
                .iter()
                .map(|item| format!("{}/{}", item.bus(), item.name())),
            "[[event_rules]] contains duplicate event rule",
        )?;
        reject_duplicates(
            event_targets
                .iter()
                .map(|item| format!("{}/{}/{}", item.bus(), item.rule(), item.id())),
            "[[event_targets]] contains duplicate event target",
        )?;

        let queue_by_name: BTreeMap<&str, &QueueConfig> =
            queues.iter().map(|queue| (queue.name(), queue)).collect();
        let topic_names: BTreeSet<&str> = topics.iter().map(TopicConfig::name).collect();
        let bus_names: BTreeSet<&str> = event_buses.iter().map(EventBusConfig::name).collect();
        let rule_names: BTreeSet<(&str, &str)> = event_rules
            .iter()
            .map(|rule| (rule.bus(), rule.name()))
            .collect();

        for subscription in &subscriptions {
            if !topic_names.contains(subscription.topic()) {
                return Err(EtherError::InvalidManifest(format!(
                    "[subscriptions].topic {:?} references undeclared topic {:?}",
                    subscription.topic(),
                    subscription.topic()
                )));
            }
            let Some(queue) = queue_by_name.get(subscription.queue()) else {
                return Err(EtherError::InvalidManifest(format!(
                    "[subscriptions].queue {:?} references undeclared queue {:?}",
                    subscription.queue(),
                    subscription.queue()
                )));
            };
            if queue.fifo() {
                return Err(EtherError::InvalidManifest(format!(
                    "[subscriptions].queue {:?} must reference a non-FIFO queue",
                    subscription.queue()
                )));
            }
        }

        for queue in &queues {
            if let Some(dlq) = queue.dead_letter_queue() {
                if dlq == queue.name() {
                    return Err(EtherError::InvalidManifest(format!(
                        "[queues].dead_letter_queue for {:?} must not reference itself",
                        queue.name()
                    )));
                }
                let Some(target) = queue_by_name.get(dlq) else {
                    return Err(EtherError::InvalidManifest(format!(
                        "[queues].dead_letter_queue for {:?} references undeclared queue {dlq:?}",
                        queue.name()
                    )));
                };
                if target.fifo() != queue.fifo() {
                    return Err(EtherError::InvalidManifest(format!(
                        "[queues].dead_letter_queue for {:?} must reference a queue with the same fifo setting",
                        queue.name()
                    )));
                }
            }
        }

        for rule in &event_rules {
            if !bus_names.contains(rule.bus()) {
                return Err(EtherError::InvalidManifest(format!(
                    "[event_rules].bus {:?} references undeclared event bus {:?}",
                    rule.bus(),
                    rule.bus()
                )));
            }
        }

        for target in &event_targets {
            if !rule_names.contains(&(target.bus(), target.rule())) {
                return Err(EtherError::InvalidManifest(format!(
                    "[event_targets].bus {:?} and [event_targets].rule {:?} reference an undeclared event rule",
                    target.bus(),
                    target.rule()
                )));
            }
            match target.source() {
                EventTargetSource::Queue(queue) => {
                    if !queue_by_name.contains_key(queue.as_str()) {
                        return Err(EtherError::InvalidManifest(format!(
                            "[event_targets].queue {queue:?} references undeclared queue {queue:?}"
                        )));
                    }
                }
                EventTargetSource::Topic(topic) => {
                    if !topic_names.contains(topic.as_str()) {
                        return Err(EtherError::InvalidManifest(format!(
                            "[event_targets].topic {topic:?} references undeclared topic {topic:?}"
                        )));
                    }
                }
                EventTargetSource::Arn(_) => {}
            }
        }

        secrets.sort_by(|left, right| left.name().cmp(right.name()));
        topics.sort_by(|left, right| left.name().cmp(right.name()));
        subscriptions.sort_by(|left, right| {
            (left.topic(), left.queue()).cmp(&(right.topic(), right.queue()))
        });
        event_buses.sort_by(|left, right| left.name().cmp(right.name()));
        event_rules
            .sort_by(|left, right| (left.bus(), left.name()).cmp(&(right.bus(), right.name())));
        event_targets.sort_by(|left, right| {
            (left.bus(), left.rule(), left.id()).cmp(&(right.bus(), right.rule(), right.id()))
        });
        queues = order_queues_dlq_first(queues)?;

        validate_env_bindings(&secrets, &queues, &topics, &event_buses)?;

        Ok(Self {
            secrets,
            queues,
            topics,
            subscriptions,
            event_buses,
            event_rules,
            event_targets,
        })
    }

    pub fn secrets(&self) -> &[SecretConfig] {
        &self.secrets
    }

    pub fn queues(&self) -> &[QueueConfig] {
        &self.queues
    }

    pub fn topics(&self) -> &[TopicConfig] {
        &self.topics
    }

    pub fn subscriptions(&self) -> &[SubscriptionConfig] {
        &self.subscriptions
    }

    pub fn event_buses(&self) -> &[EventBusConfig] {
        &self.event_buses
    }

    pub fn event_rules(&self) -> &[EventRuleConfig] {
        &self.event_rules
    }

    pub fn event_targets(&self) -> &[EventTargetConfig] {
        &self.event_targets
    }

    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
            && self.queues.is_empty()
            && self.topics.is_empty()
            && self.subscriptions.is_empty()
            && self.event_buses.is_empty()
            && self.event_rules.is_empty()
            && self.event_targets.is_empty()
    }
}

fn reject_duplicates<I>(items: I, message_prefix: &str) -> Result<(), EtherError>
where
    I: IntoIterator<Item = String>,
{
    let mut seen = BTreeSet::new();
    for item in items {
        if !seen.insert(item.clone()) {
            return Err(EtherError::InvalidManifest(format!(
                "{message_prefix} {item:?}"
            )));
        }
    }
    Ok(())
}

fn order_queues_dlq_first(queues: Vec<QueueConfig>) -> Result<Vec<QueueConfig>, EtherError> {
    let mut remaining: BTreeMap<String, QueueConfig> = queues
        .into_iter()
        .map(|queue| (queue.name().to_string(), queue))
        .collect();
    let mut ordered_names: BTreeSet<String> = BTreeSet::new();
    let mut ordered: Vec<QueueConfig> = Vec::with_capacity(remaining.len());
    while !remaining.is_empty() {
        let next = remaining
            .iter()
            .filter(|(name, queue)| {
                let ready = match queue.dead_letter_queue() {
                    Some(dlq) => ordered_names.contains(dlq),
                    None => true,
                };
                ready && !ordered_names.contains(name.as_str())
            })
            .map(|(name, _)| name.clone())
            .min();
        let Some(next) = next else {
            let cycle_member = first_sorted_dlq_cycle_member(&remaining)
                .unwrap_or_else(|| "<unknown>".to_string());
            return Err(EtherError::InvalidManifest(format!(
                "[queues].dead_letter_queue reference cycle detected involving {cycle_member:?}"
            )));
        };
        let queue = remaining
            .remove(&next)
            .expect("selected queue exists in remaining map");
        ordered_names.insert(next);
        ordered.push(queue);
    }
    Ok(ordered)
}

fn first_sorted_dlq_cycle_member(remaining: &BTreeMap<String, QueueConfig>) -> Option<String> {
    let mut cycle_members: Vec<String> = Vec::new();
    for start in remaining.keys() {
        let mut path: Vec<String> = Vec::new();
        let mut positions: BTreeMap<String, usize> = BTreeMap::new();
        let mut current = start.clone();
        loop {
            if let Some(index) = positions.get(&current) {
                cycle_members.extend(path[*index..].iter().cloned());
                break;
            }
            positions.insert(current.clone(), path.len());
            path.push(current.clone());
            let next = remaining
                .get(&current)
                .and_then(|queue| queue.dead_letter_queue())
                .map(str::to_string);
            match next {
                Some(next) if remaining.contains_key(&next) => current = next,
                _ => break,
            }
        }
        if !cycle_members.is_empty() {
            break;
        }
    }
    cycle_members.into_iter().min()
}

fn validate_env_bindings(
    secrets: &[SecretConfig],
    queues: &[QueueConfig],
    topics: &[TopicConfig],
    event_buses: &[EventBusConfig],
) -> Result<(), EtherError> {
    let mut bindings: BTreeMap<String, String> = BTreeMap::new();
    let mut register = |variable: String, owner: String| -> Result<(), EtherError> {
        if let Some(existing) = bindings.get(&variable) {
            return Err(EtherError::InvalidManifest(format!(
                "environment variable {variable} collision between {existing} and {owner}"
            )));
        }
        bindings.insert(variable, owner);
        Ok(())
    };
    for secret in secrets {
        let key = secret.env_key();
        let owner = format!("secret {:?}", secret.name());
        register(format!("ETHER_SECRET_{key}_ARN"), owner.clone())?;
        register(format!("ETHER_SECRET_{key}"), owner)?;
    }
    for queue in queues {
        let key = queue.env_key();
        let owner = format!("queue {:?}", queue.name());
        register(format!("ETHER_QUEUE_{key}_URL"), owner.clone())?;
        register(format!("ETHER_QUEUE_{key}_ARN"), owner)?;
    }
    for topic in topics {
        let key = topic.env_key();
        let owner = format!("topic {:?}", topic.name());
        register(format!("ETHER_TOPIC_{key}_ARN"), owner)?;
    }
    for bus in event_buses {
        let key = bus.env_key();
        let owner = format!("event bus {:?}", bus.name());
        register(format!("ETHER_EVENT_BUS_{key}"), owner)?;
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRequest {
    pub name: String,
    pub description: Option<String>,
    pub value: String,
    pub local_dummy_credentials: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretInstance {
    pub name: String,
    pub arn: String,
    pub description: Option<String>,
    pub local_dummy_credentials: bool,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretRecord {
    pub name: String,
    pub arn: String,
    pub description: Option<String>,
    pub local_dummy_credentials: bool,
    pub status: String,
}

impl SecretRecord {
    pub fn from_instance(request: &SecretRequest, instance: &SecretInstance) -> Self {
        Self {
            name: request.name.clone(),
            arn: instance.arn.clone(),
            description: instance
                .description
                .clone()
                .or_else(|| request.description.clone()),
            local_dummy_credentials: request.local_dummy_credentials,
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRequest {
    pub name: String,
    pub fifo: bool,
    pub content_based_deduplication: bool,
    pub visibility_timeout_seconds: u32,
    pub message_retention_seconds: u32,
    pub delay_seconds: u32,
    pub receive_wait_time_seconds: u32,
    pub dead_letter_queue_arn: Option<String>,
    pub max_receive_count: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueInstance {
    pub name: String,
    pub queue_url: String,
    pub queue_arn: String,
    pub fifo: bool,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueueRecord {
    pub name: String,
    pub queue_url: String,
    pub queue_arn: String,
    pub fifo: bool,
    pub status: String,
}

impl QueueRecord {
    pub fn from_instance(request: &QueueRequest, instance: &QueueInstance) -> Self {
        Self {
            name: request.name.clone(),
            queue_url: instance.queue_url.clone(),
            queue_arn: instance.queue_arn.clone(),
            fifo: request.fifo,
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicRequest {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicInstance {
    pub name: String,
    pub topic_arn: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicRecord {
    pub name: String,
    pub topic_arn: String,
    pub status: String,
}

impl TopicRecord {
    pub fn from_instance(request: &TopicRequest, instance: &TopicInstance) -> Self {
        Self {
            name: request.name.clone(),
            topic_arn: instance.topic_arn.clone(),
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionRequest {
    pub topic: String,
    pub queue: String,
    pub topic_arn: String,
    pub queue_arn: String,
    pub raw_message_delivery: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionInstance {
    pub topic: String,
    pub queue: String,
    pub subscription_arn: String,
    pub raw_message_delivery: bool,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubscriptionRecord {
    pub topic: String,
    pub queue: String,
    pub subscription_arn: String,
    pub raw_message_delivery: bool,
    pub status: String,
}

impl SubscriptionRecord {
    pub fn from_instance(request: &SubscriptionRequest, instance: &SubscriptionInstance) -> Self {
        Self {
            topic: request.topic.clone(),
            queue: request.queue.clone(),
            subscription_arn: instance.subscription_arn.clone(),
            raw_message_delivery: request.raw_message_delivery,
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBusRequest {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBusInstance {
    pub name: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBusRecord {
    pub name: String,
    pub status: String,
}

impl EventBusRecord {
    pub fn from_instance(request: &EventBusRequest, instance: &EventBusInstance) -> Self {
        Self {
            name: request.name.clone(),
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRuleRequest {
    pub bus: String,
    pub name: String,
    pub event_pattern: String,
    pub state: EventRuleState,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRuleInstance {
    pub bus: String,
    pub name: String,
    pub state: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRuleRecord {
    pub bus: String,
    pub name: String,
    pub state: String,
    pub status: String,
}

impl EventRuleRecord {
    pub fn from_instance(request: &EventRuleRequest, instance: &EventRuleInstance) -> Self {
        Self {
            bus: request.bus.clone(),
            name: request.name.clone(),
            state: if instance.state.is_empty() {
                request.state.as_str().to_string()
            } else {
                instance.state.clone()
            },
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTargetRequest {
    pub bus: String,
    pub rule: String,
    pub id: String,
    pub target_arn: String,
    pub input: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTargetInstance {
    pub bus: String,
    pub rule: String,
    pub id: String,
    pub target_arn: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTargetRecord {
    pub bus: String,
    pub rule: String,
    pub id: String,
    pub target_arn: String,
    pub status: String,
}

impl EventTargetRecord {
    pub fn from_instance(request: &EventTargetRequest, instance: &EventTargetInstance) -> Self {
        Self {
            bus: request.bus.clone(),
            rule: request.rule.clone(),
            id: request.id.clone(),
            target_arn: if instance.target_arn.is_empty() {
                request.target_arn.clone()
            } else {
                instance.target_arn.clone()
            },
            status: instance.status.clone(),
        }
    }

    pub fn is_available(&self) -> bool {
        self.status == "available"
    }

    pub fn mark_deleted(&mut self) {
        self.status = "deleted".to_string();
    }

    pub fn mark_failed(&mut self) {
        self.status = "failed".to_string();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResourcesRecord {
    pub secrets: Vec<SecretRecord>,
    pub queues: Vec<QueueRecord>,
    pub topics: Vec<TopicRecord>,
    pub subscriptions: Vec<SubscriptionRecord>,
    pub event_buses: Vec<EventBusRecord>,
    pub event_rules: Vec<EventRuleRecord>,
    pub event_targets: Vec<EventTargetRecord>,
}

impl ResourcesRecord {
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
            && self.queues.is_empty()
            && self.topics.is_empty()
            && self.subscriptions.is_empty()
            && self.event_buses.is_empty()
            && self.event_rules.is_empty()
            && self.event_targets.is_empty()
    }

    pub fn mark_deleted(&mut self) {
        for record in &mut self.secrets {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
        for record in &mut self.queues {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
        for record in &mut self.topics {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
        for record in &mut self.subscriptions {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
        for record in &mut self.event_buses {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
        for record in &mut self.event_rules {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
        for record in &mut self.event_targets {
            if record.status != "deleted" {
                record.mark_deleted();
            }
        }
    }

    pub fn mark_failed(&mut self) {
        for record in &mut self.secrets {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
        for record in &mut self.queues {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
        for record in &mut self.topics {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
        for record in &mut self.subscriptions {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
        for record in &mut self.event_buses {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
        for record in &mut self.event_rules {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
        for record in &mut self.event_targets {
            if record.status != "deleted" {
                record.mark_failed();
            }
        }
    }

    pub fn event_detail_json(&self) -> String {
        let mut out = String::new();
        out.push_str("{\"secrets\":[");
        for (index, record) in self.secrets.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            push_json_string(&mut out, &record.name);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &record.arn);
            out.push('}');
        }
        out.push_str("],\"queues\":[");
        for (index, record) in self.queues.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            push_json_string(&mut out, &record.name);
            out.push_str(",\"url\":");
            push_json_string(&mut out, &record.queue_url);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &record.queue_arn);
            out.push('}');
        }
        out.push_str("],\"topics\":[");
        for (index, record) in self.topics.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            push_json_string(&mut out, &record.name);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &record.topic_arn);
            out.push('}');
        }
        out.push_str("],\"subscriptions\":[");
        for (index, record) in self.subscriptions.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"topic\":");
            push_json_string(&mut out, &record.topic);
            out.push_str(",\"queue\":");
            push_json_string(&mut out, &record.queue);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &record.subscription_arn);
            out.push('}');
        }
        out.push_str("],\"event_buses\":[");
        for (index, record) in self.event_buses.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            push_json_string(&mut out, &record.name);
            out.push('}');
        }
        out.push_str("],\"event_rules\":[");
        for (index, record) in self.event_rules.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"bus\":");
            push_json_string(&mut out, &record.bus);
            out.push_str(",\"name\":");
            push_json_string(&mut out, &record.name);
            out.push_str(",\"state\":");
            push_json_string(&mut out, &record.state);
            out.push('}');
        }
        out.push_str("],\"event_targets\":[");
        for (index, record) in self.event_targets.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str("{\"bus\":");
            push_json_string(&mut out, &record.bus);
            out.push_str(",\"rule\":");
            push_json_string(&mut out, &record.rule);
            out.push_str(",\"id\":");
            push_json_string(&mut out, &record.id);
            out.push_str(",\"arn\":");
            push_json_string(&mut out, &record.target_arn);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(name: &str, value: &str) -> SecretConfig {
        SecretConfig::new(name, None, value).expect("secret config")
    }

    fn queue(name: &str, fifo: bool) -> QueueConfig {
        QueueConfig::from_parts(name, fifo, false, None, None, None, None, None, None)
            .expect("queue config")
    }

    fn topic(name: &str) -> TopicConfig {
        TopicConfig::new(name).expect("topic config")
    }

    fn bus(name: &str) -> EventBusConfig {
        EventBusConfig::new(name).expect("bus config")
    }

    fn rule(bus: &str, name: &str) -> EventRuleConfig {
        EventRuleConfig::new(
            bus,
            name,
            "{\"source\":[\"test\"]}",
            EventRuleState::Enabled,
            None,
        )
        .expect("rule config")
    }

    fn target(bus: &str, rule: &str, id: &str, source: EventTargetSource) -> EventTargetConfig {
        EventTargetConfig::new(bus, rule, id, source, None).expect("target config")
    }

    #[test]
    fn messaging_config_validates_names_ranges_references_and_duplicates() {
        let dummy = SecretConfig::new("app/dummy", Some("desc".to_string()), "ether-local")
            .expect("dummy secret");
        assert!(dummy.local_dummy_credentials());
        assert_eq!(dummy.description(), Some("desc"));
        let custom = secret("app/custom", "other");
        assert!(!custom.local_dummy_credentials());

        let default_queue = queue("main-queue", false);
        assert_eq!(default_queue.visibility_timeout_seconds(), 30);
        assert_eq!(default_queue.message_retention_seconds(), 345_600);
        assert_eq!(default_queue.delay_seconds(), 0);
        assert_eq!(default_queue.receive_wait_time_seconds(), 0);
        assert_eq!(default_queue.max_receive_count(), None);

        let dlq = QueueConfig::from_parts(
            "main-dlq",
            false,
            false,
            Some(45),
            None,
            None,
            None,
            None,
            None,
        )
        .expect("dlq");
        let with_dlq = QueueConfig::from_parts(
            "main-queue-2",
            false,
            false,
            None,
            None,
            None,
            None,
            Some("main-dlq".to_string()),
            None,
        )
        .expect("queue with dlq");
        assert_eq!(with_dlq.max_receive_count(), Some(5));
        assert_eq!(with_dlq.resolved_max_receive_count(), Some(5));
        assert_eq!(with_dlq.dead_letter_queue(), Some("main-dlq"));

        let fifo = QueueConfig::from_parts(
            "fifo-queue.fifo",
            true,
            true,
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .expect("fifo queue");
        assert!(fifo.fifo());
        assert!(fifo.content_based_deduplication());
        assert_eq!(fifo.name(), "fifo-queue.fifo");

        assert_eq!(EventRuleState::default(), EventRuleState::Enabled);
        assert_eq!(DEFAULT_EVENT_RULE_STATE, "ENABLED");
        assert_eq!(
            EventRuleState::parse("DISABLED").expect("disabled"),
            EventRuleState::Disabled
        );

        let source_config = ResourcesConfig::new(
            vec![dummy.clone(), custom.clone()],
            vec![
                default_queue.clone(),
                dlq.clone(),
                with_dlq.clone(),
                fifo.clone(),
            ],
            vec![topic("smoke-topic")],
            vec![SubscriptionConfig::new("smoke-topic", "main-queue", true).expect("subscription")],
            vec![bus("smoke-bus")],
            vec![rule("smoke-bus", "smoke-rule")],
            vec![
                target(
                    "smoke-bus",
                    "smoke-rule",
                    "queue-target",
                    EventTargetSource::Queue("main-queue".to_string()),
                ),
                target(
                    "smoke-bus",
                    "smoke-rule",
                    "topic-target",
                    EventTargetSource::Topic("smoke-topic".to_string()),
                ),
                target(
                    "smoke-bus",
                    "smoke-rule",
                    "arn-target",
                    EventTargetSource::Arn("arn:aws:sqs:us-east-1:0:q".to_string()),
                ),
            ],
        )
        .expect("valid resources config");
        assert_eq!(source_config.secrets().len(), 2);

        let duplicate_secret = ResourcesConfig::new(
            vec![secret("dup", "a"), secret("dup", "b")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("duplicate secrets");
        assert!(matches!(duplicate_secret, EtherError::InvalidManifest(_)));
        assert!(duplicate_secret.to_string().contains("secrets"));

        let duplicate_queue = ResourcesConfig::new(
            Vec::new(),
            vec![queue("q", false), queue("q", false)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("duplicate queues");
        assert!(duplicate_queue.to_string().contains("queues"));

        let duplicate_topic = ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            vec![topic("t"), topic("t")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("duplicate topics");
        assert!(duplicate_topic.to_string().contains("topics"));

        let duplicate_sub = ResourcesConfig::new(
            Vec::new(),
            vec![queue("q", false)],
            vec![topic("t")],
            vec![
                SubscriptionConfig::new("t", "q", false).expect("sub"),
                SubscriptionConfig::new("t", "q", true).expect("sub"),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("duplicate subscriptions");
        assert!(duplicate_sub.to_string().contains("subscriptions"));

        let duplicate_rule = ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![bus("b")],
            vec![rule("b", "r"), rule("b", "r")],
            Vec::new(),
        )
        .expect_err("duplicate rules");
        assert!(duplicate_rule.to_string().contains("event_rules"));

        let duplicate_target = ResourcesConfig::new(
            Vec::new(),
            vec![queue("q", false)],
            Vec::new(),
            Vec::new(),
            vec![bus("b")],
            vec![rule("b", "r")],
            vec![
                target("b", "r", "id", EventTargetSource::Queue("q".to_string())),
                target("b", "r", "id", EventTargetSource::Queue("q".to_string())),
            ],
        )
        .expect_err("duplicate targets");
        assert!(duplicate_target.to_string().contains("event_targets"));

        assert!(SecretConfig::new("bad name", None, "v").is_err());
        assert!(SecretConfig::new("x".repeat(513), None, "v").is_err());
        assert!(SecretConfig::new("app/x", None, "v").is_ok());
        assert!(SecretConfig::new("///", None, "v").is_err());
        assert!(SecretConfig::new("app/x", Some(" ".to_string()), "v").is_err());
        assert!(SecretConfig::new("app/x", None, "").is_err());
        assert!(SecretConfig::new("app/x", None, "x".repeat(65_537)).is_err());

        for bad_queue in ["bad name", ".fifo", "with.dot"] {
            assert!(QueueConfig::from_parts(
                bad_queue, false, false, None, None, None, None, None, None
            )
            .is_err());
        }
        assert!(QueueConfig::from_parts(
            "q.fifo", false, false, None, None, None, None, None, None
        )
        .is_err());
        assert!(
            QueueConfig::from_parts("q", true, false, None, None, None, None, None, None).is_err()
        );
        assert!(
            QueueConfig::from_parts("q", false, true, None, None, None, None, None, None).is_err()
        );
        for (visibility, retention, delay, wait, max_count) in [
            (Some(-1), None, None, None, None),
            (Some(43_201), None, None, None, None),
            (None, Some(59), None, None, None),
            (None, Some(1_209_601), None, None, None),
            (None, None, Some(-1), None, None),
            (None, None, Some(901), None, None),
            (None, None, None, Some(21), None),
            (None, None, None, None, Some(0)),
            (None, None, None, None, Some(1001)),
        ] {
            assert!(QueueConfig::from_parts(
                "q", false, false, visibility, retention, delay, wait, None, max_count,
            )
            .is_err());
        }
        let max_without_dlq =
            QueueConfig::from_parts("q", false, false, None, None, None, None, None, Some(3))
                .expect_err("max receive without dlq");
        assert!(max_without_dlq.to_string().contains("max_receive_count"));
        assert!(QueueConfig::from_parts(
            "q",
            false,
            false,
            None,
            None,
            None,
            None,
            Some("dlq".to_string()),
            Some(1001)
        )
        .is_err());

        for bad_topic in ["bad topic", "bad/topic", ""] {
            assert!(TopicConfig::new(bad_topic).is_err());
        }
        for bad_bus in ["default", "aws-events", "AWS-events", "bad bus", ""] {
            assert!(EventBusConfig::new(bad_bus).is_err());
        }
        for bad_rule in ["bad rule", "bad/rule", ""] {
            let result = EventRuleConfig::new("b", bad_rule, "{}", EventRuleState::Enabled, None);
            if bad_rule.is_empty() {
                assert!(result.is_err());
            }
            assert!(result.is_err());
        }
        assert!(EventRuleConfig::new("b", "r", " ", EventRuleState::Enabled, None).is_err());
        assert!(EventRuleState::parse("enabled").is_err());
        assert!(EventRuleConfig::new(" ", "r", "{}", EventRuleState::Enabled, None).is_err());
        for bad_target in ["bad id", "bad/id", ""] {
            assert!(EventTargetConfig::new(
                "b",
                "r",
                bad_target,
                EventTargetSource::Queue("q".to_string()),
                None,
            )
            .is_err());
        }
        assert!(EventTargetConfig::from_parts("b", "r", "id", None, None, None, None).is_err());
        assert!(EventTargetConfig::from_parts(
            "b",
            "r",
            "id",
            Some("q".to_string()),
            Some("t".to_string()),
            None,
            None
        )
        .is_err());
        assert!(EventTargetConfig::from_parts(
            "b",
            "r",
            "id",
            None,
            None,
            Some("not-an-arn".to_string()),
            None
        )
        .is_err());
        assert!(EventTargetConfig::from_parts(
            "b",
            "r",
            "id",
            Some("q".to_string()),
            None,
            None,
            Some(" ".to_string())
        )
        .is_err());

        assert!(ResourcesConfig::new(
            Vec::new(),
            vec![QueueConfig::from_parts(
                "main-queue",
                false,
                false,
                None,
                None,
                None,
                None,
                Some("missing-dlq".to_string()),
                None,
            )
            .expect("queue")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("missing dlq")
        .to_string()
        .contains("dead_letter_queue"));

        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            vec![topic("t")],
            vec![SubscriptionConfig::new("t", "missing-queue", false).expect("sub")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("missing queue")
        .to_string()
        .contains("missing-queue"));
        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            vec![topic("t")],
            vec![SubscriptionConfig::new("missing-topic", "q", false).expect("sub")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .is_err());

        let self_dlq = QueueConfig::from_parts(
            "self-dlq",
            false,
            false,
            None,
            None,
            None,
            None,
            Some("self-dlq".to_string()),
            None,
        )
        .expect("self dlq config");
        assert!(ResourcesConfig::new(
            Vec::new(),
            vec![self_dlq],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .is_err());

        let fifo_a = QueueConfig::from_parts(
            "a.fifo",
            true,
            false,
            None,
            None,
            None,
            None,
            Some("b.fifo".to_string()),
            None,
        )
        .expect("fifo a");
        let fifo_b = QueueConfig::from_parts(
            "b.fifo",
            true,
            false,
            None,
            None,
            None,
            None,
            Some("a.fifo".to_string()),
            None,
        )
        .expect("fifo b");
        let cycle = ResourcesConfig::new(
            Vec::new(),
            vec![fifo_a, fifo_b],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("dlq cycle");
        assert!(cycle.to_string().contains("a.fifo"), "{cycle}");

        let mismatch_queue = QueueConfig::from_parts(
            "mismatch",
            false,
            false,
            None,
            None,
            None,
            None,
            Some("dlq.fifo".to_string()),
            None,
        )
        .expect("mismatch config");
        assert!(ResourcesConfig::new(
            Vec::new(),
            vec![mismatch_queue, queue("dlq.fifo", true)],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .is_err());

        let sub_fifo = ResourcesConfig::new(
            Vec::new(),
            vec![queue("q.fifo", true)],
            vec![topic("t")],
            vec![SubscriptionConfig::new("t", "q.fifo", false).expect("sub")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("fifo subscription");
        assert!(sub_fifo.to_string().contains("[subscriptions].queue"));

        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![bus("b")],
            vec![rule("missing", "r")],
            Vec::new(),
        )
        .is_err());
        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![bus("b")],
            vec![rule("b", "r")],
            vec![target(
                "b",
                "missing",
                "id",
                EventTargetSource::Queue("q".to_string())
            )],
        )
        .is_err());
        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![bus("b")],
            vec![rule("b", "r")],
            vec![target(
                "b",
                "r",
                "id",
                EventTargetSource::Queue("missing-queue".to_string())
            )],
        )
        .is_err());
        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            vec![bus("b")],
            vec![rule("b", "r")],
            vec![target(
                "b",
                "r",
                "id",
                EventTargetSource::Topic("missing-topic".to_string())
            )],
        )
        .is_err());

        assert!(ResourcesConfig::new(
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect("empty resources")
        .is_empty());
    }

    #[test]
    fn messaging_config_canonical_ordering_is_deterministic_and_dlq_first() {
        let z_dlq = queue("z-dlq", false);
        let a_queue = QueueConfig::from_parts(
            "a-queue",
            false,
            false,
            None,
            None,
            None,
            None,
            Some("z-dlq".to_string()),
            None,
        )
        .expect("a queue");
        let b_queue = QueueConfig::from_parts(
            "b-queue",
            false,
            false,
            None,
            None,
            None,
            None,
            Some("z-dlq".to_string()),
            None,
        )
        .expect("b queue");

        let config = ResourcesConfig::new(
            vec![secret("z-secret", "v"), secret("a-secret", "v")],
            vec![b_queue.clone(), z_dlq.clone(), a_queue.clone()],
            vec![topic("z-topic"), topic("a-topic")],
            vec![
                SubscriptionConfig::new("z-topic", "b-queue", false).expect("sub"),
                SubscriptionConfig::new("a-topic", "b-queue", false).expect("sub"),
                SubscriptionConfig::new("a-topic", "a-queue", false).expect("sub"),
            ],
            vec![bus("z-bus"), bus("a-bus")],
            vec![
                rule("z-bus", "r1"),
                rule("a-bus", "r2"),
                rule("a-bus", "r1"),
            ],
            vec![
                target(
                    "z-bus",
                    "r1",
                    "id",
                    EventTargetSource::Queue("a-queue".to_string()),
                ),
                target(
                    "a-bus",
                    "r2",
                    "b",
                    EventTargetSource::Queue("a-queue".to_string()),
                ),
                target(
                    "a-bus",
                    "r2",
                    "a",
                    EventTargetSource::Queue("a-queue".to_string()),
                ),
            ],
        )
        .expect("canonical config");

        assert_eq!(
            config
                .secrets()
                .iter()
                .map(SecretConfig::name)
                .collect::<Vec<_>>(),
            vec!["a-secret", "z-secret"]
        );
        assert_eq!(
            config
                .queues()
                .iter()
                .map(QueueConfig::name)
                .collect::<Vec<_>>(),
            vec!["z-dlq", "a-queue", "b-queue"]
        );
        assert_eq!(
            config
                .topics()
                .iter()
                .map(TopicConfig::name)
                .collect::<Vec<_>>(),
            vec!["a-topic", "z-topic"]
        );
        assert_eq!(
            config
                .subscriptions()
                .iter()
                .map(|sub| (sub.topic(), sub.queue()))
                .collect::<Vec<_>>(),
            vec![
                ("a-topic", "a-queue"),
                ("a-topic", "b-queue"),
                ("z-topic", "b-queue")
            ]
        );
        assert_eq!(
            config
                .event_buses()
                .iter()
                .map(EventBusConfig::name)
                .collect::<Vec<_>>(),
            vec!["a-bus", "z-bus"]
        );
        assert_eq!(
            config
                .event_rules()
                .iter()
                .map(|rule| (rule.bus(), rule.name()))
                .collect::<Vec<_>>(),
            vec![("a-bus", "r1"), ("a-bus", "r2"), ("z-bus", "r1")]
        );
        assert_eq!(
            config
                .event_targets()
                .iter()
                .map(|target| (target.bus(), target.rule(), target.id()))
                .collect::<Vec<_>>(),
            vec![
                ("a-bus", "r2", "a"),
                ("a-bus", "r2", "b"),
                ("z-bus", "r1", "id")
            ]
        );

        let permuted = ResourcesConfig::new(
            vec![secret("a-secret", "v"), secret("z-secret", "v")],
            vec![a_queue, b_queue, z_dlq],
            vec![topic("a-topic"), topic("z-topic")],
            vec![
                SubscriptionConfig::new("a-topic", "a-queue", false).expect("sub"),
                SubscriptionConfig::new("a-topic", "b-queue", false).expect("sub"),
                SubscriptionConfig::new("z-topic", "b-queue", false).expect("sub"),
            ],
            vec![bus("a-bus"), bus("z-bus")],
            vec![
                rule("a-bus", "r1"),
                rule("a-bus", "r2"),
                rule("z-bus", "r1"),
            ],
            vec![
                target(
                    "a-bus",
                    "r2",
                    "a",
                    EventTargetSource::Queue("a-queue".to_string()),
                ),
                target(
                    "a-bus",
                    "r2",
                    "b",
                    EventTargetSource::Queue("a-queue".to_string()),
                ),
                target(
                    "z-bus",
                    "r1",
                    "id",
                    EventTargetSource::Queue("a-queue".to_string()),
                ),
            ],
        )
        .expect("permuted config");
        assert_eq!(config, permuted);

        assert_eq!(
            normalize_env_key("ether/smoke/secret"),
            "ETHER_SMOKE_SECRET"
        );
        assert_eq!(normalize_env_key("app/x"), normalize_env_key("app-x"));
        let collision = ResourcesConfig::new(
            vec![secret("app/x", "a"), secret("app-x", "b")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("env collision");
        let message = collision.to_string();
        assert!(message.contains("APP_X"), "{message}");
        assert!(message.contains("app/x"), "{message}");
        assert!(message.contains("app-x"), "{message}");

        let arn_collision = ResourcesConfig::new(
            vec![secret("foo", "a"), secret("foo_arn", "b")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .expect_err("secret arn collision");
        let message = arn_collision.to_string();
        assert!(message.contains("ETHER_SECRET_FOO_ARN"), "{message}");
        assert!(message.contains("foo"), "{message}");
        assert!(message.contains("foo_arn"), "{message}");
    }

    #[test]
    fn resources_record_event_detail_is_structured_and_never_contains_secret_values() {
        let secret_request = SecretRequest {
            name: "app/secret".to_string(),
            description: Some("desc".to_string()),
            value: "super-secret-value".to_string(),
            local_dummy_credentials: false,
        };
        let secret_instance = SecretInstance {
            name: "app/secret".to_string(),
            arn: "arn:aws:secretsmanager:us-east-1:0:secret:app/secret".to_string(),
            description: Some("desc".to_string()),
            local_dummy_credentials: false,
            status: "available".to_string(),
        };
        let record = ResourcesRecord {
            secrets: vec![SecretRecord::from_instance(
                &secret_request,
                &secret_instance,
            )],
            queues: vec![QueueRecord {
                name: "q".to_string(),
                queue_url: "http://q".to_string(),
                queue_arn: "arn:aws:sqs:us-east-1:0:q".to_string(),
                fifo: false,
                status: "available".to_string(),
            }],
            topics: vec![TopicRecord {
                name: "t".to_string(),
                topic_arn: "arn:aws:sns:us-east-1:0:t".to_string(),
                status: "available".to_string(),
            }],
            subscriptions: vec![SubscriptionRecord {
                topic: "t".to_string(),
                queue: "q".to_string(),
                subscription_arn: "arn:aws:sns:us-east-1:0:t:sub".to_string(),
                raw_message_delivery: true,
                status: "available".to_string(),
            }],
            event_buses: vec![EventBusRecord {
                name: "b".to_string(),
                status: "available".to_string(),
            }],
            event_rules: vec![EventRuleRecord {
                bus: "b".to_string(),
                name: "r".to_string(),
                state: "ENABLED".to_string(),
                status: "available".to_string(),
            }],
            event_targets: vec![EventTargetRecord {
                bus: "b".to_string(),
                rule: "r".to_string(),
                id: "id".to_string(),
                target_arn: "arn:aws:sqs:us-east-1:0:q".to_string(),
                status: "available".to_string(),
            }],
        };
        let detail = record.event_detail_json();
        assert_eq!(
            detail,
            "{\"secrets\":[{\"name\":\"app/secret\",\"arn\":\"arn:aws:secretsmanager:us-east-1:0:secret:app/secret\"}],\"queues\":[{\"name\":\"q\",\"url\":\"http://q\",\"arn\":\"arn:aws:sqs:us-east-1:0:q\"}],\"topics\":[{\"name\":\"t\",\"arn\":\"arn:aws:sns:us-east-1:0:t\"}],\"subscriptions\":[{\"topic\":\"t\",\"queue\":\"q\",\"arn\":\"arn:aws:sns:us-east-1:0:t:sub\"}],\"event_buses\":[{\"name\":\"b\"}],\"event_rules\":[{\"bus\":\"b\",\"name\":\"r\",\"state\":\"ENABLED\"}],\"event_targets\":[{\"bus\":\"b\",\"rule\":\"r\",\"id\":\"id\",\"arn\":\"arn:aws:sqs:us-east-1:0:q\"}]}"
        );
        assert!(!detail.contains("super-secret-value"));
        assert!(!detail.contains("desc"));
        assert!(!record.is_empty());
        assert!(ResourcesRecord::default().is_empty());

        let mut deleted = record.clone();
        deleted.mark_deleted();
        assert!(deleted.secrets.iter().all(|r| r.status == "deleted"));
        assert!(deleted.queues.iter().all(|r| r.status == "deleted"));
        assert!(deleted.event_targets.iter().all(|r| r.status == "deleted"));
        deleted.mark_failed();
        assert!(deleted.secrets.iter().all(|r| r.status == "deleted"));
    }
}
