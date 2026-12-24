pub(crate) const DOCKER_SOCKET_HINT: &str =
    "hint: grant Docker socket access with: sudo usermod -aG docker \"$USER\" && newgrp docker";
pub(crate) const PODMAN_SOCKET_HINT: &str =
    "hint: start the rootless Podman socket with: systemctl --user enable --now podman.socket";

pub(crate) fn append_remediation_hints(warnings: &mut Vec<String>, engine: Option<&str>) {
    let normalized = engine.unwrap_or_default().to_ascii_lowercase();
    let unknown_engine = normalized.is_empty() || normalized == "unknown" || normalized == "none";
    let include_docker = unknown_engine || normalized.contains("docker");
    let include_podman = unknown_engine || normalized.contains("podman");

    if normalized == "orbstack" || normalized == "colima" || normalized == "wslc" {
        warnings.push(DOCKER_SOCKET_HINT.to_string());
        return;
    }
    if include_docker {
        warnings.push(DOCKER_SOCKET_HINT.to_string());
    }
    if include_podman {
        warnings.push(PODMAN_SOCKET_HINT.to_string());
    }
    if !include_docker && !include_podman {
        warnings.push(DOCKER_SOCKET_HINT.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remediation_hints_cover_docker_and_podman_commands() {
        let mut docker_warnings = Vec::new();
        append_remediation_hints(&mut docker_warnings, Some("docker"));
        assert!(docker_warnings
            .iter()
            .any(|warning| warning.contains("sudo usermod -aG docker \"$USER\" && newgrp docker")));

        let mut podman_warnings = Vec::new();
        append_remediation_hints(&mut podman_warnings, Some("podman"));
        assert!(podman_warnings
            .iter()
            .any(|warning| warning.contains("systemctl --user enable --now podman.socket")));

        let mut unknown_warnings = Vec::new();
        append_remediation_hints(&mut unknown_warnings, None);
        assert!(unknown_warnings
            .iter()
            .any(|warning| warning.contains("sudo usermod -aG docker \"$USER\" && newgrp docker")));
        assert!(unknown_warnings
            .iter()
            .any(|warning| warning.contains("systemctl --user enable --now podman.socket")));
    }
}
