#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BuildEdition {
    Oss,
    Pro,
}

impl BuildEdition {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Oss => "oss",
            Self::Pro => "pro",
        }
    }
}

pub const fn build_edition() -> BuildEdition {
    if cfg!(feature = "pro") {
        BuildEdition::Pro
    } else {
        BuildEdition::Oss
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_edition_reflects_compiled_pro_feature() {
        #[cfg(feature = "pro")]
        assert_eq!(build_edition(), BuildEdition::Pro);

        #[cfg(not(feature = "pro"))]
        assert_eq!(build_edition(), BuildEdition::Oss);
    }

    #[cfg(feature = "pro")]
    #[test]
    fn pro_hook_is_available_only_with_pro() {
        let hook_enabled = crate::pro::PRO_HOOK_ENABLED;
        let swarm_enabled = crate::pro::swarm_enabled();
        assert!(hook_enabled);
        assert!(swarm_enabled);
    }
}
