use std::fs;
use std::path::{Path, PathBuf};

fn rust_files_recursively(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let entries = fs::read_dir(root)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", root.display()));
    for entry in entries {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        if path.is_dir() {
            files.extend(rust_files_recursively(&path));
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            files.push(path);
        }
    }
    files
}

#[test]
fn core_layers_do_not_import_infrastructure_io_or_serde() {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let forbidden_tokens = [
        "crate::infrastructure",
        "std::fs",
        "std::net",
        "std::process",
        "tokio::fs",
        "tokio::net",
        "serde",
    ];

    for layer in ["domain", "ports", "application"] {
        let files = rust_files_recursively(&src_root.join(layer));
        assert!(
            !files.is_empty(),
            "expected Rust sources under {}",
            src_root.join(layer).display()
        );
        for file in files {
            let contents = fs::read_to_string(&file).expect("read source file");
            for token in forbidden_tokens {
                assert!(
                    !contents.contains(token),
                    "{} must not contain forbidden token {token:?}",
                    file.display()
                );
            }
        }
    }
}

#[test]
fn core_sources_do_not_reference_cli_or_presentation() {
    let src_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = rust_files_recursively(&src_root);
    assert!(
        !files.is_empty(),
        "expected Rust sources under {}",
        src_root.display()
    );
    for file in files {
        let contents = fs::read_to_string(&file).expect("read source file");
        for token in ["ether_cli", "clap", "presentation"] {
            assert!(
                !contents.contains(token),
                "{} must not contain forbidden token {token:?}",
                file.display()
            );
        }
    }
}

#[test]
fn core_manifest_has_no_cli_or_private_dependencies() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path).expect("read core Cargo.toml");

    assert!(
        !manifest.contains("clap"),
        "ether-core must not depend on clap"
    );
    assert!(
        !manifest.contains("../private"),
        "ether-core must not reference private path dependencies"
    );
}
