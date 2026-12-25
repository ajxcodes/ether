#![deny(unused_must_use)]

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("resolve repository root")
}

fn read_repo_file(path: &str) -> String {
    fs::read_to_string(repo_root().join(path))
        .unwrap_or_else(|error| panic!("failed to read {path}: {error}"))
}

fn markdown_fences(markdown: &str, language: &str) -> Vec<String> {
    let opener = format!("```{language}");
    let mut fences = Vec::new();
    let mut current: Option<Vec<&str>> = None;
    for line in markdown.lines() {
        let trimmed = line.trim();
        if let Some(lines) = current.as_mut() {
            if trimmed == "```" {
                fences.push(lines.join("\n"));
                current = None;
            } else {
                lines.push(line);
            }
        } else if trimmed == opener {
            current = Some(Vec::new());
        }
    }
    assert!(current.is_none(), "unclosed {language} markdown fence");
    fences
}

#[test]
fn readme_documents_phase_one_commands_flags_and_json_envelopes() {
    let readme = read_repo_file("README.md");
    let required_tokens = [
        "doctor",
        "init",
        "up",
        "down",
        "status",
        "prune",
        "--json",
        "--worktree",
        "--force",
        "--all",
        "--sandbox",
        "ok",
        "command",
        "sandbox_id",
        "timestamp",
        "data",
        "error",
        // doctor data fields
        "edition",
        "engine",
        "version",
        "socket_path",
        "rootless",
        "arch",
        "os",
        "warnings",
        // init data fields
        "manifest",
        "gitignore",
        "manifest_written",
        "gitignore_updated",
        // up data fields
        "worktree",
        "manifest_source",
        "container_id",
        "container_name",
        "network_name",
        "endpoint_url",
        "port",
        "seeded_buckets",
        "seeded_tables",
        "env",
        "AWS_ENDPOINT_URL",
        "AWS_DEFAULT_REGION",
        "AWS_REGION",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "ETHER_SANDBOX_ID",
        // status data fields
        "container_running",
        "container_state",
        "health",
        "uptime_seconds",
        "ports",
        "container_port",
        "host_port",
        // down data fields
        // prune data fields
        "removed_sandboxes",
        "removed_networks",
        // stable error codes
        "invalid_sandbox_id",
        "invalid_manifest",
        "manifest_read",
        "manifest_parse",
        "runtime",
        "state",
        "event",
        "socket",
        "port_conflict",
        "socket_permission_denied",
        "not_implemented",
        "workspace",
        // .ether.toml reference
        ".ether.toml",
        "[sandbox]",
        "name",
        "airgap",
        "startup_timeout_ms",
        "[cloud.ministack]",
        "enabled",
        "image",
        "services",
        "init_buckets",
        "init_tables",
        "[services.postgres]",
        "database",
        "user",
        "[services.redis]",
        "[sink]",
        "webhook_url",
        "smtp_host",
        "smtp_port",
        "smtp_from",
        "smtp_to",
        "1..=65535",
        "ASCII lowercase",
        "duplicates",
        "unknown",
        // runtime state and event kinds
        ".ether/sandboxes/<sandbox-id>.json",
        ".ether/sandboxes/<sandbox-id>.events.jsonl",
        "SANDBOX_INITIALIZED",
        "IMAGE_VERIFIED",
        "CONTAINER_STARTED",
        "HEALTHCHECK_PASSED",
        "SEED_COMPLETED",
        "SANDBOX_STOPPED",
        "SANDBOX_PRUNED",
        "SANDBOX_ERROR",
        "ETHER_CONTAINER_SOCKET",
        "DOCKER_HOST",
        // consumers, editions, version
        "codeloop",
        "#100",
        "codedeck",
        "#18",
        "src-tauri",
        "ether-core",
        "oss",
        "pro",
        "0.1.5",
    ];
    for token in required_tokens {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
    for excluded in ["TODO", "TBD", "..."] {
        assert!(
            !readme.contains(excluded),
            "README.md must not contain placeholder {excluded:?}"
        );
    }
}

#[test]
fn readme_documents_ministack_nested_configuration_and_env() {
    let readme = read_repo_file("README.md");
    for token in [
        "nested_containers",
        "full_image",
        "rds_base_port",
        "elasticache_base_port",
        "opensearch_base_port",
        "opensearch_dataplane",
        "opensearch_dashboards",
        "lambda_executor",
        "lambda_strict",
        "elasticache_cluster_mode_real",
        "ministack_rds_public_endpoint",
        "ministackorg/ministack:full",
        "DOCKER_HOST",
        "DOCKER_NETWORK",
        "MINISTACK_HOSTNAME",
        "SERVICES",
        "/var/run/docker.sock",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
}

#[test]
fn readme_json_and_toml_examples_parse_with_runtime_contracts() {
    let readme = read_repo_file("README.md");
    let json_fences = markdown_fences(&readme, "json");
    assert!(
        !json_fences.is_empty(),
        "README.md must contain json fences"
    );
    for (index, fence) in json_fences.iter().enumerate() {
        let value: serde_json::Value = serde_json::from_str(fence)
            .unwrap_or_else(|error| panic!("json fence {index} is invalid: {error}\n{fence}"));
        assert!(
            value.is_object(),
            "json fence {index} must be an object: {fence}"
        );
    }

    let toml_fences = markdown_fences(&readme, "toml");
    assert!(
        !toml_fences.is_empty(),
        "README.md must contain toml fences"
    );
    let temp_dir = std::env::temp_dir();
    let default_services: Vec<String> = ether_core::DEFAULT_MINISTACK_SERVICES
        .iter()
        .map(|service| (*service).to_string())
        .collect();
    let mut saw_default_manifest = false;
    for (index, fence) in toml_fences.iter().enumerate() {
        assert!(
            fence.contains("[sandbox]"),
            "toml fence {index} must be a complete manifest with [sandbox]:\n{fence}"
        );
        let scratch = temp_dir.join(format!(
            "ether-docs-contract-{}-{index}.toml",
            std::process::id()
        ));
        fs::write(&scratch, fence).expect("write toml scratch manifest");
        let loaded = ether_core::FileManifestLoader::load_ether_manifest(&scratch);
        let _ = fs::remove_file(&scratch);
        let manifest = loaded.unwrap_or_else(|error| {
            panic!("toml fence {index} failed manifest parsing: {error}\n{fence}")
        });
        if manifest.sandbox().name() == "ether"
            && manifest.ministack().port() == 4566
            && manifest.ministack().services() == default_services.as_slice()
        {
            saw_default_manifest = true;
        }
    }
    assert!(
        saw_default_manifest,
        "at least one README manifest must document default name \"ether\", port 4566, and default services"
    );
}

#[test]
fn architecture_documents_ether_core_codedeck_src_tauri_integration() {
    let architecture = read_repo_file("ARCHITECTURE.md");
    for token in [
        "ether-core",
        "ether-cli",
        "domain",
        "ports",
        "application",
        "infrastructure",
        "contract",
        "codedeck",
        "src-tauri",
        "oss",
        "pro",
        "tokio",
        "EtherCliResponse",
        "SandboxEnvBindings",
        "FileManifestLoader",
        "diagnose_runtime",
        "detect_container_runtime",
        "DoctorUseCase",
        "UpUseCase",
        "StatusUseCase",
        "DownUseCase",
        "PruneUseCase",
        "EtherManifest",
        "FileSandboxStateRepository",
        "JsonlSandboxEventSink",
        "HttpMinistackClient",
        "SystemClock",
        "0.1.5",
    ] {
        assert!(
            architecture.contains(token),
            "ARCHITECTURE.md must contain {token:?}"
        );
    }
}

#[test]
fn readme_documents_rds_postgres_mysql_pgvector_and_redaction() {
    let readme = read_repo_file("README.md");
    for token in [
        "[services.postgres]",
        "engine_version",
        "instance_class",
        "allocated_storage",
        "password",
        "instance_identifier",
        "init_sql",
        "extensions",
        "vector",
        "pgvector",
        "full_image",
        "DATABASE_URL",
        "PGHOST",
        "PGPORT",
        "PGUSER",
        "PGPASSWORD",
        "PGDATABASE",
        "MYSQL_HOST",
        "MYSQL_TCP_PORT",
        "MYSQL_USER",
        "MYSQL_PASSWORD",
        "MYSQL_DATABASE",
        "CreateDBInstance",
        "DescribeDBInstances",
        "DeleteDBInstance",
        "ExecuteStatement",
        "<redacted>",
        "MINISTACK_RDS_PUBLIC_ENDPOINT",
        "RDS_BASE_PORT",
        "supported subset",
        "mysql",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
}

#[test]
fn readme_documents_elasticache_redis_valkey_memcached_and_redaction() {
    let readme = read_repo_file("README.md");
    for token in [
        "[services.redis]",
        "[services.memcached]",
        "valkey",
        "memcached",
        "node_type",
        "cache.t3.micro",
        "engine_version",
        "auth_token",
        "transit_encryption_enabled",
        "cluster_mode",
        "num_node_groups",
        "replicas_per_node_group",
        "num_cache_nodes",
        "REDIS_URL",
        "REDIS_HOST",
        "REDIS_PORT",
        "REDIS_PASSWORD",
        "REDIS_TLS",
        "MEMCACHED_SERVERS",
        "MEMCACHED_HOST",
        "MEMCACHED_PORT",
        "CreateCacheCluster",
        "DescribeCacheClusters",
        "DeleteCacheCluster",
        "CreateReplicationGroup",
        "DescribeReplicationGroups",
        "DeleteReplicationGroup",
        "ELASTICACHE_BASE_PORT",
        "ELASTICACHE_CLUSTER_MODE_REAL",
        "removed_cache_instances",
        "<redacted>",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
}

#[test]
fn readme_documents_messaging_resources_and_redaction() {
    let readme = read_repo_file("README.md");
    for token in [
        "[[secrets]]",
        "[[queues]]",
        "[[topics]]",
        "[[subscriptions]]",
        "[[event_buses]]",
        "[[event_rules]]",
        "[[event_targets]]",
        "value_env",
        "dead_letter_queue",
        "max_receive_count",
        "content_based_deduplication",
        "visibility_timeout_seconds",
        "event_pattern",
        "raw_message_delivery",
        "CreateSecret",
        "PutSecretValue",
        "DescribeSecret",
        "DeleteSecret",
        "CreateQueue",
        "GetQueueUrl",
        "GetQueueAttributes",
        "DeleteQueue",
        "CreateTopic",
        "Subscribe",
        "Unsubscribe",
        "DeleteTopic",
        "CreateEventBus",
        "PutRule",
        "PutTargets",
        "RemoveTargets",
        "DeleteRule",
        "DeleteEventBus",
        "ETHER_SECRET_",
        "ETHER_QUEUE_",
        "ETHER_TOPIC_",
        "ETHER_EVENT_BUS_",
        "<redacted>",
        "RESOURCES_PROVISIONED",
        "RESOURCES_CLEANED",
        "removed_secrets",
        "removed_queues",
        "removed_topics",
        "removed_subscriptions",
        "removed_event_buses",
        "removed_event_rules",
        "removed_event_targets",
        "secretsmanager",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
}

#[test]
fn readme_documents_ecs_configuration_operations_and_lifecycle() {
    let readme = read_repo_file("README.md");
    for token in [
        "[services.ecs]",
        "task_definitions",
        "cluster_name",
        "subnets",
        "security_groups",
        "desired_count",
        "launch",
        "network_mode",
        "awsvpc",
        "essential",
        "health_check",
        "command",
        "env",
        "secrets",
        "valueFrom",
        "CreateCluster",
        "DescribeClusters",
        "DeleteCluster",
        "RegisterTaskDefinition",
        "DescribeTaskDefinition",
        "DeregisterTaskDefinition",
        "CreateService",
        "DescribeServices",
        "UpdateService",
        "DeleteService",
        "RunTask",
        "DescribeTasks",
        "ListTasks",
        "StopTask",
        "ECS_CLUSTER",
        "ECS_CLUSTER_ARN",
        "ECS_TASK_DEFINITION_",
        "ECS_SERVICE_",
        "ECS_TASK_",
        "ECS_SERVICE_URL_",
        "ECS_PROVISIONED",
        "ECS_CLEANED",
        "removed_ecs_clusters",
        "removed_ecs_services",
        "removed_ecs_tasks",
        "removed_ecs_task_definitions",
        "ministack.instance",
        "ministack-ecs-",
        "DOCKER_NETWORK",
        "ether-net-",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
    assert!(!readme.contains("TODO"), "README.md must not contain TODO");
    assert!(!readme.contains("TBD"), "README.md must not contain TBD");
    assert!(!readme.contains("..."), "README.md must not contain ...");
}

#[test]
fn readme_documents_opensearch_api_gateway_and_lambda_docker_execution() {
    let readme = read_repo_file("README.md");
    for token in [
        "[services.opensearch]",
        "CreateDomain",
        "DescribeDomain",
        "DeleteDomain",
        "_cluster/health",
        "OPENSEARCH_ENDPOINT",
        "OPENSEARCH_DASHBOARDS_URL",
        "[services.api_gateway]",
        "CreateApi",
        "CreateIntegration",
        "CreateRoute",
        "CreateStage",
        "ms-custom-id",
        "API_BASE_URL",
        "[services.lambda]",
        "CreateFunction",
        "DeleteFunction",
        "LAMBDA_EXECUTOR",
        "LAMBDA_STRICT",
        "LAMBDA_",
        "OPENSEARCH_PROVISIONED",
        "API_GATEWAY_PROVISIONED",
        "LAMBDA_PROVISIONED",
        "removed_opensearch_domains",
        "removed_api_gateway_apis",
        "removed_lambda_functions",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }
    assert!(!readme.contains("TODO"), "README.md must not contain TODO");
    assert!(!readme.contains("TBD"), "README.md must not contain TBD");
    assert!(!readme.contains("..."), "README.md must not contain ...");
}

#[test]
fn readme_and_architecture_document_cleanup_events_fullstack_fixture_and_codeloop_hooks() {
    let readme = read_repo_file("README.md");
    assert!(readme.contains("Current version: **0.1.5**"));
    for token in [
        "DATABASE_PROVISIONED",
        "CACHE_PROVISIONED",
        "DATABASE_CLEANED",
        "CACHE_CLEANED",
        "NESTED_CLEANUP_VERIFIED",
        "reaper",
        "volume",
        "externally killed",
        "MiniStack crash",
        "ether.managed=true",
        "ministack.instance",
        "unrelated user",
        "examples/fullstack-smoke/",
        "scripts/smoke-fullstack.sh",
        "scripts/smoke-cleanup-recovery.sh",
        "docs/codeloop-smoke-hooks.md",
        "ether up --json",
        "codeloop",
        "codedeck",
        "rootless Podman",
        "RDS_BASE_PORT",
        "ELASTICACHE_BASE_PORT",
        "OPENSEARCH_BASE_PORT",
        "OPENSEARCH_DASHBOARDS_BASE_PORT",
        "DOCKER_NETWORK",
        "MINISTACK_HOSTNAME",
        "[sink]",
        "[services.api_gateway]",
        "[services.lambda]",
        "[services.opensearch]",
        "[services.ecs]",
        "[services.memcached]",
    ] {
        assert!(readme.contains(token), "README.md must contain {token:?}");
    }

    let architecture = read_repo_file("ARCHITECTURE.md");
    for token in [
        "0.1.5",
        "application::nested_cleanup",
        "list_networks",
        "list_volumes",
        "remove_volume",
        "verify_nested_cleanup_after_ministack_stop",
        "NESTED_CLEANUP_VERIFIED",
        "redaction",
        "examples/fullstack-smoke/",
        "docs/codeloop-smoke-hooks.md",
        "fullstack-smoke",
        "ContainerRuntime",
        "ether.managed=true",
        "ministack.instance",
    ] {
        assert!(
            architecture.contains(token),
            "ARCHITECTURE.md must contain {token:?}"
        );
    }

    let hooks = read_repo_file("docs/codeloop-smoke-hooks.md");
    for token in [
        "ether up --json",
        "smoke-fullstack.sh",
        "smoke-cleanup-recovery.sh",
        "examples/fullstack-smoke/",
        "--worktree",
        "codedeck",
        "prune --all --json",
        "ether down --json",
        "data.env",
        "removed_*",
        "ministack.instance",
        "ether.sandbox",
        "coverage",
    ] {
        assert!(
            hooks.contains(token),
            "docs/codeloop-smoke-hooks.md must contain {token:?}"
        );
    }

    for (index, fence) in markdown_fences(&readme, "json").iter().enumerate() {
        let value: serde_json::Value = serde_json::from_str(fence)
            .unwrap_or_else(|error| panic!("json fence {index} is invalid: {error}"));
        assert!(value.is_object(), "json fence {index} must be an object");
    }
    let temp_dir = std::env::temp_dir();
    for (index, fence) in markdown_fences(&readme, "toml").iter().enumerate() {
        assert!(
            fence.contains("[sandbox]"),
            "toml fence {index} must start with [sandbox]"
        );
        let scratch = temp_dir.join(format!(
            "ether-docs-cleanup-contract-{}-{index}.toml",
            std::process::id()
        ));
        fs::write(&scratch, fence).expect("write toml scratch manifest");
        let loaded = ether_core::FileManifestLoader::load_ether_manifest(&scratch);
        let _ = fs::remove_file(&scratch);
        assert!(
            loaded.is_ok(),
            "toml fence {index} failed manifest parsing: {loaded:?}"
        );
    }
}
