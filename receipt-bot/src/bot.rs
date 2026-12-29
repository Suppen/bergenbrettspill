//! The Discord side: finds receipt posts, and reports their status with reactions.
//!
//! The bot's own reactions are its only memory of which messages it has handled, so it needs no database.

use std::{sync::Arc, time::Duration};

use anyhow::{anyhow, Context as _, Result};
use chrono::{DateTime, Datelike, NaiveDate};
use chrono_tz::Europe::Oslo;
use serenity::{
    all::{
        ChannelId, Context, EventHandler, GetMessages, GuildId, Http, Message, MessageId,
        MessageUpdateEvent, Ready, Timestamp, UserId,
    },
    async_trait,
    model::channel::ReactionType,
};
use tokio::sync::Mutex;

use crate::{
    ledger::{Attachment, Entry, Ledger},
    receipt,
};

/// The receipt is stored
const DONE: char = '✅';
/// The post is not a valid receipt, and the author has been told why
const INVALID: char = '❌';
/// The receipt is not stored yet, because storing it failed or the bot is configured for another year. It will be retried
const RETRYING: char = '⏳';

const SCAN_INTERVAL: Duration = Duration::from_secs(15 * 60);
/// How far back to look for unhandled messages
const SCAN_WINDOW: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(60);
const PAGE_SIZE: u8 = 100;

const NEW_YEAR_GUIDE: &str =
    "https://github.com/Suppen/bergenbrettspill/blob/main/receipt-bot/README.md#new-year";

pub struct Bot {
    http: Http,
    downloader: reqwest::Client,
    ledger: Ledger,
    channel_id: ChannelId,
    guild_id: GuildId,
    /// The bot's own user
    user_id: UserId,
    /// Messages older than this were handled manually, and must be left alone
    joined_at: Timestamp,
    /// The year the ledger is for
    year: i32,
    /// Handling one message at a time prevents duplicate rows and folders
    lock: Mutex<()>,
}

impl Bot {
    pub async fn new(
        token: &str,
        channel_id: ChannelId,
        year: i32,
        ledger: Ledger,
    ) -> Result<Self> {
        let http = Http::new(token);

        let guild_id = http
            .get_channel(channel_id)
            .await
            .context("Could not access the Discord channel. Is the bot added to it?")?
            .guild()
            .ok_or_else(|| anyhow!("The Discord channel is not in a server"))?
            .guild_id;
        let user_id = http.get_current_user().await?.id;
        let joined_at = http
            .get_member(guild_id, user_id)
            .await?
            .joined_at
            .ok_or_else(|| anyhow!("Discord did not say when the bot joined the server"))?;

        Ok(Self {
            http,
            downloader: reqwest::Client::builder()
                .timeout(DOWNLOAD_TIMEOUT)
                .build()?,
            ledger,
            channel_id,
            guild_id,
            user_id,
            joined_at,
            year,
            lock: Mutex::new(()),
        })
    }

    /// Regularly looks for messages which were missed while offline, or which failed
    pub async fn scan_forever(&self) {
        let mut interval = tokio::time::interval(SCAN_INTERVAL);
        loop {
            interval.tick().await;
            if let Err(err) = self.scan().await {
                eprintln!("Could not scan the channel: {err:#}");
            }
        }
    }

    async fn scan(&self) -> Result<()> {
        let window_start = Timestamp::now().unix_timestamp() - SCAN_WINDOW.as_secs() as i64;

        let year_warning = self.year_warning()?;
        let mut has_warned = false;
        let mut unhandled = Vec::new();
        let mut oldest_seen: Option<MessageId> = None;
        loop {
            let mut query = GetMessages::new().limit(PAGE_SIZE);
            if let Some(id) = oldest_seen {
                query = query.before(id);
            }

            // Newest first
            let page = self.channel_id.messages(&self.http, query).await?;
            unhandled.extend(
                page.iter()
                    .filter(|message| self.is_relevant(message))
                    .map(|message| message.id),
            );

            has_warned |= page.iter().any(|message| {
                message.author.id == self.user_id && Some(&message.content) == year_warning.as_ref()
            });

            match page.last() {
                Some(last)
                    if page.len() == usize::from(PAGE_SIZE)
                        && last.timestamp > self.joined_at
                        && last.timestamp.unix_timestamp() > window_start =>
                {
                    oldest_seen = Some(last.id);
                }
                _ => break,
            }
        }

        // The warning is found again for as long as it is within the scan window, so it's repeated if nothing is done
        if let Some(warning) = year_warning.filter(|_| !has_warned) {
            self.channel_id.say(&self.http, warning).await?;
        }

        for id in unhandled.into_iter().rev() {
            self.handle(id, false).await;
        }
        Ok(())
    }

    /// What to tell the users if the bot is configured for another year than the current one
    fn year_warning(&self) -> Result<Option<String>> {
        let current_year = local_date(Timestamp::now())?.year();
        Ok((current_year != self.year).then(|| year_warning_text(self.year, current_year)))
    }

    /// Whether the message is a receipt post, valid or not, which isn't stored yet
    fn is_relevant(&self, message: &Message) -> bool {
        !message.author.bot
            && !message.attachments.is_empty()
            && message.timestamp >= self.joined_at
            && !has_reacted(message, DONE)
    }

    /// Handles a message. `just_edited` is whether this happens because the user edited it right now.
    async fn handle(&self, id: MessageId, just_edited: bool) {
        if let Err(err) = self.try_handle(id, just_edited).await {
            eprintln!("Could not handle message {id}: {err:#}");
        }
    }

    async fn try_handle(&self, id: MessageId, just_edited: bool) -> Result<()> {
        let _guard = self.lock.lock().await;

        // Always fetch the message, to get up to date text and reactions
        let message = self.channel_id.message(&self.http, id).await?;
        if !self.is_relevant(&message) {
            return Ok(());
        }

        if has_reacted(&message, INVALID) {
            // The user has already been told what's wrong. Don't repeat it until they have tried to fix it
            let complaints = self.find_replies(&message).await?;
            let edited_since = message.edited_timestamp.is_some_and(|edited| {
                !complaints.is_empty() && complaints.iter().all(|reply| edited > reply.timestamp)
            });
            if !just_edited && !edited_since {
                return Ok(());
            }
            for complaint in complaints {
                self.channel_id
                    .delete_message(&self.http, complaint.id)
                    .await?;
            }
        }

        let (receipt, attachment) = match parse_message(&message) {
            Ok(parsed) => parsed,
            Err(problem) => {
                message.reply(&self.http, help_text(&problem)).await?;
                self.set_status(&message, INVALID).await?;
                return Ok(());
            }
        };

        // Don't put receipts in the wrong year's spreadsheet. They are stored once the configuration is updated
        if self.year_warning()?.is_some() {
            if !has_reacted(&message, RETRYING) {
                self.set_status(&message, RETRYING).await?;
            }
            return Ok(());
        }

        if let Err(err) = self.store(&message, receipt, attachment).await {
            if !has_reacted(&message, RETRYING) {
                self.set_status(&message, RETRYING).await?;
            }
            return Err(err);
        }

        self.set_status(&message, DONE).await?;
        println!("Handled receipt from message {id}");
        Ok(())
    }

    /// Finds the bot's replies to a message
    async fn find_replies(&self, message: &Message) -> Result<Vec<Message>> {
        let mut replies = Vec::new();
        let mut newest_seen = message.id;
        loop {
            let query = GetMessages::new().after(newest_seen).limit(PAGE_SIZE);
            let page = self.channel_id.messages(&self.http, query).await?;
            let is_last = page.len() < usize::from(PAGE_SIZE);
            newest_seen = page.iter().map(|m| m.id).max().unwrap_or(newest_seen);

            replies.extend(page.into_iter().filter(|candidate| {
                candidate.author.id == self.user_id
                    && candidate
                        .message_reference
                        .as_ref()
                        .is_some_and(|reference| reference.message_id == Some(message.id))
            }));

            if is_last {
                return Ok(replies);
            }
        }
    }

    async fn store(
        &self,
        message: &Message,
        receipt: receipt::Receipt,
        attachment: &serenity::all::Attachment,
    ) -> Result<()> {
        let (content, content_type) = self
            .download(&attachment.url)
            .await
            .context("Could not download the file from Discord")?;

        self.ledger
            .record(Entry {
                receipt,
                uploaded_date: local_date(message.timestamp)?,
                attachment: Attachment {
                    filename: attachment.filename.clone(),
                    content_type,
                    content,
                },
                message_link: message.id.link(self.channel_id, Some(self.guild_id)),
            })
            .await
    }

    /// Downloads a file, and returns its content and type.
    ///
    /// The type and size in Discord's attachment metadata can't be trusted. They may describe a converted copy of an
    /// image, and not the file at the URL. Serenity's own `Attachment::download` is not used because it ignores the
    /// response status, so it could return an error page as the file.
    async fn download(&self, url: &str) -> reqwest::Result<(Vec<u8>, String)> {
        let response = self.downloader.get(url).send().await?.error_for_status()?;
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            // Remove parameters, as in `text/plain; charset=utf-8`
            .and_then(|value| value.split(';').next())
            .map(|value| value.trim().to_string())
            .unwrap_or_else(|| "application/octet-stream".to_string());
        Ok((response.bytes().await?.to_vec(), content_type))
    }

    /// Adds a status reaction, and removes any previous one
    async fn set_status(&self, message: &Message, status: char) -> Result<()> {
        message.react(&self.http, status).await?;
        for old in [INVALID, RETRYING] {
            if old != status && has_reacted(message, old) {
                message.delete_reaction(&self.http, None, old).await?;
            }
        }
        Ok(())
    }
}

/// Whether the bot itself has reacted with the emoji
fn has_reacted(message: &Message, emoji: char) -> bool {
    let emoji = ReactionType::from(emoji);
    message
        .reactions
        .iter()
        .any(|reaction| reaction.me && reaction.reaction_type == emoji)
}

/// Gets the receipt and its file from a message, or a description of what's wrong with it
fn parse_message(
    message: &Message,
) -> Result<(receipt::Receipt, &serenity::all::Attachment), String> {
    let [attachment] = message.attachments.as_slice() else {
        return Err(
            "Jeg kan bare ta imot én fil per melding. Slett meldingen og post én per kvittering."
                .to_string(),
        );
    };

    // Mentions look like `<@1234>` in the raw text. Replace them with names, so people can be tagged
    let mut text = message.content.clone();
    for user in &message.mentions {
        for mention in [format!("<@{}>", user.id), format!("<@!{}>", user.id)] {
            text = text.replace(&mention, user.display_name());
        }
    }

    let receipt = receipt::parse(&text).map_err(|err| err.to_string())?;
    Ok((receipt, attachment))
}

fn help_text(problem: &str) -> String {
    format!(
        "{problem}\n\
        Skriv navn, beløp og formål på hver sin linje:\n\
        ```\nKari Nordmann\n349,50\nPizza til styremøtet\n```\
        Alternativt alt på én linje, med semikolon mellom: `Kari Nordmann; 349,50; Pizza til styremøtet`\n\
        Bruk navnet `Klubben` hvis klubbens kort ble brukt. \
        Redigér meldingen, så prøver jeg igjen."
    )
}

fn year_warning_text(configured_year: i32, current_year: i32) -> String {
    format!(
        "Jeg er satt opp for {configured_year}, men nå er det {current_year}. \
        Kvitteringer får {RETRYING} og blir liggende på vent til noen har oppdatert oppsettet mitt. \
        Slik gjør du det: <{NEW_YEAR_GUIDE}>"
    )
}

/// The date in Norway
fn local_date(timestamp: Timestamp) -> Result<NaiveDate> {
    Ok(DateTime::from_timestamp(timestamp.unix_timestamp(), 0)
        .ok_or_else(|| anyhow!("Invalid message timestamp"))?
        .with_timezone(&Oslo)
        .date_naive())
}

pub struct Handler(pub Arc<Bot>);

#[async_trait]
impl EventHandler for Handler {
    async fn ready(&self, _: Context, ready: Ready) {
        println!("Connected to Discord as {}", ready.user.name);
    }

    async fn message(&self, _: Context, message: Message) {
        if message.channel_id == self.0.channel_id && self.0.is_relevant(&message) {
            self.0.handle(message.id, false).await;
        }
    }

    async fn message_update(
        &self,
        _: Context,
        _: Option<Message>,
        _: Option<Message>,
        event: MessageUpdateEvent,
    ) {
        if event.channel_id == self.0.channel_id {
            // Discord also sends this event for other changes, such as when it adds link previews
            let just_edited = event.edited_timestamp.is_some();
            self.0.handle(event.id, just_edited).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_warning_mentions_both_years() {
        let text = year_warning_text(2026, 2027);
        assert!(text.contains("satt opp for 2026"), "{text}");
        assert!(text.contains("er det 2027"), "{text}");
    }

    #[test]
    fn uses_norwegian_dates() {
        let date = |text| {
            local_date(Timestamp::parse(text).unwrap())
                .unwrap()
                .to_string()
        };
        assert_eq!(date("2026-12-31T22:59:59Z"), "2026-12-31");
        assert_eq!(date("2026-12-31T23:00:00Z"), "2027-01-01");
    }
}
