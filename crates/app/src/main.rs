//! The Port's server: binds BIND:PORT (127.0.0.1:7070 by default) and serves
//! the notes app from the Production State named by NOTES_STORAGE, with the
//! recurring jobs in process. `notes task purge|sweep` runs one job instead, and
//! `notes user add|password` manages accounts.

use std::sync::Arc;

use notes::jobs;
use notes::operator;
use notes::state::{Config, State};

/// `notes task purge|sweep` runs one recurring job against NOTES_STORAGE
/// and waits for the embedding it queues, as `bin/rails runner
/// 'RetrievalSweepJob.perform_now'` would with a job worker running.
fn task(name: &str) -> Result<(), Box<dyn std::error::Error>> {
    let task = jobs::Task::from_name(name).ok_or("usage: notes task purge|sweep")?;
    let state = State::new(Config::from_env()?)?;
    let line = task.run(&state)?;
    eprintln!("{line}");
    if !state.embedding.wait_idle(std::time::Duration::from_secs(600)) {
        return Err("embedding did not finish in 10 minutes".into());
    }
    Ok(())
}

/// `notes user add|password` against the database in NOTES_STORAGE; the app
/// may be running.
fn user(command: &str, email: &str, rest: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    let storage = std::env::var_os("NOTES_STORAGE").ok_or("NOTES_STORAGE must name the storage directory")?;
    let db = db::Database::open(std::path::Path::new(&storage), 1)?;
    match (command, rest) {
        ("password", []) => {
            operator::set_password(&db, email, &operator::read_password()?)?;
            eprintln!("{email} has a new password");
        }
        ("add", [name]) | ("add", [name, "admin"]) => {
            operator::add(&db, email, name, rest.len() == 2, &operator::read_password()?)?;
            eprintln!("{email} can now sign in");
        }
        _ => return Err("usage: notes user password EMAIL | notes user add EMAIL NAME [admin]".into()),
    }
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] => serve(),
        ["task", name] => task(name),
        ["user", command @ ("add" | "password"), email, rest @ ..] => user(command, email, rest),
        _ => Err("usage: notes [task purge|sweep | user password EMAIL | user add EMAIL NAME [admin]]".into()),
    }
}

#[tokio::main]
async fn serve() -> Result<(), Box<dyn std::error::Error>> {
    jobs::check_zone()?;
    let config = Config::from_env()?;
    let address = format!("{}:{}", config.bind, config.port);
    let state = Arc::new(State::new(config)?);
    let listener = tokio::net::TcpListener::bind(&address).await?;
    eprintln!("notes: listening on {address}");
    notes::server::serve(listener, state, shutdown()).await?;
    Ok(())
}

/// SIGTERM (systemd's stop) or SIGINT: stop accepting, let in-flight
/// requests finish, as Puma does. Background work (embedding, analysis, the
/// recurring tasks) is rebuilt from database state on the next start, so it
/// may stop between transactions.
async fn shutdown() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = match signal(SignalKind::terminate()) {
        Ok(stream) => stream,
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
            return;
        }
    };
    tokio::select! {
        _ = terminate.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    eprintln!("notes: shutting down, finishing requests in flight");
}
