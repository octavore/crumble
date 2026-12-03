use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::{ExtensionKind, ResolvedConfig, ResolvedExtension};

pub struct PendingSubmission {
    pub dir: PathBuf,
    pub dmg: PathBuf,
    pub state: PathBuf,
}

pub struct Paths {
    pub build_dir: PathBuf,
    pub app_bundle: PathBuf,
    pub dmg: PathBuf,
    pub info_plist: PathBuf,
    pub entitlements_plist: PathBuf,
    pub crumble_dir: PathBuf,
    pub crumble_temp_dmg: PathBuf,
    pub dmg_staging: PathBuf,
    /// Cached provisioning profile: `.crumble/<bundle_id>.mobileprovision`.
    pub cached_profile: PathBuf,
    /// Tracked device set: `.crumble/devices.toml`.
    pub devices_toml: PathBuf,
    /// One entry per [`ResolvedExtension`], in the same order. Empty when no
    /// extensions are configured.
    pub extensions: Vec<ExtensionPaths>,
}

/// All bundle-internal paths for a single extension. App extensions
/// (`safari_web_extension`, `app_extension`) live at
/// `<host>.app/Contents/PlugIns/<name>.appex/`; system extensions live at
/// `<host>.app/Contents/Library/SystemExtensions/<bundle_id>.systemextension/`;
/// XPC services live at `<host>.app/Contents/XPCServices/<name>.xpc/`.
pub struct ExtensionPaths {
    pub bundle: PathBuf,
    pub binary: PathBuf,
    pub info_plist: PathBuf,
    pub resources: PathBuf,
    /// Generated plist for codesign. Lives next to the host's
    /// `Entitlements.plist` in the build dir.
    pub entitlements_plist: PathBuf,
}

impl ExtensionPaths {
    fn for_extension(
        app_bundle: &std::path::Path,
        build_dir: &std::path::Path,
        ext: &ResolvedExtension,
    ) -> Self {
        let bundle = match ext.kind {
            // `sysextd` looks up system extensions at activation time by
            // deriving the expected bundle identifier from the *folder name*
            // and comparing it against the identifier the host app requested,
            // so the folder must be named after `bundle_id`.
            ExtensionKind::SystemExtension => app_bundle
                .join("Contents/Library/SystemExtensions")
                .join(format!("{}.systemextension", ext.bundle_id)),
            ExtensionKind::SafariWebExtension | ExtensionKind::AppExtension => app_bundle
                .join("Contents/PlugIns")
                .join(format!("{}.appex", ext.name)),
            ExtensionKind::XpcService => app_bundle
                .join("Contents/XPCServices")
                .join(format!("{}.xpc", ext.name)),
        };
        ExtensionPaths {
            binary: bundle.join("Contents/MacOS").join(&ext.target_name),
            info_plist: bundle.join("Contents/Info.plist"),
            resources: bundle.join("Contents/Resources"),
            entitlements_plist: build_dir.join(format!("{}.entitlements.plist", ext.name)),
            bundle,
        }
    }
}

impl Paths {
    pub fn new(cfg: &ResolvedConfig) -> Self {
        let ResolvedConfig {
            build_dir,
            source_dir,
            app_name,
            bundle_id,
            version,
            extensions,
            ..
        } = cfg;
        let app_bundle = build_dir.join(format!("{app_name}.app"));
        let dmg_name = format!("{app_name}-{version}.dmg");
        let crumble_dir = crumble_dir(source_dir);
        let extension_paths = extensions
            .iter()
            .map(|ext| ExtensionPaths::for_extension(&app_bundle, build_dir, ext))
            .collect();
        Paths {
            crumble_temp_dmg: crumble_dir.join(&dmg_name),
            dmg_staging: crumble_dir.join("dmg-staging"),
            cached_profile: crumble_dir.join(format!("{bundle_id}.mobileprovision")),
            devices_toml: crumble_dir.join("devices.toml"),
            dmg: build_dir.join(dmg_name),
            info_plist: app_bundle.join("Contents/Info.plist"),
            entitlements_plist: build_dir.join("Entitlements.plist"),
            build_dir: build_dir.clone(),
            app_bundle,
            crumble_dir,
            extensions: extension_paths,
        }
    }

    pub fn pending_submission(&self, uuid: &str) -> PendingSubmission {
        let dir = self.crumble_dir.join(uuid);
        let dmg_name = self.dmg.file_name().unwrap();
        PendingSubmission {
            dmg: dir.join(dmg_name),
            state: dir.join("pending-notarization.toml"),
            dir,
        }
    }
}

/// Paths for per-machine crumble data stored under `$XDG_DATA_HOME/crumble/`
/// (defaults to `~/.local/share/crumble/`). These files are global to the
/// machine, not tied to any project directory.
pub struct CrumbleData {
    /// `accounts/`, one subdirectory per account signed in with `crumble
    /// login`, named by DSID. Each holds the session, team cache, and dev
    /// credentials of that account.
    pub accounts_dir: PathBuf,
    /// `crumble-dev.keychain-db`, persistent keychain holding the dev
    /// identity.
    pub keychain_db: PathBuf,
}

impl CrumbleData {
    /// Locate (and create if needed) the XDG data directory.
    pub fn locate() -> Result<Self> {
        let dirs = xdg::BaseDirectories::with_prefix("crumble");
        // place_data_file creates the parent directory.
        let keychain_db = dirs
            .place_data_file("crumble-dev.keychain-db")
            .context("Failed to locate crumble data dir")?;
        let dir = keychain_db.parent().unwrap().to_owned();
        Ok(CrumbleData {
            accounts_dir: dir.join("accounts"),
            keychain_db,
        })
    }
}

/// The project's `.crumble` state directory, holding cached profiles, the
/// tracked device set, and pending notarization submissions.
pub fn crumble_dir(source_dir: &Path) -> PathBuf {
    source_dir.join(".crumble")
}

/// Cache path for a crumble-managed macOS provisioning profile. Uses macOS's
/// `.provisionprofile` extension, matching what crumble embeds at
/// `Contents/embedded.provisionprofile`, and is keyed by bundle ID so the host
/// app and each extension get their own.
pub fn managed_profile_path(source_dir: &Path, bundle_id: &str) -> PathBuf {
    crumble_dir(source_dir).join(format!("{bundle_id}.provisionprofile"))
}

/// Create the `.crumble` directory and write a self-ignoring `.gitignore`
/// containing `*` so none of its contents are accidentally committed.
pub fn ensure_crumble_dir(crumble_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(crumble_dir)?;
    let gitignore = crumble_dir.join(".gitignore");
    if !gitignore.exists() {
        std::fs::write(gitignore, "*\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::fixtures::resolved_ios;
    use crate::config::{ExtensionKind, ResolvedExtension};

    fn cfg(build_dir: &str, app_name: &str, version: &str) -> ResolvedConfig {
        ResolvedConfig {
            target_id: app_name.into(),
            app_name: app_name.into(),
            bundle_id: "x".into(),
            version: version.into(),
            source_dir: PathBuf::from("/src"),
            build_dir: PathBuf::from(build_dir),
            target_name: app_name.into(),
            ..resolved_ios()
        }
    }

    #[test]
    fn artifact_paths_embed_app_name_and_version() {
        let p = Paths::new(&cfg("/out", "MyApp", "1.2.3"));
        assert_eq!(p.app_bundle, PathBuf::from("/out/MyApp.app"));
        assert_eq!(p.dmg, PathBuf::from("/out/MyApp-1.2.3.dmg"));
        assert_eq!(
            p.info_plist,
            PathBuf::from("/out/MyApp.app/Contents/Info.plist")
        );
        assert_eq!(
            p.entitlements_plist,
            PathBuf::from("/out/Entitlements.plist")
        );
        assert_eq!(p.build_dir, PathBuf::from("/out"));
    }

    #[test]
    fn ios_cache_paths_are_under_crumble_dir() {
        let p = Paths::new(&cfg("/out", "MyApp", "1.0"));
        // source_dir = "/src", so crumble_dir = "/src/.crumble"
        assert_eq!(
            p.cached_profile,
            PathBuf::from("/src/.crumble/x.mobileprovision")
        );
        assert_eq!(p.devices_toml, PathBuf::from("/src/.crumble/devices.toml"));
    }

    #[test]
    fn app_name_with_spaces_is_preserved_literally() {
        // The .app bundle and DMG names embed the app name verbatim.
        // Spaces and case are preserved matching Finder's display name.
        let p = Paths::new(&cfg("/out", "My App", "1.0"));
        assert_eq!(p.app_bundle, PathBuf::from("/out/My App.app"));
        assert_eq!(p.dmg, PathBuf::from("/out/My App-1.0.dmg"));
    }

    #[test]
    fn extension_paths_nest_under_plugins() {
        let mut c = cfg("/out", "MyApp", "1.0");
        c.extensions.push(ResolvedExtension {
            kind: ExtensionKind::SafariWebExtension,
            target_name: "MyAppExtension".into(),
            bundle_id: "com.example.myapp.Extension".into(),
            name: "MyAppExtension".into(),
            info_json_path: None,
            entitlements_json_path: Some(PathBuf::from("/ext/e.json")),
            provisioning_profile: None,
            manage_provisioning_profile: false,
            resources_dir: Some(PathBuf::from("/ext/dist")),
            principal_class: Some("MyAppExtension.SafariWebExtensionHandler".into()),
            extension_point_identifier: None,
        });
        let p = Paths::new(&c);
        assert_eq!(p.extensions.len(), 1);
        let e = &p.extensions[0];
        assert_eq!(
            e.bundle,
            PathBuf::from("/out/MyApp.app/Contents/PlugIns/MyAppExtension.appex")
        );
        assert_eq!(
            e.binary,
            PathBuf::from(
                "/out/MyApp.app/Contents/PlugIns/MyAppExtension.appex/Contents/MacOS/MyAppExtension"
            )
        );
        assert_eq!(
            e.info_plist,
            PathBuf::from(
                "/out/MyApp.app/Contents/PlugIns/MyAppExtension.appex/Contents/Info.plist"
            )
        );
        assert_eq!(
            e.resources,
            PathBuf::from(
                "/out/MyApp.app/Contents/PlugIns/MyAppExtension.appex/Contents/Resources"
            )
        );
        assert_eq!(
            e.entitlements_plist,
            PathBuf::from("/out/MyAppExtension.entitlements.plist")
        );
    }

    #[test]
    fn system_extension_paths_nest_under_system_extensions() {
        let mut c = cfg("/out", "MyApp", "1.0");
        c.extensions.push(ResolvedExtension {
            kind: ExtensionKind::SystemExtension,
            target_name: "MyNetworkExtension".into(),
            bundle_id: "com.example.myapp.NetworkExtension".into(),
            name: "MyNetworkExtension".into(),
            info_json_path: None,
            entitlements_json_path: Some(PathBuf::from("/ext/e.json")),
            provisioning_profile: None,
            manage_provisioning_profile: false,
            resources_dir: None,
            principal_class: None,
            extension_point_identifier: Some("com.apple.system_extension.network_extension".into()),
        });
        let p = Paths::new(&c);
        let e = &p.extensions[0];
        assert_eq!(
            e.bundle,
            PathBuf::from(
                "/out/MyApp.app/Contents/Library/SystemExtensions/com.example.myapp.NetworkExtension.systemextension"
            )
        );
        assert_eq!(
            e.binary,
            PathBuf::from(
                "/out/MyApp.app/Contents/Library/SystemExtensions/com.example.myapp.NetworkExtension.systemextension/Contents/MacOS/MyNetworkExtension"
            )
        );
    }

    #[test]
    fn xpc_service_paths_nest_under_xpc_services() {
        let mut c = cfg("/out", "MyApp", "1.0");
        c.extensions.push(ResolvedExtension {
            kind: ExtensionKind::XpcService,
            target_name: "MyHelper".into(),
            bundle_id: "com.example.myapp.Helper".into(),
            name: "MyHelper".into(),
            info_json_path: None,
            entitlements_json_path: None,
            provisioning_profile: None,
            manage_provisioning_profile: false,
            resources_dir: None,
            principal_class: None,
            extension_point_identifier: None,
        });
        let p = Paths::new(&c);
        let e = &p.extensions[0];
        assert_eq!(
            e.bundle,
            PathBuf::from("/out/MyApp.app/Contents/XPCServices/MyHelper.xpc")
        );
        assert_eq!(
            e.binary,
            PathBuf::from(
                "/out/MyApp.app/Contents/XPCServices/MyHelper.xpc/Contents/MacOS/MyHelper"
            )
        );
    }
}
