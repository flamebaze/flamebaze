use crate::admin_store::AdminStore;
use crate::config::ConsoleConfig;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "flamebaze-console", about = "Flamebaze Console Service & CLI")]
pub struct Cli {
    #[arg(short, long, help = "Path to configuration file")]
    pub config: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    #[command(about = "Start the console HTTP server (default)")]
    Serve,

    #[command(subcommand, about = "Manage administrator accounts")]
    Admin(AdminCommands),
}

#[derive(Subcommand, Debug)]
pub enum AdminCommands {
    #[command(about = "Create a new administrator account")]
    Create {
        #[arg(help = "Username for the administrator")]
        username: String,

        #[arg(short, long, default_value = "superadmin", help = "Role")]
        role: String,
    },

    #[command(about = "Reset an administrator's password")]
    ResetPassword {
        #[arg(help = "Username to reset")]
        username: String,
    },

    #[command(about = "List all registered administrators")]
    List,
}

pub fn run_cli_command(cli: &Cli, cfg: &ConsoleConfig) -> anyhow::Result<bool> {
    if matches!(&cli.command, None | Some(Commands::Serve)) {
        return Ok(false);
    }

    let db_path = cfg.data_dir.join("flamebaze.db");
    ensure_writable_or_elevate(&db_path)?;

    let store = AdminStore::new(&db_path)?;

    match &cli.command {
        None | Some(Commands::Serve) => Ok(false),
        Some(Commands::Admin(AdminCommands::Create { username, role })) => {
            println!("Creating administrator: {}", username);
            let p1 = rpassword::prompt_password("Enter password (min 10 characters): ")?;
            if p1.len() < 10 {
                anyhow::bail!("Password must be at least 10 characters long");
            }
            let p2 = rpassword::prompt_password("Confirm password: ")?;
            if p1 != p2 {
                anyhow::bail!("Passwords do not match");
            }
            let rec = store.create_admin(username, &p1, role)?;
            println!(
                "Successfully created admin '{}' (ID: {}).",
                rec.username, rec.id
            );
            Ok(true)
        }
        Some(Commands::Admin(AdminCommands::ResetPassword { username })) => {
            println!("Resetting password for: {}", username);
            let p1 = rpassword::prompt_password("Enter new password (min 10 characters): ")?;
            if p1.len() < 10 {
                anyhow::bail!("Password must be at least 10 characters long");
            }
            let p2 = rpassword::prompt_password("Confirm new password: ")?;
            if p1 != p2 {
                anyhow::bail!("Passwords do not match");
            }
            store.reset_password(username, &p1)?;
            println!(
                "Password for '{}' successfully reset. Existing sessions revoked.",
                username
            );
            Ok(true)
        }
        Some(Commands::Admin(AdminCommands::List)) => {
            let admins = store.list_admins()?;
            if admins.is_empty() {
                println!("No administrators registered yet.");
                println!("Run: flamebaze-console admin create <username>");
            } else {
                println!(
                    "{:<24} {:<16} {:<12} {:<8}",
                    "ID", "USERNAME", "ROLE", "DISABLED"
                );
                println!("{}", "-".repeat(64));
                for a in admins {
                    println!(
                        "{:<24} {:<16} {:<12} {:<8}",
                        a.id, a.username, a.role, a.disabled
                    );
                }
            }
            Ok(true)
        }
    }
}

fn ensure_writable_or_elevate(db_path: &PathBuf) -> anyhow::Result<()> {
    let permission_denied = if db_path.exists() {
        matches!(
            std::fs::OpenOptions::new().write(true).open(db_path),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied
        )
    } else if let Some(parent) = db_path.parent() {
        if parent.exists() {
            let probe = parent.join(format!(".flamebaze-write-probe-{}", std::process::id()));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe)
            {
                Ok(_) => {
                    let _ = std::fs::remove_file(&probe);
                    false
                }
                Err(e) => e.kind() == std::io::ErrorKind::PermissionDenied,
            }
        } else {
            false
        }
    } else {
        false
    };

    if !permission_denied {
        return Ok(());
    }

    #[cfg(unix)]
    {
        if std::env::var_os("FLAMEBAZE_ELEVATED").is_none() {
            if let Ok(exe) = std::env::current_exe() {
                let target_user = if std::fs::read_to_string("/etc/passwd")
                    .map(|s| s.lines().any(|l| l.starts_with("flamebaze:")))
                    .unwrap_or(false)
                {
                    Some("flamebaze")
                } else {
                    None
                };

                let mut cmd = std::process::Command::new("sudo");
                if let Some(user) = target_user {
                    cmd.args(["-u", user]);
                }
                cmd.arg("env")
                    .arg("FLAMEBAZE_ELEVATED=1")
                    .arg(&exe)
                    .args(std::env::args_os().skip(1));

                if let Ok(status) = cmd.status() {
                    std::process::exit(status.code().unwrap_or(1));
                }
            }
        }
    }

    #[cfg(unix)]
    anyhow::bail!(
        "Permission denied writing to '{}'. Run with: sudo -u flamebaze {}",
        db_path.display(),
        std::env::args().collect::<Vec<_>>().join(" ")
    );

    #[cfg(not(unix))]
    anyhow::bail!(
        "Permission denied writing to '{}'. Check folder permissions or run from an elevated Administrator terminal.",
        db_path.display()
    );
}
