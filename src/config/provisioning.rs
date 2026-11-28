//! The `[provisioning]` config section, and the profile setting it shares with
//! each `[[extensions]]` entry.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use serde::{Deserialize, Deserializer};

use crate::config::build_target::IosProvisioningBackend;
use crate::config::utils::resolve_to;
use crate::paths::managed_profile_path;

/// `[provisioning]` holds the settings that talk to the developer account:
/// the profile to embed, the capabilities to enable, the iCloud containers to
/// link, and the iOS provisioning backend.
///
/// A top-level `[provisioning]` in the multi-target form supplies defaults for
/// `backend` and `containers`. A per-target value replaces the shared one.
/// `profile` and `capabilities` are specific to one bundle ID, so they are
/// rejected at the top level.
#[derive(Debug, Default, Deserialize, Clone)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct ProvisioningSection {
    /// Provisioning backend for an iOS target: `"free"` (Apple ID, 7-day
    /// profiles) or `"app_store_connect"` (paid account, default). The
    /// `"app_store_connect"` backend authenticates with the `[apple]` API key.
    /// Rejected on a macOS target, which always uses App Store Connect.
    pub backend: Option<IosProvisioningBackend>,

    /// Profile to embed in the bundle: a path to an existing profile, or
    /// `"auto"` to have strudel create and cache one for the bundle ID. On iOS
    /// `"auto"` is a synonym for leaving this unset, since iOS already manages
    /// its profile unless a path is pinned.
    pub profile: Option<ProvisioningProfileSetting>,

    /// Capability display names (e.g. `"Push Notifications"`, `"HealthKit"`)
    /// to auto-enable on the bundle ID via the App Store Connect API, in
    /// addition to any inferred from `build.entitlements_json_path`. Only
    /// capabilities strudel knows the ASC `CapabilityType` for can be listed
    /// here. See `strudel help entitlements` for the supported set.
    pub capabilities: Option<Vec<String>>,

    /// iCloud container identifiers (e.g. `"iCloud.com.example.app"`) to link
    /// to the bundle ID. A per-target value replaces the shared one, and
    /// `containers = []` opts out. Containers are created with `strudel
    /// icloud-containers create` and linked with `strudel icloud-containers
    /// link`, never during a build.
    pub containers: Option<Vec<String>>,
}

impl ProvisioningSection {
    /// Reject the keys that cannot be shared between targets.
    pub fn ensure_shareable(&self) -> Result<()> {
        if self.profile.is_some() || self.capabilities.is_some() {
            bail!(
                "top-level [provisioning] only supports `backend` and `containers`. Set \
                 `profile` and `capabilities` in each target's [target.provisioning]."
            );
        }
        Ok(())
    }

    /// Fill in `backend` and `containers` left unset here from the shared
    /// section. Per-target fields take precedence.
    pub fn merge(self, shared: Option<&ProvisioningSection>) -> ProvisioningSection {
        let Some(shared) = shared else {
            return self;
        };
        ProvisioningSection {
            backend: self.backend.or_else(|| shared.backend.clone()),
            containers: self.containers.or_else(|| shared.containers.clone()),
            ..self
        }
    }
}

/// The literal value that opts a bundle ID into strudel-managed provisioning.
const AUTO: &str = "auto";

/// A `provisioning_profile` value: either a path to a profile strudel embeds
/// unchanged, or the literal `"auto"`, which makes strudel fetch a Developer ID
/// profile for the bundle ID and cache it under `.strudel`.
///
/// A file actually named `auto` can still be pinned by writing a path that
/// isn't the bare word, e.g. `"./auto"`.
#[derive(Debug, Clone)]
pub enum ProvisioningProfileSetting {
    /// strudel creates, caches, and refreshes the profile.
    Auto,
    /// A user-supplied profile, used as-is.
    Path(PathBuf),
}

impl ProvisioningProfileSetting {
    /// Resolve to the profile path and whether strudel manages it. `Auto` maps
    /// to the cache path for `bundle_id`, which may not exist yet; an explicit
    /// path resolves relative to the config file's directory, like every other
    /// user-supplied input path.
    pub fn resolve(self, config_dir: &Path, source_dir: &Path, bundle_id: &str) -> (PathBuf, bool) {
        match self {
            ProvisioningProfileSetting::Auto => (managed_profile_path(source_dir, bundle_id), true),
            ProvisioningProfileSetting::Path(p) => (resolve_to(config_dir, p), false),
        }
    }

    pub fn is_auto(&self) -> bool {
        matches!(self, ProvisioningProfileSetting::Auto)
    }
}

impl<'de> Deserialize<'de> for ProvisioningProfileSetting {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Ok(if s == AUTO {
            ProvisioningProfileSetting::Auto
        } else {
            ProvisioningProfileSetting::Path(PathBuf::from(s))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(s: &str) -> ProvisioningProfileSetting {
        toml::from_str::<toml::Value>(&format!("v = {s:?}"))
            .unwrap()
            .get("v")
            .unwrap()
            .clone()
            .try_into()
            .unwrap()
    }

    #[test]
    fn bare_auto_is_managed() {
        let (path, managed) =
            setting("auto").resolve(Path::new("/cfg"), Path::new("/src"), "com.example.app");
        assert!(managed);
        assert_eq!(
            path,
            PathBuf::from("/src/.strudel/com.example.app.provisionprofile")
        );
    }

    #[test]
    fn a_path_is_resolved_against_the_config_dir_and_not_managed() {
        let (path, managed) = setting("profiles/MyApp.provisionprofile").resolve(
            Path::new("/cfg"),
            Path::new("/src"),
            "com.example.app",
        );
        assert!(!managed);
        assert_eq!(path, PathBuf::from("/cfg/profiles/MyApp.provisionprofile"));
    }

    #[test]
    fn a_file_named_auto_can_be_pinned_as_a_path() {
        // Only the bare word is the opt-in, so a profile that happens to be
        // named `auto` is still reachable.
        let (path, managed) =
            setting("./auto").resolve(Path::new("/cfg"), Path::new("/src"), "com.example.app");
        assert!(!managed);
        assert_eq!(path, PathBuf::from("/cfg/./auto"));
    }

    #[test]
    fn an_absolute_path_is_left_alone() {
        let (path, managed) = setting("/profiles/MyApp.provisionprofile").resolve(
            Path::new("/cfg"),
            Path::new("/src"),
            "com.example.app",
        );
        assert!(!managed);
        assert_eq!(path, PathBuf::from("/profiles/MyApp.provisionprofile"));
    }
}
