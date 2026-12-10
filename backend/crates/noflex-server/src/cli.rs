// SPDX-License-Identifier: AGPL-3.0-only
//
// Administrative CLI subcommands invoked from `noflex-server <subcommand>`.

use std::io::{IsTerminal as _, Read as _, Write as _};

use anyhow::{Context as _, bail};
use noflex_storage::Storage;
use noflex_storage_turso::{TursoOptions, TursoStore};

use crate::config::Config;

const USAGE: &str = "Usage: noflex-server reset-password <username> [--password-stdin]";

struct ParsedResetArgs {
    username: String,
    password_stdin: bool,
}

fn parse_reset_args(args: &[String]) -> anyhow::Result<Option<ParsedResetArgs>> {
    let mut username: Option<String> = None;
    let mut password_stdin = false;
    for arg in args {
        match arg.as_str() {
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(None);
            }
            "--password-stdin" => password_stdin = true,
            flag if flag.starts_with('-') => bail!("unknown option: {flag}\n{USAGE}"),
            positional => {
                if username.is_some() {
                    bail!("unexpected argument: {positional}\n{USAGE}");
                }
                username = Some(positional.to_string());
            }
        }
    }
    let Some(username) = username else {
        bail!("missing username\n{USAGE}");
    };
    Ok(Some(ParsedResetArgs {
        username,
        password_stdin,
    }))
}

/// Resets `username`'s password in `storage` and revokes all of their
/// sessions, returning the number of revoked sessions.
pub async fn reset_password_in_store<S: Storage + ?Sized>(
    storage: &S,
    username: &str,
    new_password: &str,
) -> anyhow::Result<usize> {
    if new_password.is_empty() {
        bail!("new password must not be empty");
    }
    if new_password.len() > noflex_auth::MAX_PASSWORD_BYTES {
        bail!("new password is too long");
    }
    let mut user = storage
        .get_user_by_username(username)
        .await
        .context("look up user")?
        .ok_or_else(|| anyhow::anyhow!("user '{username}' not found"))?;
    user.password_hash = noflex_auth::hash_password(new_password)
        .await
        .map_err(|e| anyhow::anyhow!("hash password: {e}"))?;
    storage.upsert_user(&user).await.context("save user")?;
    let sessions = storage
        .list_sessions_for_user(user.id)
        .await
        .context("list user sessions")?;
    let count = sessions.len();
    for session in sessions {
        storage
            .revoke_session(session.id)
            .await
            .context("revoke session")?;
    }
    Ok(count)
}

#[cfg(unix)]
struct EchoGuard;

#[cfg(unix)]
impl EchoGuard {
    fn suppress_if_tty() -> Option<Self> {
        if !std::io::stdin().is_terminal() {
            return None;
        }
        let ok = std::process::Command::new("stty")
            .arg("-echo")
            .stdin(std::process::Stdio::inherit())
            .status()
            .is_ok_and(|s| s.success());
        ok.then_some(Self)
    }
}

#[cfg(unix)]
impl Drop for EchoGuard {
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty")
            .arg("echo")
            .stdin(std::process::Stdio::inherit())
            .status();
    }
}

fn read_password(username: &str, from_stdin: bool) -> anyhow::Result<String> {
    if from_stdin {
        let mut raw = String::new();
        std::io::stdin()
            .read_to_string(&mut raw)
            .context("read password from stdin")?;
        return Ok(raw.trim_end_matches(&['\r', '\n'][..]).to_string());
    }

    let read_line = |prompt: &str| -> anyhow::Result<String> {
        eprint!("{prompt}");
        std::io::stderr().flush().ok();
        #[cfg(unix)]
        let _guard = EchoGuard::suppress_if_tty();
        let mut line = String::new();
        std::io::stdin()
            .read_line(&mut line)
            .context("read password")?;
        if std::io::stdin().is_terminal() {
            eprintln!();
        }
        Ok(line.trim_end_matches(&['\r', '\n'][..]).to_string())
    };

    let first = read_line(&format!("New password for {username}: "))?;
    if first.is_empty() {
        bail!("new password must not be empty");
    }
    let second = read_line("Confirm new password: ")?;
    if first != second {
        bail!("passwords do not match");
    }
    Ok(first)
}

/// Entrypoint for `noflex-server reset-password <username> [--password-stdin]`.
pub fn reset_password(args: &[String]) -> anyhow::Result<()> {
    let Some(parsed) = parse_reset_args(args)? else {
        return Ok(());
    };
    let cfg = Config::load().context("load config")?;
    let db_path = cfg.data_dir.join("noflex.db");
    if !db_path.exists() {
        bail!("database not found at {}", db_path.display());
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .context("start runtime")?;

    runtime.block_on(async {
        let encryption_key =
            crate::database_key::database_key(&cfg.data_dir, &db_path, cfg.database_encryption)
                .context("open the database key")?
                .map(|key| *key.as_bytes());
        let store = TursoStore::open_with_options(
            &db_path,
            TursoOptions {
                encryption_key,
                ..TursoOptions::default()
            },
        )
        .await
        .context("open database")?;
        store.migrate().await.context("run migrations")?;
        if store
            .get_user_by_username(&parsed.username)
            .await
            .context("look up user")?
            .is_none()
        {
            bail!("user '{}' not found", parsed.username);
        }
        let password = read_password(&parsed.username, parsed.password_stdin)?;
        let revoked = reset_password_in_store(&store, &parsed.username, &password).await?;
        println!(
            "Password updated for '{}'; revoked {revoked} existing session(s).",
            parsed.username
        );
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use noflex_core::{SessionId, UserId, UserRole};
    use noflex_storage::{Session, Storage, User};
    use noflex_storage_turso::{TursoOptions, TursoStore};
    use tempfile::TempDir;
    use time::{Duration, OffsetDateTime};

    use super::{parse_reset_args, reset_password_in_store};

    async fn seed_user(store: &TursoStore, username: &str) -> User {
        let now = OffsetDateTime::now_utc();
        let user = User {
            id: UserId::new(),
            username: username.to_string(),
            display_name: None,
            password_hash: noflex_auth::hash_password("initial-password")
                .await
                .expect("hash"),
            is_admin: true,
            role: UserRole::Admin,
            created_at: now,
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        store.upsert_user(&user).await.expect("upsert user");
        let session = Session {
            id: SessionId::new(),
            user_id: user.id,
            refresh_token_hash: Some(format!("hash-{}", uuid::Uuid::new_v4())),
            client: Some("web".into()),
            device: Some("browser".into()),
            device_id: None,
            app_version: None,
            remote_addr: None,
            created_at: now,
            last_seen_at: now,
            expires_at: now + Duration::days(30),
            locked_at: None,
        };
        store.create_session(&session).await.expect("session");
        user
    }

    #[test]
    fn parses_username_and_flags() {
        let parsed = parse_reset_args(&["alice".into(), "--password-stdin".into()])
            .expect("parse")
            .expect("args");
        assert_eq!(parsed.username, "alice");
        assert!(parsed.password_stdin);
        assert!(parse_reset_args(&[]).is_err());
        assert!(parse_reset_args(&["--unknown".into()]).is_err());
    }

    #[tokio::test]
    async fn resets_password_in_plain_and_encrypted_databases() {
        for encrypted in [false, true] {
            let dir = TempDir::new().expect("tempdir");
            let db_path = dir.path().join("noflex.db");
            let key = if encrypted {
                let k = crate::database_key::database_key(dir.path(), &db_path, true)
                    .expect("create key")
                    .expect("key present");
                Some(*k.as_bytes())
            } else {
                None
            };
            {
                let store = TursoStore::open_with_options(
                    &db_path,
                    TursoOptions {
                        encryption_key: key,
                        ..TursoOptions::default()
                    },
                )
                .await
                .expect("open db");
                store.migrate().await.expect("migrate");
                seed_user(&store, "admin").await;
            }

            // Re-open the way `cli::reset_password` does, using database_key().
            let loaded_key = crate::database_key::database_key(dir.path(), &db_path, encrypted)
                .expect("reload key")
                .map(|k| *k.as_bytes());
            let store = TursoStore::open_with_options(
                &db_path,
                TursoOptions {
                    encryption_key: loaded_key,
                    ..TursoOptions::default()
                },
            )
            .await
            .expect("reopen db");
            let revoked = reset_password_in_store(&store, "admin", "recovered-pass-123")
                .await
                .expect("reset password");
            assert_eq!(revoked, 1);

            let user = store
                .get_user_by_username("admin")
                .await
                .expect("get")
                .expect("user");
            noflex_auth::verify_password("recovered-pass-123", &user.password_hash)
                .await
                .expect("new password verifies");
            assert!(
                store
                    .list_sessions_for_user(user.id)
                    .await
                    .expect("sessions")
                    .is_empty()
            );
        }
    }
}
