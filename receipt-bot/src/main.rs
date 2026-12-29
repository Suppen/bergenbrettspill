mod apps_script;
mod bot;
mod ledger;
mod receipt;
mod summary;

use std::sync::Arc;

use anyhow::{bail, Context, Result};
use chrono::{Datelike, Utc};
use chrono_tz::Europe::Oslo;
use serenity::all::{ChannelId, Client, GatewayIntents};

use apps_script::AppsScript;
use bot::{Bot, Handler};
use ledger::Ledger;

/// Reads an environment variable. Docker compose sets missing ones to empty strings, so those count as missing.
fn required_env(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .with_context(|| format!("No {name} provided"))
}

#[tokio::main]
async fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        None => run(apps_script_ledger().await?).await,
        Some("dry-run") => {
            println!("Dry run: receipts are printed here, and nothing is sent to Google");
            run(Ledger::DryRun).await
        }
        Some("summary") => print_summary().await,
        Some(command) => {
            bail!("Unknown command \"{command}\". Use \"dry-run\", \"summary\", or nothing to run the bot")
        }
    }
}

async fn apps_script_ledger() -> Result<Ledger> {
    let script = AppsScript::connect(
        required_env("APPS_SCRIPT_URL")?,
        required_env("APPS_SCRIPT_PASSWORD")?,
        required_env("GOOGLE_FOLDER_ID")?,
        required_env("GOOGLE_SPREADSHEET_ID")?,
    )
    .await
    .context("Could not connect to Google Drive")?;
    Ok(Ledger::AppsScript(script))
}

/// Prints the summary for the current month so far, without involving Discord
async fn print_summary() -> Result<()> {
    let today = Utc::now().with_timezone(&Oslo).date_naive();
    let rows = apps_script_ledger().await?.rows().await?.unwrap_or_default();
    println!(
        "{}",
        summary::summarize(&rows, today.year(), today.month())
    );
    Ok(())
}

async fn run(ledger: Ledger) -> Result<()> {
    let token = required_env("DISCORD_TOKEN")?;
    let channel_id: u64 = required_env("DISCORD_CHANNEL_ID")?
        .parse()
        .ok()
        .filter(|id| *id != 0)
        .context("Invalid DISCORD_CHANNEL_ID")?;
    let year: i32 = required_env("RECEIPT_YEAR")?
        .parse()
        .context("Invalid RECEIPT_YEAR")?;

    let bot = Arc::new(Bot::new(&token, ChannelId::new(channel_id), year, ledger).await?);

    let intents = GatewayIntents::GUILDS
        | GatewayIntents::GUILD_MESSAGES
        | GatewayIntents::MESSAGE_CONTENT;
    let mut client = Client::builder(&token, intents)
        .event_handler(Handler(bot.clone()))
        .await?;

    tokio::spawn(async move { bot.scan_forever().await });
    client.start().await?;
    Ok(())
}
