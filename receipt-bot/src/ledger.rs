//! Storage of receipts. The files go in a folder in Google Drive, and a row for each is added to a spreadsheet. Both are
//! made by humans, one set for each year.

use anyhow::Result;
use base64::{prelude::BASE64_STANDARD, Engine};
use chrono::NaiveDate;
use serde::Serialize;
use serde_json::{json, Value};

use crate::{apps_script::AppsScript, receipt::Receipt};

/// The columns in the spreadsheet. Must match `cells` and `summary::parse_row`
const HEADERS: [&str; 8] = [
    "Opplastet dato",
    "Betalingsdato",
    "Beløp",
    "Navn",
    "Formål",
    "Bilag",
    "Refundert",
    "Discord",
];

/// The values in a row in the spreadsheet. Dates are strings in ISO format.
pub type Row = Vec<Value>;

pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    pub content: Vec<u8>,
}

/// A receipt, along with where it came from
pub struct Entry {
    pub receipt: Receipt,
    /// When the receipt was posted, which may differ from the payment date
    pub uploaded_date: NaiveDate,
    pub attachment: Attachment,
    pub message_link: String,
}

/// A cell in the spreadsheet, in the format the Apps Script expects
#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
enum Cell {
    /// A date in ISO format, or an empty cell formatted as a date
    Date(Option<String>),
    /// An amount in kroner
    Amount(f64),
    Text(String),
    Link(String),
    /// Link to the uploaded file, which only the script knows
    File,
}

pub enum Ledger {
    AppsScript(AppsScript),
    /// Only prints what would have been stored
    DryRun,
}

impl Ledger {
    /// Stores a receipt. Safe to call again for the same message if it failed or was interrupted.
    pub async fn record(&self, entry: Entry) -> Result<()> {
        match self {
            Self::AppsScript(script) => script.store(script_receipt(&entry)).await,
            Self::DryRun => {
                println!("{}", describe(&entry));
                Ok(())
            }
        }
    }

    /// Gets all rows in the spreadsheet, including the header row. There is no spreadsheet in a dry run.
    pub async fn rows(&self) -> Result<Option<Vec<Row>>> {
        match self {
            Self::AppsScript(script) => script.rows().await.map(Some),
            Self::DryRun => Ok(None),
        }
    }
}

/// The receipt in the format the Apps Script expects
fn script_receipt(entry: &Entry) -> Value {
    json!({
        "messageLink": entry.message_link,
        "file": {
            "name": entry.attachment.filename,
            "contentType": entry.attachment.content_type,
            "content": BASE64_STANDARD.encode(&entry.attachment.content),
        },
        "headers": HEADERS,
        "cells": cells(entry),
    })
}

fn cells(entry: &Entry) -> [Cell; HEADERS.len()] {
    let refunded = if entry.receipt.paid_by_club() {
        Cell::Text("N/A".to_string())
    } else {
        Cell::Date(None)
    };

    [
        Cell::Date(Some(entry.uploaded_date.to_string())),
        // The payment date, which users fill in themselves if it matters
        Cell::Date(None),
        Cell::Amount(entry.receipt.amount.kroner()),
        Cell::Text(entry.receipt.name.clone()),
        Cell::Text(entry.receipt.purpose.clone()),
        Cell::File,
        refunded,
        Cell::Link(entry.message_link.clone()),
    ]
}

/// Describes what would be stored for an entry
fn describe(entry: &Entry) -> String {
    let mut lines = vec![
        "[DRY RUN] Would upload file:".to_string(),
        format!(
            "  {} ({}, {} bytes)",
            entry.attachment.filename,
            entry.attachment.content_type,
            entry.attachment.content.len()
        ),
        "[DRY RUN] Would add row to spreadsheet:".to_string(),
    ];
    lines.extend(HEADERS.iter().zip(cells(entry)).map(|(header, cell)| {
        let value = match cell {
            Cell::Date(None) => "(empty)".to_string(),
            Cell::Date(Some(text)) | Cell::Text(text) | Cell::Link(text) => text,
            Cell::Amount(kroner) => format!("{kroner:.2}"),
            Cell::File => "(link to the uploaded file)".to_string(),
        };
        format!("  {header:<14} {value}")
    }));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::receipt::parse;

    fn entry(text: &str, filename: &str) -> Entry {
        Entry {
            receipt: parse(text).unwrap(),
            uploaded_date: NaiveDate::from_ymd_opt(2027, 1, 31).unwrap(),
            attachment: Attachment {
                filename: filename.to_string(),
                content_type: "image/jpeg".to_string(),
                content: b"abc".to_vec(),
            },
            message_link: "https://discord.com/channels/3/2/1".to_string(),
        }
    }

    #[test]
    fn describes_entries() {
        let description = describe(&entry("Klubben; 349,50; pizza", "IMG_1.jpg"));
        for expected in [
            "IMG_1.jpg (image/jpeg, 3 bytes)",
            "Beløp          349.50",
            "Formål         pizza",
            "Refundert      N/A",
            "Discord        https://discord.com/channels/3/2/1",
        ] {
            assert!(description.contains(expected), "{description}");
        }
    }

    #[test]
    fn formats_receipts_for_the_script() {
        assert_eq!(
            script_receipt(&entry("Kari; 349,50; pizza", "IMG_1.jpg")),
            json!({
                "messageLink": "https://discord.com/channels/3/2/1",
                "file": {
                    "name": "IMG_1.jpg",
                    "contentType": "image/jpeg",
                    "content": "YWJj",
                },
                "headers": HEADERS,
                "cells": [
                    { "type": "date", "value": "2027-01-31" },
                    { "type": "date", "value": null },
                    { "type": "amount", "value": 349.5 },
                    { "type": "text", "value": "Kari" },
                    { "type": "text", "value": "pizza" },
                    { "type": "file" },
                    { "type": "date", "value": null },
                    { "type": "link", "value": "https://discord.com/channels/3/2/1" },
                ],
            })
        );
    }

    #[test]
    fn only_club_purchases_have_a_prefilled_refund_column() {
        let refunded = |text| cells(&entry(text, "a.jpg")).into_iter().nth(6);
        assert_eq!(refunded("Kari; 349; pizza"), Some(Cell::Date(None)));
        assert_eq!(
            refunded("Klubben; 349; pizza"),
            Some(Cell::Text("N/A".to_string()))
        );
    }
}
