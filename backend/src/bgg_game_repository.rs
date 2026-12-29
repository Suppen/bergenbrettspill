use anyhow::Result;
use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
};

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::bgg_game::BGGGame;

/// Get the current unix timestamp in seconds
fn unix_timestamp() -> i64 {
    chrono::Utc::now().timestamp()
}

#[derive(Clone)]
pub struct BGGGameRepository {
    db: Arc<Mutex<Connection>>,
}

impl BGGGameRepository {
    pub fn new(db: Arc<Mutex<Connection>>) -> Self {
        Self { db }
    }

    pub fn upsert(&self, game: &BGGGame) -> Result<()> {
        let mut connection = self.db.lock().unwrap();

        let tx = connection.transaction()?;

        // Upsert the game itself
        tx.execute(
         "INSERT OR REPLACE INTO bgg_games (id, thumbnail_url, bgg_url, title, players_min, players_max, playtime_avg, playtime_min, playtime_max, updated_time) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
         params![game.id, game.thumbnail_url, game.bgg_url, game.title, game.players_min, game.players_max, game.playtime_avg, game.playtime_min, game.playtime_max, unix_timestamp()])?;

        // Upsert the expands list
        tx.execute(
            "DELETE FROM bgg_expands WHERE game_id = ?",
            params![game.id],
        )?;
        for expands_id in &game.expands_ids {
            tx.execute(
                "INSERT INTO bgg_expands (game_id, expands_game_id) VALUES (?, ?)",
                params![game.id, expands_id],
            )?;
        }

        tx.commit()?;

        Ok(())
    }

    /// Delete all games (and their expansion links) whose ID is not in `ids_to_keep`.
    pub fn prune(&self, ids_to_keep: &HashSet<i64>) -> Result<()> {
        let mut connection = self.db.lock().unwrap();

        let tx = connection.transaction()?;

        // An empty set gives `NOT IN ()`, which SQLite accepts and treats as
        // true for every row, so it deletes everything.
        let placeholders = ids_to_keep
            .iter()
            .map(|_| "?")
            .collect::<Vec<_>>()
            .join(", ");

        // FK enforcement is off by default in SQLite, so clean up
        // expansion links explicitly before deleting the games.
        tx.execute(
            &format!("DELETE FROM bgg_expands WHERE game_id NOT IN ({})", placeholders),
            params_from_iter(ids_to_keep.iter()),
        )?;
        tx.execute(
            &format!("DELETE FROM bgg_games WHERE id NOT IN ({})", placeholders),
            params_from_iter(ids_to_keep.iter()),
        )?;

        tx.commit()?;

        Ok(())
    }

    pub fn get_all(&self) -> Result<Vec<BGGGame>> {
        let connection = self.db.lock().unwrap();

        let mut games_stmt = connection.prepare("SELECT id, thumbnail_url, bgg_url, title, players_min, players_max, playtime_avg, playtime_min, playtime_max FROM bgg_games")?;

        let mut expands_stmt =
            connection.prepare("SELECT expands_game_id FROM bgg_expands WHERE game_id = ?")?;

        let games_iter = games_stmt.query_map(params![], |row| {
            let id = row.get::<_, i64>(0)?;

            let expands_iter = expands_stmt.query_map(params![id], |row| row.get::<_, i64>(0))?;
            let mut expands = HashSet::new();
            for expands_id in expands_iter {
                expands.insert(expands_id?);
            }

            let game = BGGGame {
                id,
                thumbnail_url: row.get::<_, Option<String>>(1)?,
                bgg_url: row.get::<_, String>(2)?,
                title: row.get::<_, String>(3)?,
                players_min: row.get::<_, u8>(4)?,
                players_max: row.get::<_, u8>(5)?,
                playtime_avg: row.get::<_, u16>(6)?,
                playtime_min: row.get::<_, u16>(7)?,
                playtime_max: row.get::<_, u16>(8)?,
                expands_ids: expands,
            };

            Ok(game)
        })?;

        let mut games = Vec::new();
        for game in games_iter {
            games.push(game?);
        }

        Ok(games)
    }

    /// Get the IDs of all games that have not been updated in the last `max_age` seconds
    ///
    /// # Arguments
    /// * `max_age` - The maximum age of a game in seconds
    ///
    /// # Returns
    /// A list of game IDs
    pub fn get_ids_of_stale(&self, max_age: i64) -> Result<HashSet<i64>> {
        let connection = self.db.lock().unwrap();

        let stale_timestamp = unix_timestamp() - max_age;

        let mut stmt = connection.prepare("SELECT id FROM bgg_games WHERE updated_time < ?")?;

        let id_iter = stmt.query_map(params![stale_timestamp], |row| row.get::<_, i64>(0))?;

        let mut stale_ids = HashSet::new();
        for id in id_iter {
            stale_ids.insert(id?);
        }

        Ok(stale_ids)
    }

    /// Get the IDs of all games in the database
    ///
    /// # Returns
    /// A set of IDs of all games in the database
    pub fn get_ids(&self) -> Result<HashSet<i64>> {
        let connection = self.db.lock().unwrap();

        let mut stmt = connection.prepare("SELECT id FROM bgg_games")?;

        let id_iter = stmt.query_map(params![], |row| row.get::<_, i64>(0))?;

        let mut ids = HashSet::new();
        for id in id_iter {
            ids.insert(id?);
        }

        Ok(ids)
    }

    /// Whether the collection has not been synced in the last `max_age` seconds,
    /// or never has been
    pub fn is_collection_stale(&self, max_age: i64) -> Result<bool> {
        let connection = self.db.lock().unwrap();

        let synced_time = connection
            .query_row(
                "SELECT synced_time FROM bgg_collection_sync WHERE id = 1",
                params![],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;

        Ok(match synced_time {
            Some(synced_time) => synced_time < unix_timestamp() - max_age,
            None => true,
        })
    }

    /// Record that the collection was synced just now
    pub fn mark_collection_synced(&self) -> Result<()> {
        let connection = self.db.lock().unwrap();

        connection.execute(
            "INSERT OR REPLACE INTO bgg_collection_sync (id, synced_time) VALUES (1, ?)",
            params![unix_timestamp()],
        )?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bgg_game::BGGGame;
    use crate::db::setup_db;

    fn test_repo() -> BGGGameRepository {
        let conn = Connection::open_in_memory().unwrap();
        setup_db(&conn).unwrap();
        BGGGameRepository::new(Arc::new(Mutex::new(conn)))
    }

    fn sample_game(id: i64) -> BGGGame {
        BGGGame {
            id,
            thumbnail_url: Some(format!("https://example.com/{id}.png")),
            bgg_url: format!("https://boardgamegeek.com/boardgame/{id}"),
            title: format!("Game {id}"),
            players_min: 2,
            players_max: 4,
            playtime_avg: 60,
            playtime_min: 30,
            playtime_max: 90,
            expands_ids: HashSet::from([id + 1000]),
        }
    }

    #[test]
    fn upsert_then_get_all_roundtrips() {
        let repo = test_repo();

        repo.upsert(&sample_game(1)).unwrap();
        repo.upsert(&sample_game(2)).unwrap();

        let mut games = repo.get_all().unwrap();
        games.sort_by_key(|g| g.id);

        assert_eq!(games, vec![sample_game(1), sample_game(2)]);
    }

    #[test]
    fn reupsert_replaces_expands() {
        let repo = test_repo();

        repo.upsert(&sample_game(1)).unwrap();

        let mut updated = sample_game(1);
        updated.expands_ids = HashSet::new();
        repo.upsert(&updated).unwrap();

        let games = repo.get_all().unwrap();
        assert_eq!(games.len(), 1);
        assert!(games[0].expands_ids.is_empty());
    }

    #[test]
    fn prune_removes_games_not_in_keep_set() {
        let repo = test_repo();

        repo.upsert(&sample_game(1)).unwrap();
        repo.upsert(&sample_game(2)).unwrap();

        repo.prune(&HashSet::from([2])).unwrap();

        assert_eq!(repo.get_all().unwrap(), vec![sample_game(2)]);
        assert_eq!(repo.get_ids().unwrap(), HashSet::from([2]));
    }

    #[test]
    fn prune_with_empty_keep_set_removes_everything() {
        let repo = test_repo();

        repo.upsert(&sample_game(1)).unwrap();
        repo.upsert(&sample_game(2)).unwrap();

        repo.prune(&HashSet::new()).unwrap();

        assert!(repo.get_all().unwrap().is_empty());
        assert!(repo.get_ids().unwrap().is_empty());
    }

    #[test]
    fn get_ids_returns_all_ids() {
        let repo = test_repo();

        repo.upsert(&sample_game(1)).unwrap();
        repo.upsert(&sample_game(2)).unwrap();

        assert_eq!(repo.get_ids().unwrap(), HashSet::from([1, 2]));
    }

    #[test]
    fn freshly_upserted_games_are_not_stale() {
        let repo = test_repo();

        repo.upsert(&sample_game(1)).unwrap();

        assert!(repo
            .get_ids_of_stale(chrono::Duration::weeks(1).num_seconds())
            .unwrap()
            .is_empty());
        // A negative max_age makes everything stale
        assert_eq!(repo.get_ids_of_stale(-1).unwrap(), HashSet::from([1]));
    }

    #[test]
    fn collection_is_stale_until_synced() {
        let repo = test_repo();
        let week = chrono::Duration::weeks(1).num_seconds();

        assert!(repo.is_collection_stale(week).unwrap());

        repo.mark_collection_synced().unwrap();
        assert!(!repo.is_collection_stale(week).unwrap());
        // A negative max_age makes it stale
        assert!(repo.is_collection_stale(-1).unwrap());

        // Marking again replaces the single row rather than violating the id = 1 check
        repo.mark_collection_synced().unwrap();
        assert!(!repo.is_collection_stale(week).unwrap());
    }
}
