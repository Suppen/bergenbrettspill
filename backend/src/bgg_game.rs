use std::collections::HashSet;
use std::time::Duration;

use anyhow::{bail, Result};
use reqwest::StatusCode;
use serde::Serialize;

use crate::bgg_game_repository::BGGGameRepository;
use crate::bgg_xml;

#[derive(Serialize, PartialEq, Eq, Debug, Clone)]
pub struct BGGGame {
    pub id: i64,
    pub thumbnail_url: Option<String>,
    pub bgg_url: String,
    pub title: String,
    pub players_min: u8,
    pub players_max: u8,
    pub playtime_avg: u16,
    pub playtime_min: u16,
    pub playtime_max: u16,
    pub expands_ids: HashSet<i64>,
}

/// Fetch the IDs of the games in the user's BGG collection.
///
/// Fails unless BGG answers 200 OK. In particular, BGG answers 202 Accepted
/// (with a `<message>` body and no items) while it prepares the collection;
/// that must not be mistaken for an empty collection.
pub async fn get_bgg_game_ids(username: &str, token: &str) -> Result<HashSet<i64>> {
    let client = reqwest::Client::new();

    let response = client
        .get(format!(
            "https://boardgamegeek.com/xmlapi2/collection?username={username}&own=1"
        ))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await?;

    let status = response.status();
    if status != StatusCode::OK {
        bail!("BGG collection request returned {status}");
    }

    let xml = response.text().await?;

    bgg_xml::parse_game_ids(&xml)
}

/// How often the background timer checks whether the cache needs syncing.
/// The sync only contacts BGG when something is stale, so most ticks cost
/// a few DB queries. This is also how long a failed fetch (e.g. rate
/// limited) waits before it is retried.
const SYNC_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// The club's games: the cache, kept in sync with BGG.
pub struct BGGGames {
    repository: BGGGameRepository,
    username: String,
    token: String,
}

impl BGGGames {
    pub fn new(repository: BGGGameRepository, username: String, token: String) -> Self {
        Self {
            repository,
            username,
            token,
        }
    }

    /// Get the club's games from the cache.
    ///
    /// The cache is kept up to date by the background timer started with
    /// [`BGGGames::start_sync_timer`].
    pub fn get_all(&self) -> Result<Vec<BGGGame>> {
        self.repository.get_all()
    }

    /// Spawn a background task that keeps the cache in sync with BGG on a
    /// timer. The first sync runs immediately, then every [`SYNC_INTERVAL`].
    pub fn start_sync_timer(&self) {
        let repository = self.repository.clone();
        let username = self.username.clone();
        let token = self.token.clone();

        actix_web::rt::spawn(async move {
            // The first tick completes immediately, so the cache is synced
            // once at startup as well
            let mut interval = actix_web::rt::time::interval(SYNC_INTERVAL);
            loop {
                interval.tick().await;
                if let Err(err) = sync_bgg_games(&repository, &username, &token).await {
                    eprintln!("Error syncing BGG games: {err}");
                }
            }
        });
    }
}

/// Bring the cache up to date with BGG, using as few requests as possible.
///
/// The collection is only fetched if it was last synced more than a week ago
/// (or never). When it is, games no longer in it are pruned and new games are
/// fetched. Independently, cached games older than a month are re-fetched.
///
/// The collection only counts as synced once every fetch succeeded, so a
/// batch that failed (e.g. rate limited) is retried on the next timer tick
/// rather than in a week. A game BGG returns but that fails validation does
/// not count as a failure, so it is retried with the next collection sync.
///
/// Leaves the cache untouched if the collection can't be fetched or comes
/// back empty.
async fn sync_bgg_games(
    bgg_game_repository: &BGGGameRepository,
    username: &str,
    token: &str,
) -> Result<()> {
    let collection_max_age = chrono::Duration::weeks(1).num_seconds();
    let game_max_age = chrono::Duration::days(30).num_seconds();

    let sync_collection = bgg_game_repository.is_collection_stale(collection_max_age)?;

    // Games in the collection that aren't cached yet. Only known when the
    // collection is synced
    let mut new_ids = HashSet::new();

    if sync_collection {
        let game_ids = get_bgg_game_ids(username, token).await?;
        if game_ids.is_empty() {
            bail!("BGG collection came back empty");
        }

        // Remove games that are no longer in the BGG collection
        if let Err(err) = bgg_game_repository.prune(&game_ids) {
            eprintln!("Error pruning games: {err}");
        }

        let existing_ids = bgg_game_repository.get_ids()?;
        new_ids = game_ids.difference(&existing_ids).copied().collect();
    }

    let stale_ids = bgg_game_repository.get_ids_of_stale(game_max_age)?;
    let ids_to_fetch = stale_ids
        .union(&new_ids)
        .map(i64::to_string)
        .collect::<Vec<_>>();

    // BoardGameGeek limits this request to 20 results. Batch them
    const BATCH_SIZE: usize = 20;

    let client = reqwest::Client::new();

    let mut all_succeeded = true;

    for ids in ids_to_fetch.chunks(BATCH_SIZE) {
        let games = match fetch_bgg_games(&client, ids, token).await {
            Ok(games) => games,
            Err(err) => {
                eprintln!("Error fetching BGG games {}: {err}", ids.join(","));
                all_succeeded = false;
                continue;
            }
        };

        for game in &games {
            if let Err(err) = bgg_game_repository.upsert(game) {
                eprintln!("Error storing game {}: {err}", game.id);
                all_succeeded = false;
            }
        }
    }

    if sync_collection && all_succeeded {
        bgg_game_repository.mark_collection_synced()?;
    }

    Ok(())
}

/// Fetch the given games from BGG.
///
/// Fails unless BGG answers 200 OK, so a rate-limit or error response is
/// reported rather than parsed as an empty batch.
async fn fetch_bgg_games(
    client: &reqwest::Client,
    ids: &[String],
    token: &str,
) -> Result<Vec<BGGGame>> {
    let response = client
        .get(format!(
            "https://boardgamegeek.com/xmlapi2/thing?type=boardgame,boardgameexpansion&id={}",
            ids.join(",")
        ))
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await?;

    let status = response.status();
    if status != StatusCode::OK {
        bail!("BGG thing request returned {status}");
    }

    let xml = response.text().await?;

    bgg_xml::parse_games(&xml)
}
