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

#[test]
fn repository_ci_and_codeloop_config_enforce_quality_gates() {
    let config = read_repo_file(".codeloop/config.json");
    let parsed: serde_json::Value =
        serde_json::from_str(&config).expect("valid .codeloop/config.json");
    let gates = parsed["verification"]["gates"]
        .as_array()
        .expect("verification gates array");
    let commands: Vec<&str> = gates
        .iter()
        .map(|gate| gate["command"].as_str().expect("gate command"))
        .collect();
    for required in [
        "cargo fmt --all -- --check",
        "cargo clippy --workspace --all-targets -- -D warnings",
        "cargo test --workspace",
        "bash scripts/smoke-cli.sh oss",
        "bash scripts/smoke-cli.sh pro",
    ] {
        assert!(
            commands.contains(&required),
            "missing required quality gate: {required}"
        );
    }

    let legacy_path = repo_root().join(".agyloop.json");
    let metadata = fs::symlink_metadata(&legacy_path).expect("legacy config exists");
    assert!(
        metadata.file_type().is_symlink(),
        ".agyloop.json must be a symlink"
    );
    let legacy = read_repo_file(".agyloop.json");
    assert_eq!(
        legacy, config,
        ".agyloop.json must match .codeloop/config.json"
    );

    let ci = read_repo_file(".github/workflows/ci.yml");
    for token in [
        "rhysd/actionlint@v1.7.12",
        "ajxcodes/auto-tag",
        "Resolve release version from Cargo.toml",
        "package-json: '.auto-tag-version.json'",
        "create-release: 'true'",
        "$MAJOR_TAG",
        "${MAJOR_TAG}.x",
        "latest",
        "'phase/**'",
        "'feature/**'",
        "scripts/smoke-cli.sh",
        "CLI Smoke",
    ] {
        assert!(ci.contains(token), "ci.yml must contain {token:?}");
    }

    let critique = read_repo_file(".github/workflows/critique.yml");
    for token in [
        "ajxcodes/critique",
        "standards_path: '.github/critique.md'",
        "update_pr_description",
        "post_inline_comments",
        "post_summary_comment",
        "opened",
        "synchronize",
        "reopened",
        "ready_for_review",
    ] {
        assert!(
            critique.contains(token),
            "critique.yml must contain {token:?}"
        );
    }
}

#[test]
fn repository_ci_runs_container_smoke() {
    let ci = read_repo_file(".github/workflows/ci.yml");
    assert!(
        ci.contains("container-smoke"),
        "ci.yml must define container-smoke"
    );
    assert!(
        ci.contains("scripts/smoke-container.sh"),
        "ci.yml must invoke scripts/smoke-container.sh"
    );
    let tag_section = ci
        .split_once("\n  tag:")
        .map(|(_, section)| section)
        .expect("ci.yml must define tag job");
    assert!(
        tag_section.contains("container-smoke"),
        "tag.needs must list container-smoke: {tag_section}"
    );

    let script = read_repo_file("scripts/smoke-container.sh");
    assert!(script.contains("ETHER_REQUIRE_DOCKER"));
    assert!(script.contains("prune --all"));
}

#[test]
fn openssl_guard_covers_oss_and_pro_feature_sets() {
    let script = read_repo_file("scripts/check-no-openssl.sh");
    assert!(
        script.contains("for feature in oss pro"),
        "check-no-openssl.sh must loop over both feature sets: {script}"
    );
    assert!(
        script.contains("--no-default-features --features"),
        "check-no-openssl.sh must resolve each feature set explicitly: {script}"
    );
}

#[test]
fn e2e_container_smoke_covers_s3_roundtrip_and_event_sequence() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "s3-smoke.py",
        "AWS_ENDPOINT_URL",
        ".ether/sandboxes/default.events.jsonl",
        "prune --all",
        "SANDBOX_INITIALIZED",
        "IMAGE_VERIFIED",
        "CONTAINER_STARTED",
        "HEALTHCHECK_PASSED",
        "SEED_COMPLETED",
        "SANDBOX_STOPPED",
        "SANDBOX_PRUNED",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
    assert!(
        repo_root().join("scripts/s3-smoke.py").is_file(),
        "scripts/s3-smoke.py must exist"
    );
    let s3_smoke = read_repo_file("scripts/s3-smoke.py");
    for token in ["SigV4", "HMAC", "SHA-256", "PUT", "GET"] {
        assert!(
            s3_smoke.contains(token),
            "scripts/s3-smoke.py must contain {token:?}"
        );
    }
}

#[test]
fn container_smoke_verifies_nested_socket_mount_env_and_daemon_reachability() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "/var/run/docker.sock",
        "DOCKER_NETWORK",
        "MINISTACK_HOSTNAME",
        "SERVICES",
        "DOCKER_HOST",
        "docker inspect",
        "_ping",
        "nested",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
}

#[test]
fn release_version_and_v0_1_0_tag_contract() {
    let cargo = read_repo_file("Cargo.toml");
    let workspace_package = cargo
        .split_once("[workspace.package]")
        .map(|(_, section)| section)
        .expect("Cargo.toml must define [workspace.package]");
    let workspace_package = workspace_package
        .split_once("\n[")
        .map(|(section, _)| section)
        .unwrap_or(workspace_package);
    assert!(
        workspace_package
            .lines()
            .any(|line| line.trim() == "version = \"0.1.5\""),
        "workspace package version must be 0.1.5: {workspace_package}"
    );

    for manifest_path in [
        "crates/ether-core/Cargo.toml",
        "crates/ether-cli/Cargo.toml",
    ] {
        let manifest = read_repo_file(manifest_path);
        assert!(
            manifest.contains("version.workspace = true"),
            "{manifest_path} must inherit the workspace version"
        );
    }

    let lock = read_repo_file("Cargo.lock");
    for crate_name in ["ether-cli", "ether-core"] {
        let expected = format!("name = \"{crate_name}\"\nversion = \"0.1.5\"");
        assert!(
            lock.contains(&expected),
            "Cargo.lock must pin {crate_name} to 0.1.5"
        );
    }

    let phase: serde_json::Value =
        serde_json::from_str(&read_repo_file(".codeloop/phases/phase-1.json"))
            .expect("valid .codeloop/phases/phase-1.json");
    assert_eq!(phase["collectorBranch"], "phase/1-core-scaffold");
    assert_eq!(phase["baseBranch"], "main");
    assert_eq!(phase["release"]["targetVersion"], "0.1.0");
    assert_eq!(phase["release"]["tagPrefix"], "v");
    assert_eq!(phase["release"]["tagPolicy"], "required");

    let ci = read_repo_file(".github/workflows/ci.yml");
    let tag_section = ci
        .split_once("\n  tag:")
        .map(|(_, section)| section)
        .expect("ci.yml must define tag job");
    for token in [
        "needs: [lint, test, smoke, container-smoke, fullstack-smoke]",
        "github.ref == 'refs/heads/main'",
        "ajxcodes/auto-tag",
        "create-release: 'true'",
        "package-json: '.auto-tag-version.json'",
        "Resolve release version from Cargo.toml",
        "Cargo.toml",
        "json.dumps({\"version\": version})",
    ] {
        assert!(
            tag_section.contains(token),
            "tag job must contain {token:?}: {tag_section}"
        );
    }
    for job in [
        "lint",
        "test",
        "smoke",
        "container-smoke",
        "fullstack-smoke",
    ] {
        assert!(
            tag_section.contains(job),
            "tag.needs must include {job}: {tag_section}"
        );
    }
}

#[test]
fn container_smoke_covers_rds_postgres_pgvector_and_orphan_cleanup() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "services.postgres",
        "DATABASE_URL",
        "pg-smoke.py",
        "extensions",
        "full_image",
        "vector",
        "init_sql",
        "removed_rds_instances",
        "ETHER_SMOKE_FULL_IMAGE",
        "RDS_BASE_PORT",
        "DOCKER_NETWORK",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
    let pg_smoke = read_repo_file("scripts/pg-smoke.py");
    for token in [
        "StartupMessage",
        "SCRAM-SHA-256",
        "md5",
        "SELECT",
        "DataRow",
    ] {
        assert!(
            pg_smoke.contains(token),
            "scripts/pg-smoke.py must contain {token:?}"
        );
    }
    let ci = read_repo_file(".github/workflows/ci.yml");
    let container_smoke = ci
        .split_once("  container-smoke:")
        .map(|(_, section)| section)
        .expect("ci.yml must define container-smoke job");
    let container_smoke = container_smoke
        .split_once("\n  tag:")
        .map(|(section, _)| section)
        .unwrap_or(container_smoke);
    assert!(
        container_smoke.contains("ETHER_SMOKE_FULL_IMAGE"),
        "container-smoke job must set ETHER_SMOKE_FULL_IMAGE: {container_smoke}"
    );
}

#[test]
fn container_smoke_covers_elasticache_redis_valkey_memcached_and_orphan_cleanup() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "services.redis",
        "services.memcached",
        "REDIS_URL",
        "MEMCACHED_SERVERS",
        "redis-smoke.py",
        "memcached-smoke.py",
        "ELASTICACHE_BASE_PORT",
        "ELASTICACHE_CLUSTER_MODE_REAL",
        "DOCKER_NETWORK",
        "removed_cache_instances",
        "ministack-elasticache",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
    assert!(
        repo_root().join("scripts/redis-smoke.py").is_file(),
        "scripts/redis-smoke.py must exist"
    );
    let redis_smoke = read_repo_file("scripts/redis-smoke.py");
    for token in ["RESP", "SET", "GET"] {
        assert!(
            redis_smoke.contains(token),
            "scripts/redis-smoke.py must contain {token:?}"
        );
    }
    assert!(
        repo_root().join("scripts/memcached-smoke.py").is_file(),
        "scripts/memcached-smoke.py must exist"
    );
    let memcached_smoke = read_repo_file("scripts/memcached-smoke.py");
    for token in ["STORED", "VALUE", "END", "set", "get"] {
        assert!(
            memcached_smoke.contains(token),
            "scripts/memcached-smoke.py must contain {token:?}"
        );
    }
}

#[test]
fn container_smoke_covers_messaging_resources_and_orphan_cleanup() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "[[secrets]]",
        "[[queues]]",
        "[[topics]]",
        "[[subscriptions]]",
        "[[event_buses]]",
        "[[event_rules]]",
        "[[event_targets]]",
        "messaging-smoke.py",
        "ETHER_SECRET_",
        "ETHER_QUEUE_",
        "ETHER_TOPIC_",
        "ETHER_EVENT_BUS_",
        "RESOURCES_PROVISIONED",
        "RESOURCES_CLEANED",
        "removed_secrets",
        "removed_queues",
        "removed_topics",
        "removed_event_buses",
        "orphaned messaging smoke container remains",
        "orphaned messaging smoke network remains",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
    assert!(
        repo_root().join("scripts/messaging-smoke.py").is_file(),
        "scripts/messaging-smoke.py must exist"
    );
    let messaging_smoke = read_repo_file("scripts/messaging-smoke.py");
    for token in [
        "AWS4-HMAC-SHA256",
        "HMAC",
        "SHA-256",
        "GetSecretValue",
        "SendMessage",
        "ReceiveMessage",
        "Publish",
        "PutEvents",
        "SQS",
        "SNS",
        "EventBridge",
    ] {
        assert!(
            messaging_smoke.contains(token),
            "scripts/messaging-smoke.py must contain {token:?}"
        );
    }
}

#[test]
fn container_smoke_covers_ecs_provisioning_and_orphan_cleanup() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "[services.ecs]",
        "task_definitions",
        "ECS_SANDBOX",
        "ECS_CLUSTER",
        "ECS_TASK_DEFINITION_",
        "ECS_SERVICE_",
        "ECS_SERVICE_URL_",
        "ECS_TASK_",
        "ECS_PROVISIONED",
        "ECS_CLEANED",
        "removed_ecs_clusters",
        "removed_ecs_services",
        "removed_ecs_tasks",
        "removed_ecs_task_definitions",
        "ministack-ecs-",
        "com.amazonaws.ecs.task-arn",
        "com.amazonaws.ecs.cluster",
        "ministack.instance",
        "DOCKER_NETWORK",
        "redis-smoke.py",
        "orphaned ecs smoke container remains",
        "orphaned ecs smoke network remains",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
    assert!(script.contains("$ECS_SANDBOX"));
}

#[test]
fn container_smoke_covers_opensearch_api_gateway_and_lambda_docker_execution() {
    let script = read_repo_file("scripts/smoke-container.sh");
    for token in [
        "[services.opensearch]",
        "_cluster/health",
        "opensearch-smoke.py",
        "[services.api_gateway]",
        "[services.lambda]",
        "API_BASE_URL",
        "LAMBDA_EXECUTOR",
        "LAMBDA_STRICT",
        "ministack-opensearch",
        "ministack=lambda",
        "removed_opensearch_domains",
        "removed_api_gateway_apis",
        "removed_lambda_functions",
        "orphaned OpenSearch smoke container remains",
        "orphaned Lambda smoke container remains",
    ] {
        assert!(
            script.contains(token),
            "scripts/smoke-container.sh must contain {token:?}"
        );
    }
    assert!(
        repo_root().join("scripts/opensearch-smoke.py").is_file(),
        "scripts/opensearch-smoke.py must exist"
    );
    let opensearch_smoke = read_repo_file("scripts/opensearch-smoke.py");
    for token in [
        "_cluster/health",
        "PUT",
        "refresh=true",
        "_search",
        "urllib.request",
    ] {
        assert!(
            opensearch_smoke.contains(token),
            "scripts/opensearch-smoke.py must contain {token:?}"
        );
    }
    assert!(
        repo_root().join("scripts/lambda-apigw-smoke.py").is_file(),
        "scripts/lambda-apigw-smoke.py must exist"
    );
    let lambda_smoke = read_repo_file("scripts/lambda-apigw-smoke.py");
    for token in [
        "invocations",
        "X-Amz-Invocation-Type",
        "RequestResponse",
        "X-Amz-Function-Error",
        "base_url",
        "API_BASE_URL",
        "urllib.request",
    ] {
        assert!(
            lambda_smoke.contains(token),
            "scripts/lambda-apigw-smoke.py must contain {token:?}"
        );
    }
}

#[test]
fn ci_runs_fullstack_smoke_and_gates_tag_release_on_all_smoke_jobs() {
    let ci = read_repo_file(".github/workflows/ci.yml");
    for token in [
        "fullstack-smoke",
        "scripts/smoke-fullstack.sh",
        "scripts/smoke-cleanup-recovery.sh",
        "pull_request:",
        "branches: [main, 'phase/**', 'feature/**']",
        "ETHER_REQUIRE_DOCKER: \"1\"",
    ] {
        assert!(ci.contains(token), "ci.yml must contain {token:?}");
    }
    let tag_section = ci
        .split_once("\n  tag:")
        .map(|(_, section)| section)
        .expect("ci.yml must define tag job");
    assert!(
        tag_section.contains("needs: [lint, test, smoke, container-smoke, fullstack-smoke]"),
        "tag.needs must include fullstack-smoke and existing jobs: {tag_section}"
    );
    for job in [
        "lint",
        "test",
        "smoke",
        "container-smoke",
        "fullstack-smoke",
    ] {
        assert!(
            tag_section.contains(job),
            "tag.needs must include {job}: {tag_section}"
        );
    }
}

#[test]
fn fullstack_smoke_fixture_and_scripts_cover_full_service_matrix_and_orphan_cleanup() {
    for path in [
        "examples/fullstack-smoke/.ether.toml",
        "examples/fullstack-smoke/README.md",
        "examples/fullstack-smoke/migrations/001_init.sql",
        "examples/fullstack-smoke/app/clients.py",
        "examples/fullstack-smoke/app/api.py",
        "examples/fullstack-smoke/app/worker.py",
        "examples/fullstack-smoke/app/run_smoke.py",
        "examples/fullstack-smoke/web/index.html",
        "scripts/smoke-fullstack.sh",
        "scripts/smoke-cleanup-recovery.sh",
        "docs/codeloop-smoke-hooks.md",
    ] {
        assert!(
            repo_root().join(path).is_file(),
            "{path} must exist as a tracked fullstack smoke artifact"
        );
    }

    let manifest_text = read_repo_file("examples/fullstack-smoke/.ether.toml");
    let manifest = ether_core::FileManifestLoader::load_ether_manifest(
        repo_root().join("examples/fullstack-smoke/.ether.toml"),
    )
    .expect("fullstack fixture manifest must parse with FileManifestLoader");
    assert_eq!(manifest.sandbox().name(), "fullstack");
    assert!(manifest.services().postgres().is_some());
    assert!(manifest.services().redis().is_some());
    assert!(manifest.services().memcached().is_some());
    assert!(manifest.services().opensearch().is_some());
    assert!(manifest.services().lambda().is_some());
    assert!(manifest.services().api_gateway().is_some());
    assert!(manifest.services().ecs().is_some());
    for token in [
        "[services.postgres]",
        "[services.redis]",
        "[services.memcached]",
        "[[secrets]]",
        "[[queues]]",
        "[[topics]]",
        "[[event_buses]]",
        "fullstack-fifo.fifo",
        "fullstack-search",
        "fullstack-api",
        "api_gateway",
        "ether-fullstack",
        "18090",
    ] {
        assert!(
            manifest_text.contains(token),
            "fullstack fixture manifest must contain {token:?}"
        );
    }

    let sql = read_repo_file("examples/fullstack-smoke/migrations/001_init.sql");
    for token in [
        "CREATE TABLE IF NOT EXISTS",
        "items",
        "processed_jobs",
        "ON CONFLICT",
    ] {
        assert!(sql.contains(token), "migration must contain {token:?}");
    }

    let clients = read_repo_file("examples/fullstack-smoke/app/clients.py");
    for token in [
        "secretsmanager",
        "GetSecretValue",
        "SendMessage",
        "ReceiveMessage",
        "DeleteMessage",
        "Publish",
        "PutEvents",
        "AWS4-HMAC-SHA256",
        "SCRAM-SHA-256",
        "RespConnection",
        "MemcachedConnection",
        "s3_put_object",
        "s3_get_object",
        "SQS",
        "SNS",
        "EventBridge",
    ] {
        assert!(clients.contains(token), "clients.py must contain {token:?}");
    }

    let run_smoke = read_repo_file("examples/fullstack-smoke/app/run_smoke.py");
    for token in [
        "fullstack smoke ok",
        "apply_migrations",
        "check_redis",
        "check_memcached",
        "check_secrets",
        "check_s3",
        "check_sqs_fifo",
        "check_sns",
        "check_eventbridge",
        "check_worker",
        "check_api_and_lambda",
        "check_ecs",
        "OPENSEARCH_ENDPOINT",
        "API_BASE_URL",
        "ECS_SERVICE_URL_CACHE",
    ] {
        assert!(
            run_smoke.contains(token),
            "run_smoke.py must contain {token:?}"
        );
    }

    let fullstack_script = read_repo_file("scripts/smoke-fullstack.sh");
    for token in [
        "ETHER_REQUIRE_DOCKER",
        "examples/fullstack-smoke",
        "ether up --json",
        "up.json",
        "app/run_smoke.py",
        "down --json",
        "prune --all --json",
        "removed_sandboxes",
        "removed_rds_instances",
        "removed_cache_instances",
        "removed_secrets",
        "removed_ecs_clusters",
        "removed_opensearch_domains",
        "removed_api_gateway_apis",
        "removed_lambda_functions",
        "fullstack smoke ok",
        "orphaned",
        "container",
        "network",
        "volume",
        "ether.managed=true",
        "ministack.instance=fullstack:4566",
        "custom-fullstack-smoke-secret",
    ] {
        assert!(
            fullstack_script.contains(token),
            "scripts/smoke-fullstack.sh must contain {token:?}"
        );
    }
}

#[test]
fn phase_one_five_release_contract_targets_v0_1_5() {
    let cargo = read_repo_file("Cargo.toml");
    let workspace_package = cargo
        .split_once("[workspace.package]")
        .map(|(_, section)| section)
        .expect("Cargo.toml must define [workspace.package]");
    let workspace_package = workspace_package
        .split_once("\n[")
        .map(|(section, _)| section)
        .unwrap_or(workspace_package);
    assert!(workspace_package
        .lines()
        .any(|line| line.trim() == "version = \"0.1.5\""));

    let lock = read_repo_file("Cargo.lock");
    for crate_name in ["ether-cli", "ether-core"] {
        let expected = format!("name = \"{crate_name}\"\nversion = \"0.1.5\"");
        assert!(
            lock.contains(&expected),
            "Cargo.lock must pin {crate_name} to 0.1.5"
        );
    }

    let smoke_cli = read_repo_file("scripts/smoke-cli.sh");
    assert!(
        smoke_cli.contains("test \"$version\" = \"ether 0.1.5\""),
        "smoke-cli.sh must expect ether 0.1.5"
    );
    let readme = read_repo_file("README.md");
    assert!(readme.contains("Current version: **0.1.5**"));
    let architecture = read_repo_file("ARCHITECTURE.md");
    assert!(architecture.contains("Workspace version is `0.1.5`"));
    assert!(architecture.contains("publish `v0.1.5`"));

    let phase: serde_json::Value =
        serde_json::from_str(&read_repo_file(".codeloop/phases/phase-1-5.json"))
            .expect("valid .codeloop/phases/phase-1-5.json");
    assert_eq!(phase["collectorBranch"], "phase/1-5-service-mesh");
    assert_eq!(phase["baseBranch"], "main");
    assert_eq!(phase["release"]["targetVersion"], "0.1.5");
    assert_eq!(phase["release"]["tagPrefix"], "v");
    assert_eq!(phase["release"]["tagPolicy"], "required");

    let ci = read_repo_file(".github/workflows/ci.yml");
    let tag_section = ci
        .split_once("\n  tag:")
        .map(|(_, section)| section)
        .expect("ci.yml must define tag job");
    for job in [
        "lint",
        "test",
        "smoke",
        "container-smoke",
        "fullstack-smoke",
    ] {
        assert!(
            tag_section.contains(job),
            "tag.needs must include {job}: {tag_section}"
        );
    }
}

#[test]
fn container_smoke_asserts_zero_orphaned_volumes_and_preserves_managed_label_pruning() {
    for path in [
        "scripts/smoke-container.sh",
        "scripts/smoke-cleanup-recovery.sh",
    ] {
        let script = read_repo_file(path);
        for token in [
            "ether.managed=true",
            "ministack.instance",
            "volume ls",
            "network ls",
            "ps -a",
            "orphaned",
            "preserved",
        ] {
            assert!(script.contains(token), "{path} must contain {token:?}");
        }
    }
    let container_script = read_repo_file("scripts/smoke-container.sh");
    assert!(container_script.contains("prune --all"));
    assert!(
        container_script.contains("unrelated user containers, networks, and volumes are preserved")
    );
    let cleanup_script = read_repo_file("scripts/smoke-cleanup-recovery.sh");
    for token in [
        "failed/partial up",
        "externally killed",
        "MiniStack crash",
        "other-sandbox",
        "docker rm -f",
        "assert_sentinel_intact",
        "assert_zero_orphans",
        "ether up --json",
        "ether down --json",
        "ether prune --all --json",
    ] {
        assert!(
            cleanup_script.contains(token),
            "scripts/smoke-cleanup-recovery.sh must contain {token:?}"
        );
    }
}
