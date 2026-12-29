//! The monthly summary, made from the rows in the spreadsheet

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use serde_json::Value;

use crate::{
    ledger::Row,
    receipt::{collapse_whitespace, is_club, parse_amount},
};

const MONTHS: [&str; 12] = [
    "januar",
    "februar",
    "mars",
    "april",
    "mai",
    "juni",
    "juli",
    "august",
    "september",
    "oktober",
    "november",
    "desember",
];

/// The first line of the summary. The bot recognises its earlier summaries by it, so if this is changed, the latest
/// summary is posted again.
pub fn title(year: i32, month: u32) -> String {
    format!(
        "**Kvitteringer i {} {year}**",
        MONTHS[month as usize - 1]
    )
}

/// What the summary needs to know about a receipt. Amounts are in øre.
struct Entry {
    date: NaiveDate,
    amount: i64,
    name: String,
    is_refunded: bool,
}

/// Summarises a month, and what is not refunded in the entire spreadsheet. `rows` includes the header row.
pub fn summarize(rows: &[Row], year: i32, month: u32) -> String {
    let mut count = 0;
    let mut total = 0;
    // The name as first written, and the amount, by the name in lower case
    let mut owed: BTreeMap<String, (String, i64)> = BTreeMap::new();
    let mut unreadable = Vec::new();

    for (index, row) in rows.iter().enumerate().skip(1) {
        if row.iter().all(is_blank) {
            continue;
        }
        let Some(entry) = parse_row(row) else {
            // Rows are numbered from 1 in the spreadsheet
            unreadable.push((index + 1).to_string());
            continue;
        };

        if (entry.date.year(), entry.date.month()) == (year, month) {
            count += 1;
            total += entry.amount;
        }
        if !entry.is_refunded {
            owed.entry(entry.name.to_lowercase())
                .or_insert((entry.name, 0))
                .1 += entry.amount;
        }
    }
    owed.retain(|_, (_, amount)| *amount != 0);

    let mut lines = vec![title(year, month)];
    lines.push(match count {
        0 => "Ingen kvitteringer".to_string(),
        1 => format!("1 kvittering, totalt {}", format_amount(total)),
        _ => format!("{count} kvitteringer, totalt {}", format_amount(total)),
    });
    lines.push(String::new());

    if owed.is_empty() {
        lines.push("Alt er refundert 🎉".to_string());
    } else {
        lines.push(format!("Ikke refundert så langt i {year}:"));
        lines.extend(
            owed.values()
                .map(|(name, amount)| format!("- {name}: {}", format_amount(*amount))),
        );
    }

    if !unreadable.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "⚠️ Disse radene i regnearket er ikke med, fordi jeg ikke forstår datoen, beløpet eller navnet: {}",
            unreadable.join(", ")
        ));
    }
    lines.join("\n")
}

/// Reads a row, or returns `None` if something in it doesn't make sense
fn parse_row(row: &Row) -> Option<Entry> {
    // Must match the columns in `ledger::HEADERS`
    let [uploaded_date, payment_date, amount, name, _purpose, _file, refunded, ..] = row.as_slice()
    else {
        return None;
    };

    let date = if is_blank(payment_date) {
        uploaded_date
    } else {
        payment_date
    };
    let name = match name {
        Value::String(text) => collapse_whitespace(text),
        _ => return None,
    };
    if name.is_empty() {
        return None;
    }

    Some(Entry {
        date: read_date(date)?,
        amount: read_amount(amount)?,
        is_refunded: !is_blank(refunded) || is_club(&name),
        name,
    })
}

fn is_blank(cell: &Value) -> bool {
    match cell {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        _ => false,
    }
}

/// The script sends dates in ISO format. Dates which the spreadsheet didn't recognise are sent as they were written.
fn read_date(cell: &Value) -> Option<NaiveDate> {
    let text = cell.as_str()?.trim();
    ["%Y-%m-%d", "%d.%m.%Y"]
        .iter()
        .find_map(|format| NaiveDate::parse_from_str(text, format).ok())
        // `31.1.27` would be in the year 27
        .filter(|date| date.year() >= 2000)
}

/// Amounts are numbers, unless someone has written one in a way the spreadsheet didn't recognise
fn read_amount(cell: &Value) -> Option<i64> {
    match cell {
        Value::Number(number) => Some((number.as_f64()? * 100.0).round() as i64),
        Value::String(text) => {
            let amount = parse_amount(text.trim()).ok()?;
            Some((amount.kroner() * 100.0).round() as i64)
        }
        _ => None,
    }
}

/// Formats an amount in øre, as in `1 234,50 kr`
fn format_amount(ore: i64) -> String {
    let sign = if ore < 0 { "-" } else { "" };
    let kroner = (ore.unsigned_abs() / 100).to_string();
    let mut grouped = String::new();
    for (index, digit) in kroner.chars().enumerate() {
        if index > 0 && (kroner.len() - index) % 3 == 0 {
            grouped.push(' ');
        }
        grouped.push(digit);
    }
    format!("{sign}{grouped},{:02} kr", ore.unsigned_abs() % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(uploaded: &str, paid: &str, amount: Value, name: &str, refunded: &str) -> Row {
        vec![
            json!(uploaded),
            json!(paid),
            amount,
            json!(name),
            json!("pizza"),
            json!("https://drive.google.com/file"),
            json!(refunded),
            json!("https://discord.com/channels/3/2/1"),
        ]
    }

    fn summarize_january(receipts: Vec<Row>) -> String {
        let mut rows = vec![vec![json!("Opplastet dato")]];
        rows.extend(receipts);
        summarize(&rows, 2027, 1)
    }

    #[test]
    fn summarizes_the_month_and_the_refunds_for_the_year() {
        let summary = summarize_january(vec![
            row("2027-01-05", "", json!(1000), "Ola", ""),
            row("2027-01-06", "", json!(349.5), "Kari  Nordmann", ""),
            row("2027-01-07", "", json!(200), "Klubben", "N/A"),
            row("2027-01-08", "", json!(50), "Per", "2027-01-20"),
            // Other months only count as not refunded
            row("2027-02-01", "", json!(0.1), "kari nordmann ", ""),
        ]);
        assert_eq!(
            summary,
            "**Kvitteringer i januar 2027**\n\
            4 kvitteringer, totalt 1 599,50 kr\n\
            \n\
            Ikke refundert så langt i 2027:\n\
            - Kari Nordmann: 349,60 kr\n\
            - Ola: 1 000,00 kr"
        );
    }

    #[test]
    fn payment_date_decides_the_month() {
        let summary = summarize_january(vec![
            row("2027-02-01", "2027-01-31", json!(10), "Ola", "x"),
            row("2027-02-01", "31.1.2027", json!(20), "Ola", "x"),
            row("2027-01-01", "2026-12-31", json!(40), "Ola", "x"),
        ]);
        assert!(
            summary.contains("2 kvitteringer, totalt 30,00 kr"),
            "{summary}"
        );
    }

    #[test]
    fn summarizes_months_without_receipts() {
        assert_eq!(
            summarize_january(vec![]),
            "**Kvitteringer i januar 2027**\nIngen kvitteringer\n\nAlt er refundert 🎉"
        );
    }

    #[test]
    fn reports_unreadable_rows() {
        let summary = summarize_january(vec![
            row("2027-01-05", "", json!("349,50"), "Ola", "x"),
            row("2027-01-05", "i går", json!(1), "Ola", ""),
            // Blank rows are ignored
            vec![json!(""); 8],
            row("2027-01-05", "", json!("mye"), "Ola", ""),
            row("2027-01-05", "31.1.27", json!(1), "Ola", ""),
        ]);
        assert!(
            summary.contains("1 kvittering, totalt 349,50 kr"),
            "{summary}"
        );
        assert!(summary.ends_with("navnet: 3, 5, 6"), "{summary}");
    }

    #[test]
    fn formats_amounts() {
        assert_eq!(format_amount(5), "0,05 kr");
        assert_eq!(format_amount(99_999), "999,99 kr");
        assert_eq!(format_amount(123_456_700), "1 234 567,00 kr");
        assert_eq!(format_amount(-5_000), "-50,00 kr");
    }
}
