use super::EtherError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    name: String,
    image: String,
    worktree: Option<String>,
}

impl Manifest {
    pub fn new(
        name: impl Into<String>,
        image: impl Into<String>,
        worktree: Option<String>,
    ) -> Result<Self, EtherError> {
        let name = name.into().trim().to_string();
        if name.is_empty() {
            return Err(EtherError::InvalidManifest(
                "manifest name must not be empty".to_string(),
            ));
        }

        let image = image.into().trim().to_string();
        if image.is_empty() {
            return Err(EtherError::InvalidManifest(
                "manifest image must not be empty".to_string(),
            ));
        }

        let worktree = match worktree {
            Some(value) => {
                let value = value.trim().to_string();
                if value.is_empty() {
                    return Err(EtherError::InvalidManifest(
                        "manifest worktree must not be empty when provided".to_string(),
                    ));
                }
                Some(value)
            }
            None => None,
        };

        Ok(Self {
            name,
            image,
            worktree,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn worktree(&self) -> Option<&str> {
        self.worktree.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_rejects_empty_name_or_image() {
        assert!(Manifest::new("   ", "image:1", None).is_err());
        assert!(Manifest::new("demo", " ", None).is_err());
        assert!(Manifest::new("demo", "image:1", Some("  ".to_string())).is_err());

        let manifest =
            Manifest::new(" demo ", " image:1 ", Some(" wt ".to_string())).expect("valid manifest");
        assert_eq!(manifest.name(), "demo");
        assert_eq!(manifest.image(), "image:1");
        assert_eq!(manifest.worktree(), Some("wt"));
    }
}
