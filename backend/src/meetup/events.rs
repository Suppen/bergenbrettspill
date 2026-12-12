use crate::meetup::graphql::events as events_query;
use anyhow::{anyhow, Result};
use graphql_client::{GraphQLQuery, Response};

use crate::event::Event;

use super::graphql::{events::EventsGroupByUrlnameEventsEdgesNode, Events};

impl TryFrom<EventsGroupByUrlnameEventsEdgesNode> for Event {
    type Error = anyhow::Error;

    fn try_from(node: EventsGroupByUrlnameEventsEdgesNode) -> Result<Self, Self::Error> {
        Ok(Event {
            id: node.id,
            name: node.title,
            time: node.date_time.ok_or(anyhow!("Invalid start time"))?,
            link: node.event_url,
        })
    }
}

pub async fn get_events() -> Result<Vec<Event>> {
    let variables = events_query::Variables {
        urlname: String::from("bergen-brettspillklubb"),
    };

    let query = Events::build_query(variables);

    let client = reqwest::Client::new();
    let res = client
        .post("https://api.meetup.com/gql-ext")
        .json(&query)
        .send()
        .await?;
    let response_body: Response<events_query::ResponseData> = res.json().await?;

    response_body
        .data
        .ok_or(anyhow!("No data"))?
        .group_by_urlname
        .ok_or(anyhow!("Group not found"))?
        .events
        .edges
        .into_iter()
        .map(|edge| edge.node.try_into())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, TimeZone, Utc};

    fn node(date_time: Option<DateTime<Utc>>) -> EventsGroupByUrlnameEventsEdgesNode {
        EventsGroupByUrlnameEventsEdgesNode {
            id: "abc123".to_string(),
            title: "Spillkveld på Nordnes".to_string(),
            event_url: "https://www.meetup.com/bergen-brettspillklubb/events/abc123".to_string(),
            date_time,
            max_tickets: Some(20),
        }
    }

    #[test]
    fn converts_node_to_event() {
        let time = Utc.with_ymd_and_hms(2025, 1, 15, 17, 30, 0).unwrap();

        let event = Event::try_from(node(Some(time))).unwrap();

        assert_eq!(event.id, "abc123");
        assert_eq!(event.name, "Spillkveld på Nordnes");
        assert_eq!(event.time, time);
        assert_eq!(
            event.link,
            "https://www.meetup.com/bergen-brettspillklubb/events/abc123"
        );
    }

    #[test]
    fn rejects_node_without_start_time() {
        assert!(Event::try_from(node(None)).is_err());
    }
}
