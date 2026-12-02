//! Apple ID accounts signed in with `strudel login`.
//!
//! Each account has a directory under `accounts/` that holds its session, a
//! cache of its teams, and the free-provisioning dev credentials. A team ID
//! selects the account.
//!
//! Account directories are created with mode 0700 and account files with mode
//! 0600, since they hold the session token and the dev private key.

use std::fs::{DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use appleid::{AppleId, Session, Team};
use serde::{Deserialize, Serialize};

use crate::paths::StrudelData;

const SESSION_FILE: &str = "session.json";
const TEAMS_FILE: &str = "teams.json";
const CERT_FILE: &str = "dev-cert.der";
const KEY_FILE: &str = "dev-key.pem";

/// Mode of the accounts directory and each account directory.
const DIR_MODE: u32 = 0o700;
/// Mode of each account file.
const FILE_MODE: u32 = 0o600;

/// Create `dir` and missing parents with mode 0700. An existing `dir` is set
/// to mode 0700.
fn create_private_dir(dir: &Path) -> Result<()> {
    DirBuilder::new()
        .recursive(true)
        .mode(DIR_MODE)
        .create(dir)
        .with_context(|| format!("creating {}", dir.display()))?;
    std::fs::set_permissions(dir, Permissions::from_mode(DIR_MODE))
        .with_context(|| format!("setting permissions of {}", dir.display()))
}

/// Write `contents` to `path` with mode 0600. An existing file is set to mode
/// 0600 before it is overwritten.
fn write_private(path: &Path, contents: &[u8]) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(FILE_MODE)
        .open(path)
        .with_context(|| format!("opening {}", path.display()))?;
    file.set_permissions(Permissions::from_mode(FILE_MODE))
        .with_context(|| format!("setting permissions of {}", path.display()))?;
    file.write_all(contents)
        .with_context(|| format!("writing {}", path.display()))
}

/// Team of an account, as saved at sign-in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedTeam {
    pub id: String,
    pub name: String,
}

/// One signed-in Apple ID.
#[derive(Debug, Clone)]
pub struct Account {
    pub email: String,
    dir: PathBuf,
}

/// Directory name of an account. The DSID does not change if the Apple ID
/// email does. Characters other than letters and digits are replaced, so the
/// name is path-safe.
fn dir_name(dsid: &str) -> String {
    dsid.trim()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

impl Account {
    /// Account of `session`. Creates its directory. A new sign-in with the
    /// same DSID uses the same directory, even if the Apple ID email changed.
    /// An empty DSID is an error, since the account directory would be the
    /// accounts directory itself.
    pub fn create(data: &StrudelData, session: &Session) -> Result<Self> {
        let name = dir_name(&session.dsid);
        if name.is_empty() {
            bail!(
                "Apple returned no DSID for {}. Run `strudel login` again.",
                session.apple_id.trim()
            );
        }
        create_private_dir(&data.accounts_dir)?;
        let dir = data.accounts_dir.join(name);
        create_private_dir(&dir)?;
        Ok(Account {
            email: session.apple_id.trim().to_string(),
            dir,
        })
    }

    pub fn session_json(&self) -> PathBuf {
        self.dir.join(SESSION_FILE)
    }

    /// Cached DER-encoded development certificate.
    pub fn cert_der(&self) -> PathBuf {
        self.dir.join(CERT_FILE)
    }

    /// Cached development private key PEM.
    pub fn key_pem(&self) -> PathBuf {
        self.dir.join(KEY_FILE)
    }

    fn teams_json(&self) -> PathBuf {
        self.dir.join(TEAMS_FILE)
    }

    pub fn load_session(&self) -> Result<Session> {
        let path = self.session_json();
        let s = std::fs::read_to_string(&path).context("reading session file")?;
        serde_json::from_str(&s).with_context(|| {
            format!(
                "parsing session file (try `strudel login --apple-id {}` to refresh the session)",
                self.email
            )
        })
    }

    pub fn save_session(&self, session: &Session) -> Result<()> {
        let s = serde_json::to_string_pretty(session).context("serializing session")?;
        write_private(&self.session_json(), s.as_bytes()).context("saving session")
    }

    /// Save the development certificate and private key.
    pub fn save_dev_identity(&self, cert_der: &[u8], key_pem: &[u8]) -> Result<()> {
        write_private(&self.cert_der(), cert_der).context("writing cached dev cert")?;
        write_private(&self.key_pem(), key_pem).context("writing cached dev key")
    }

    /// Teams saved by the last sign-in or refresh. Empty if none.
    pub fn cached_teams(&self) -> Vec<CachedTeam> {
        std::fs::read_to_string(self.teams_json())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn has_team(&self, team_id: &str) -> bool {
        self.cached_teams().iter().any(|t| t.id == team_id)
    }

    /// List the teams of this account and save them.
    pub fn refresh_teams(&self, apple_id: &AppleId) -> Result<Vec<Team>> {
        let session = self.load_session()?;
        let teams = apple_id
            .list_teams(&session)
            .context("listing Apple Developer teams")?;
        let cached: Vec<CachedTeam> = teams
            .iter()
            .map(|t| CachedTeam {
                id: t.id.clone(),
                name: t.name.clone(),
            })
            .collect();
        let s = serde_json::to_string_pretty(&cached).context("serializing teams")?;
        write_private(&self.teams_json(), s.as_bytes()).context("saving teams")?;
        Ok(teams)
    }

    /// Files of this account that exist.
    pub fn files(&self) -> Vec<PathBuf> {
        [
            self.session_json(),
            self.teams_json(),
            self.cert_der(),
            self.key_pem(),
        ]
        .into_iter()
        .filter(|p| p.exists())
        .collect()
    }

    /// Delete the account directory.
    pub fn remove(&self) -> Result<()> {
        std::fs::remove_dir_all(&self.dir)
            .with_context(|| format!("removing {}", self.dir.display()))
    }
}

/// Signed-in accounts, sorted by Apple ID.
pub fn list(data: &StrudelData) -> Result<Vec<Account>> {
    let mut accounts = Vec::new();
    let Ok(entries) = std::fs::read_dir(&data.accounts_dir) else {
        return Ok(accounts);
    };
    for entry in entries {
        let dir = entry.context("reading accounts directory")?.path();
        let session_json = dir.join(SESSION_FILE);
        if !session_json.exists() {
            continue;
        }
        let email = std::fs::read_to_string(&session_json)
            .ok()
            .and_then(|s| serde_json::from_str::<Session>(&s).ok())
            .map(|s| s.apple_id)
            .unwrap_or_else(|| dir.file_name().unwrap().to_string_lossy().into_owned());
        accounts.push(Account { email, dir });
    }
    accounts.sort_by(|a, b| a.email.cmp(&b.email));
    Ok(accounts)
}

fn not_signed_in() -> anyhow::Error {
    anyhow::anyhow!("Not signed in. Run `strudel login` to sign in with your Apple ID.")
}

fn emails(accounts: &[Account]) -> String {
    accounts
        .iter()
        .map(|a| a.email.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Indexes of the accounts that have `team_id` in their team cache.
fn matching(accounts: &[Account], team_id: &str) -> Vec<usize> {
    accounts
        .iter()
        .enumerate()
        .filter(|(_, a)| a.has_team(team_id))
        .map(|(i, _)| i)
        .collect()
}

/// Account that belongs to `team_id`. Team caches are refreshed from Apple if
/// no cache has the team. Fails if no account or several accounts have it. The
/// error for no account lists refresh failures.
pub fn for_team(data: &StrudelData, apple_id: &AppleId, team_id: &str) -> Result<Account> {
    select_for_team(list(data)?, team_id, |account| {
        account.refresh_teams(apple_id).map(|_| ())
    })
}

/// Account of `accounts` that belongs to `team_id`. `refresh` updates the team
/// cache of an account. See [`for_team`].
fn select_for_team(
    mut accounts: Vec<Account>,
    team_id: &str,
    refresh: impl Fn(&Account) -> Result<()>,
) -> Result<Account> {
    if accounts.is_empty() {
        return Err(not_signed_in());
    }
    let mut found = matching(&accounts, team_id);
    let mut refresh_errors = Vec::new();
    if found.is_empty() {
        for account in &accounts {
            // An expired session fails here. The account is then not a match.
            // The error is reported only if no account matches.
            if let Err(err) = refresh(account) {
                refresh_errors.push(format!(
                    "Could not refresh teams for {}: {err:#}",
                    account.email
                ));
            }
        }
        found = matching(&accounts, team_id);
    }
    match found.as_slice() {
        [index] => Ok(accounts.swap_remove(*index)),
        [] => {
            let mut message = format!(
                "No signed-in Apple ID has access to team {team_id}. Signed in: {}.\n\
                 Run `strudel login` with the Apple ID that belongs to the team.",
                emails(&accounts)
            );
            for line in &refresh_errors {
                message.push('\n');
                message.push_str(line);
            }
            bail!(message)
        },
        _ => {
            let several: Vec<Account> = found.iter().map(|&i| accounts[i].clone()).collect();
            bail!(
                "Team {team_id} is available to several signed-in Apple IDs: {}.\n\
                 Run `strudel login clear` to remove the ones you do not use.",
                emails(&several)
            )
        },
    }
}

/// Account for a config. A non-empty `team_id` selects the account that owns
/// the team. Without one, the only signed-in account is used.
pub fn for_config(data: &StrudelData, apple_id: &AppleId, team_id: &str) -> Result<Account> {
    if !team_id.is_empty() {
        return for_team(data, apple_id, team_id);
    }
    let mut accounts = list(data)?;
    match accounts.len() {
        0 => Err(not_signed_in()),
        1 => Ok(accounts.remove(0)),
        _ => bail!(
            "Several Apple IDs are signed in: {}.\n\
             Set `team_id` in the [apple] section of strudel.toml to pick one.",
            emails(&accounts)
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn data(dir: &Path) -> StrudelData {
        StrudelData {
            accounts_dir: dir.join("accounts"),
            keychain_db: dir.join("kc"),
        }
    }

    fn session(email: &str, dsid: &str) -> Session {
        Session {
            apple_id: email.into(),
            dsid: dsid.into(),
            gs_token: "t".into(),
        }
    }

    /// Sign in `email`, with a DSID derived from it.
    fn sign_in(data: &StrudelData, email: &str, teams: &[&str]) -> Account {
        let session = session(email, &format!("dsid-{email}"));
        let account = Account::create(data, &session).unwrap();
        account.save_session(&session).unwrap();
        let cached: Vec<CachedTeam> = teams
            .iter()
            .map(|id| CachedTeam {
                id: (*id).into(),
                name: format!("Team {id}"),
            })
            .collect();
        std::fs::write(
            account.teams_json(),
            serde_json::to_string(&cached).unwrap(),
        )
        .unwrap();
        account
    }

    #[test]
    fn dir_name_is_path_safe() {
        assert_eq!(dir_name(" 000123456789 "), "000123456789");
        assert_eq!(dir_name("../a/b"), "___a_b");
    }

    #[test]
    fn empty_dsid_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        for dsid in ["", "  "] {
            let err = Account::create(&data, &session("a@example.com", dsid)).unwrap_err();
            assert!(err.to_string().contains("no DSID"), "{err}");
        }
        assert!(!data.accounts_dir.exists());
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn account_files_are_private() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let account = sign_in(&data, "a@example.com", &["T1"]);
        account.save_dev_identity(b"cert", b"key").unwrap();
        assert_eq!(mode(&data.accounts_dir), 0o700);
        assert_eq!(mode(&account.dir), 0o700);
        assert_eq!(mode(&account.session_json()), 0o600);
        assert_eq!(mode(&account.cert_der()), 0o600);
        assert_eq!(mode(&account.key_pem()), 0o600);
    }

    #[test]
    fn existing_files_and_dirs_are_made_private() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let account = sign_in(&data, "a@example.com", &["T1"]);
        let open = Permissions::from_mode(0o755);
        std::fs::set_permissions(&account.dir, open.clone()).unwrap();
        std::fs::set_permissions(account.session_json(), open).unwrap();

        let account = sign_in(&data, "a@example.com", &["T1"]);
        assert_eq!(mode(&account.dir), 0o700);
        assert_eq!(mode(&account.session_json()), 0o600);
    }

    #[test]
    fn same_dsid_reuses_the_account_after_an_email_change() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        for email in ["old@example.com", "new@example.com"] {
            let session = session(email, "123");
            let account = Account::create(&data, &session).unwrap();
            account.save_session(&session).unwrap();
        }
        let accounts = list(&data).unwrap();
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].email, "new@example.com");
    }

    #[test]
    fn list_returns_signed_in_accounts_sorted() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        assert!(list(&data).unwrap().is_empty());
        sign_in(&data, "b@example.com", &["T2"]);
        sign_in(&data, "a@example.com", &["T1"]);
        Account::create(&data, &session("nosession@example.com", "9")).unwrap();
        let got: Vec<String> = list(&data).unwrap().into_iter().map(|a| a.email).collect();
        assert_eq!(got, ["a@example.com", "b@example.com"]);
    }

    #[test]
    fn matching_uses_the_team_cache() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        sign_in(&data, "a@example.com", &["T1", "T2"]);
        sign_in(&data, "b@example.com", &["T2"]);
        let accounts = list(&data).unwrap();
        assert_eq!(matching(&accounts, "T1"), [0]);
        assert_eq!(matching(&accounts, "T2"), [0, 1]);
        assert!(matching(&accounts, "T9").is_empty());
    }

    #[test]
    fn for_team_reports_refresh_errors_if_no_account_matches() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        sign_in(&data, "a@example.com", &["T1"]);
        let err = select_for_team(list(&data).unwrap(), "T9", |_| {
            Err(anyhow::anyhow!("session expired"))
        })
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("No signed-in Apple ID has access to team T9"),
            "{err}"
        );
        assert!(
            err.contains("Could not refresh teams for a@example.com: session expired"),
            "{err}"
        );
    }

    #[test]
    fn remove_deletes_the_account_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let data = data(tmp.path());
        let account = sign_in(&data, "a@example.com", &["T1"]);
        assert_eq!(account.files().len(), 2);
        account.remove().unwrap();
        assert!(list(&data).unwrap().is_empty());
    }
}
