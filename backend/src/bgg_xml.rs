//! Parsing of BoardGameGeek XML API responses.
//!
//! The BGG XML is mapped onto plain serde structs, so `quick_xml::de` does the
//! event handling and this module only describes the shape of the data.

use std::collections::HashSet;

use anyhow::{anyhow, Result};
use serde::Deserialize;

use crate::bgg_game::BGGGame;

/// Root of a `xmlapi2/collection` response.
#[derive(Debug, Deserialize)]
struct Collection {
    #[serde(rename = "item", default)]
    items: Vec<CollectionItem>,
}

// The DTOs deliberately keep IDs and numbers as strings, and every field has a
// default: deserialization then only fails on malformed XML, and each item is
// converted (and validated) individually so one bad item cannot discard the
// whole batch.
#[derive(Debug, Deserialize)]
struct CollectionItem {
    #[serde(rename = "@objectid", default)]
    object_id: String,
}

/// Root of a `xmlapi2/thing` response.
#[derive(Debug, Deserialize)]
struct ThingList {
    #[serde(rename = "item", default)]
    items: Vec<Thing>,
}

/// A single `<item>` in a `xmlapi2/thing` response.
#[derive(Debug, Deserialize)]
struct Thing {
    #[serde(rename = "@id", default)]
    id: String,
    #[serde(default)]
    thumbnail: Option<String>,
    #[serde(rename = "name", default)]
    names: Vec<NamedValue>,
    #[serde(default)]
    minplayers: Option<Valued>,
    #[serde(default)]
    maxplayers: Option<Valued>,
    #[serde(default)]
    playingtime: Option<Valued>,
    #[serde(default)]
    minplaytime: Option<Valued>,
    #[serde(default)]
    maxplaytime: Option<Valued>,
    #[serde(rename = "link", default)]
    links: Vec<Link>,
}

/// An empty element carrying its data in a `value` attribute,
/// e.g. `<minplayers value="2"/>`.
#[derive(Debug, Deserialize)]
struct Valued {
    #[serde(rename = "@value", default)]
    value: String,
}

/// An empty element carrying its data in attributes,
/// e.g. `<name type="primary" value="Catan"/>`.
#[derive(Debug, Deserialize)]
struct NamedValue {
    #[serde(rename = "@type", default)]
    kind: String,
    #[serde(rename = "@value", default)]
    value: String,
}

/// A `<link>` element, e.g. an expansion relation.
#[derive(Debug, Deserialize)]
struct Link {
    #[serde(rename = "@type", default)]
    kind: String,
    #[serde(rename = "@id", default)]
    id: String,
    #[serde(rename = "@inbound", default)]
    inbound: Option<String>,
}

/// Parse the game IDs from a `xmlapi2/collection` response.
///
/// Items with an unparseable ID are skipped.
pub fn parse_game_ids(xml: &str) -> Result<HashSet<i64>> {
    let collection: Collection = quick_xml::de::from_str(xml)?;

    Ok(collection
        .items
        .iter()
        .filter_map(|item| match item.object_id.parse() {
            Ok(id) => Some(id),
            Err(_) => {
                eprintln!(
                    "Skipping collection item with invalid ID \"{}\"",
                    item.object_id
                );
                None
            }
        })
        .collect())
}

/// Parse the games from a `xmlapi2/thing` response.
///
/// Only fails on malformed XML; individual games that fail validation
/// (e.g. a non-numeric ID) are skipped so one bad game cannot discard
/// the rest of the batch.
pub fn parse_games(xml: &str) -> Result<Vec<BGGGame>> {
    let list: ThingList = quick_xml::de::from_str(xml)?;

    let mut games = Vec::with_capacity(list.items.len());
    for item in list.items {
        match item.into_game() {
            Ok(game) => games.push(game),
            Err(err) => eprintln!("Skipping game with invalid data: {}", err),
        }
    }

    Ok(games)
}

/// Parse an optional `value` attribute as a number.
///
/// A missing element or empty value gives 0. A value that is present but
/// doesn't parse (including one out of range for `T`) is an error, rather
/// than silently becoming 0.
fn parse_valued<T>(valued: Option<Valued>, field: &str) -> Result<T>
where
    T: std::str::FromStr + Default,
{
    match valued {
        Some(Valued { value }) if !value.is_empty() => value
            .parse()
            .map_err(|_| anyhow!("invalid {field} \"{value}\"")),
        _ => Ok(T::default()),
    }
}

impl Thing {
    fn into_game(self) -> Result<BGGGame> {
        let id: i64 = self
            .id
            .parse()
            .map_err(|_| anyhow!("invalid game ID \"{}\"", self.id))?;

        let title = self
            .names
            .iter()
            .find(|name| name.kind == "primary" && !name.value.is_empty())
            .map(|name| name.value.clone())
            .ok_or_else(|| anyhow!("game {id} has no primary name"))?;

        let expands_ids = self
            .links
            .iter()
            .filter(|link| {
                link.kind == "boardgameexpansion" && link.inbound.as_deref() == Some("true")
            })
            .filter_map(|link| link.id.parse().ok())
            .collect();

        Ok(BGGGame {
            id,
            thumbnail_url: self.thumbnail.filter(|url| !url.is_empty()),
            bgg_url: format!("https://boardgamegeek.com/boardgame/{}", id),
            title,
            players_min: parse_valued(self.minplayers, "minplayers")?,
            players_max: parse_valued(self.maxplayers, "maxplayers")?,
            playtime_avg: parse_valued(self.playingtime, "playingtime")?,
            playtime_min: parse_valued(self.minplaytime, "minplaytime")?,
            playtime_max: parse_valued(self.maxplaytime, "maxplaytime")?,
            expands_ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COLLECTION_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<items totalitems="2" termsofuse="https://boardgamegeek.com/xmlapi/termsofuse">
  <item objecttype="thing" objectid="13" subtype="boardgame" collid="123">
    <name sortindex="1">Catan</name>
  </item>
  <item objecttype="thing" objectid="266192" subtype="boardgame" collid="456">
    <name sortindex="1">Catan: Junior</name>
  </item>
</items>"#;

    const THING_XML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<items termsofuse="https://boardgamegeek.com/xmlapi/termsofuse">
  <item type="boardgame" id="13">
    <thumbnail>https://cf.geekdo-images.com/thumb.png</thumbnail>
    <image>https://cf.geekdo-images.com/image.png</image>
    <name type="primary" sortindex="1" value="Catan"/>
    <name type="alternate" sortindex="1" value="Die Siedler von Catan"/>
    <description>Some description</description>
    <yearpublished value="1995"/>
    <minplayers value="3"/>
    <maxplayers value="4"/>
    <playingtime value="120"/>
    <minplaytime value="60"/>
    <maxplaytime value="120"/>
    <link type="boardgamecategory" id="1021" value="Economic"/>
    <link type="boardgameexpansion" id="325" value="Catan: Seafarers"/>
    <link type="boardgameexpansion" id="926" value="Catan: Cities &amp; Knights"/>
  </item>
  <item type="boardgameexpansion" id="325">
    <thumbnail>https://cf.geekdo-images.com/seafarers.png</thumbnail>
    <name type="primary" sortindex="1" value="Catan: Seafarers"/>
    <minplayers value="3"/>
    <maxplayers value="4"/>
    <playingtime value="90"/>
    <minplaytime value="60"/>
    <maxplaytime value="90"/>
    <link type="boardgamecategory" id="1021" value="Economic"/>
    <link type="boardgameexpansion" id="13" value="Catan" inbound="true"/>
  </item>
</items>"#;

    #[test]
    fn parses_collection_game_ids() {
        let ids = parse_game_ids(COLLECTION_XML).unwrap();

        assert_eq!(ids, HashSet::from([13, 266192]));
    }

    #[test]
    fn parses_games() {
        let games = parse_games(THING_XML).unwrap();

        assert_eq!(games.len(), 2);

        let catan = &games[0];
        assert_eq!(catan.id, 13);
        assert_eq!(catan.title, "Catan");
        assert_eq!(
            catan.thumbnail_url.as_deref(),
            Some("https://cf.geekdo-images.com/thumb.png")
        );
        assert_eq!(catan.bgg_url, "https://boardgamegeek.com/boardgame/13");
        assert_eq!(catan.players_min, 3);
        assert_eq!(catan.players_max, 4);
        assert_eq!(catan.playtime_avg, 120);
        assert_eq!(catan.playtime_min, 60);
        assert_eq!(catan.playtime_max, 120);
        // A base game's links to its expansions are not inbound,
        // so it expands nothing
        assert!(catan.expands_ids.is_empty());

        let seafarers = &games[1];
        assert_eq!(seafarers.id, 325);
        assert_eq!(seafarers.title, "Catan: Seafarers");
        // The expansion's link back to its base game is inbound
        assert_eq!(seafarers.expands_ids, HashSet::from([13]));
    }

    #[test]
    fn rejects_malformed_xml() {
        assert!(parse_games("this is not xml").is_err());
        assert!(parse_game_ids("<items><item").is_err());
    }

    #[test]
    fn skips_items_with_invalid_ids() {
        let xml = r#"<items>
  <item objecttype="thing" objectid="13"/>
  <item objecttype="thing" objectid="abc"/>
</items>"#;
        let ids = parse_game_ids(xml).unwrap();

        assert_eq!(ids, HashSet::from([13]));
    }

    #[test]
    fn skips_bad_game_without_discarding_batch() {
        let xml = r#"<items>
  <item type="boardgame" id="13">
    <name type="primary" value="Catan"/>
  </item>
  <item type="boardgame" id="not-a-number">
    <name type="primary" value="Broken"/>
  </item>
  <item type="boardgame" id="266192">
    <name type="primary" value="Catan: Junior"/>
  </item>
</items>"#;
        let games = parse_games(xml).unwrap();

        let ids: HashSet<i64> = games.iter().map(|g| g.id).collect();
        assert_eq!(ids, HashSet::from([13, 266192]));
    }

    #[test]
    fn parses_empty_collection() {
        let ids = parse_game_ids(r#"<items totalitems="0"></items>"#).unwrap();

        assert!(ids.is_empty());
    }

    #[test]
    fn parses_empty_thing_list() {
        let games = parse_games(r#"<items termsofuse="x"></items>"#).unwrap();

        assert!(games.is_empty());
    }

    #[test]
    fn missing_optional_fields_get_defaults() {
        let xml = r#"<items><item type="boardgame" id="42">
  <name type="primary" value="Sparse"/>
  <minplayers value=""/>
</item></items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.id, 42);
        assert_eq!(game.bgg_url, "https://boardgamegeek.com/boardgame/42");
        assert_eq!(game.title, "Sparse");
        assert_eq!(game.thumbnail_url, None);
        assert_eq!(game.players_min, 0);
        assert_eq!(game.players_max, 0);
        assert_eq!(game.playtime_avg, 0);
        assert!(game.expands_ids.is_empty());
    }

    #[test]
    fn unescapes_xml_entities() {
        let xml = r#"<items><item type="boardgame" id="7">
  <name type="primary" value="Tom &amp; Jerry &lt;3"/>
</item></items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games[0].title, "Tom & Jerry <3");
    }

    #[test]
    fn ignores_expansion_links_without_inbound() {
        let xml = r#"<items><item type="boardgame" id="1">
  <name type="primary" value="Game"/>
  <link type="boardgameexpansion" id="10" value="Outbound expansion"/>
  <link type="boardgameexpansion" id="20" inbound="false" value="Not inbound"/>
  <link type="boardgameexpansion" id="25" inbound="garbage" value="Unknown inbound"/>
  <link type="boardgameexpansion" id="30" inbound="true" value="Real expansion"/>
</item></items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games[0].expands_ids, HashSet::from([30]));
    }

    #[test]
    fn skips_game_without_primary_name() {
        let xml = r#"<items>
  <item type="boardgame" id="1">
    <name type="alternate" value="Only an alternate name"/>
  </item>
  <item type="boardgame" id="2">
    <name type="primary" value=""/>
  </item>
  <item type="boardgame" id="3">
    <name type="primary" value="Kept"/>
  </item>
</items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, 3);
    }

    #[test]
    fn skips_game_with_out_of_range_or_invalid_number() {
        let xml = r#"<items>
  <item type="boardgame" id="1">
    <name type="primary" value="Too many players"/>
    <maxplayers value="300"/>
  </item>
  <item type="boardgame" id="2">
    <name type="primary" value="Too long"/>
    <playingtime value="70000"/>
  </item>
  <item type="boardgame" id="3">
    <name type="primary" value="Garbage"/>
    <minplaytime value="soon"/>
  </item>
  <item type="boardgame" id="4">
    <name type="primary" value="Kept"/>
    <maxplayers value="255"/>
  </item>
</items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, 4);
        assert_eq!(games[0].players_max, 255);
    }

    #[test]
    fn missing_attributes_skip_only_the_affected_item() {
        // A link without an id must not fail the whole batch
        let xml = r#"<items>
  <item type="boardgame" id="1">
    <name type="primary" value="Odd links"/>
    <link type="boardgameexpansion" inbound="true"/>
    <link id="5" inbound="true"/>
  </item>
  <item>
    <name type="primary" value="No id"/>
  </item>
</items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, 1);
        assert!(games[0].expands_ids.is_empty());

        let ids = parse_game_ids(r#"<items><item objecttype="thing"/></items>"#).unwrap();
        assert!(ids.is_empty());
    }

    #[test]
    fn collects_names_and_links_split_by_other_elements() {
        // Needs quick-xml's `overlapped-lists` feature
        let xml = r#"<items><item type="boardgame" id="1">
  <name type="alternate" value="Alt"/>
  <description>between names</description>
  <name type="primary" value="Primary"/>
  <link type="boardgameexpansion" id="10" inbound="true"/>
  <minage value="10"/>
  <link type="boardgameexpansion" id="20" inbound="true"/>
</item></items>"#;
        let games = parse_games(xml).unwrap();

        assert_eq!(games[0].title, "Primary");
        assert_eq!(games[0].expands_ids, HashSet::from([10, 20]));
    }
}
