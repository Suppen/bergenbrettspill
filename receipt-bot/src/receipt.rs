//! Parsing of the text in a receipt post: name, amount and purpose, separated by line breaks or semicolons

use std::{fmt, sync::LazyLock};

use regex::Regex;

/// Purchases with this name were made with the club's card, so nobody needs a refund
const CLUB_NAME: &str = "klubben";

#[derive(Debug, PartialEq)]
pub struct Receipt {
    pub name: String,
    pub amount: Amount,
    pub purpose: String,
}

impl Receipt {
    pub fn paid_by_club(&self) -> bool {
        is_club(&self.name)
    }
}

/// Whether a name means that the club paid
pub fn is_club(name: &str) -> bool {
    name.to_lowercase() == CLUB_NAME
}

/// An amount of money, in øre
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Amount(u64);

impl Amount {
    pub fn kroner(self) -> f64 {
        self.0 as f64 / 100.0
    }
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    MissingAmount,
    InvalidAmount,
    MissingName,
    MissingPurpose,
}

/// Shown to the user, hence Norwegian
impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingName => "Mangler navn.",
            Self::MissingAmount => "Mangler beløp.",
            Self::InvalidAmount => "Jeg forstår ikke beløpet.",
            Self::MissingPurpose => "Mangler formål.",
        })
    }
}

const SEPARATORS: [char; 2] = ['\n', ';'];

/// Matches `349`, `349,50`, `1.234,50`, `1 234,50`, `kr 349`, `349kr`, `349,-` and similar
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(?:(?:kr|nok)\.?\s*)?",
        r"(?P<whole>[0-9]{1,3}(?:[ .\u{a0}\u{202f}][0-9]{3})+|[0-9]+)",
        r"(?:[.,](?P<decimals>[0-9]{1,2}))?",
        r"(?:[.,]-)?",
        r"(?:\s*(?:kr|nok)\.?)?$",
    ))
    .expect("The amount regex is valid")
});

/// Parses the text of a receipt post. The purpose is everything after the amount, so it may contain separators.
pub fn parse(text: &str) -> Result<Receipt, ParseError> {
    let (name, rest) = split_field(text);
    let (amount, purpose) = split_field(rest);

    let name = collapse_whitespace(name);
    if name.is_empty() {
        return Err(ParseError::MissingName);
    }
    if amount.is_empty() {
        return Err(ParseError::MissingAmount);
    }
    let amount = parse_amount(amount)?;
    let purpose = collapse_whitespace(trim_separators(purpose));
    if purpose.is_empty() {
        return Err(ParseError::MissingPurpose);
    }

    Ok(Receipt {
        name,
        amount,
        purpose,
    })
}

pub fn parse_amount(text: &str) -> Result<Amount, ParseError> {
    let captures = AMOUNT.captures(text).ok_or(ParseError::InvalidAmount)?;

    let kroner: u64 = captures["whole"]
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .map_err(|_| ParseError::InvalidAmount)?;
    let decimals = captures.name("decimals").map_or("", |m| m.as_str());
    // `,5` means 50 øre
    let ore: u64 = format!("{decimals:0<2}")
        .parse()
        .map_err(|_| ParseError::InvalidAmount)?;

    kroner
        .checked_mul(100)
        .and_then(|total| total.checked_add(ore))
        .filter(|total| *total > 0)
        .map(Amount)
        .ok_or(ParseError::InvalidAmount)
}

/// Splits off the first non-empty field, and returns it and the remaining text
fn split_field(text: &str) -> (&str, &str) {
    let text = trim_separators(text);
    let (field, rest) = text.split_once(SEPARATORS).unwrap_or((text, ""));
    (field.trim(), rest)
}

fn trim_separators(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || SEPARATORS.contains(&c))
}

pub fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn amount_of(text: &str) -> Result<u64, ParseError> {
        parse(&format!("Kari; {text}; pizza")).map(|receipt| receipt.amount.0)
    }

    #[test]
    fn parses_name_amount_and_purpose() {
        let expected = Receipt {
            name: "Kari Nordmann".to_string(),
            amount: Amount(34950),
            purpose: "Pizza til styremøtet".to_string(),
        };

        for text in [
            "Kari Nordmann\n349,50\nPizza til styremøtet",
            "Kari Nordmann; 349,50; Pizza til styremøtet",
            "Kari Nordmann;349,50;Pizza til styremøtet;",
            "\nKari  Nordmann \n\n 349,50 kr;\nPizza til styremøtet\n",
        ] {
            assert_eq!(parse(text).as_ref(), Ok(&expected), "{text}");
        }
    }

    #[test]
    fn parses_amount_formats() {
        for (text, ore) in [
            ("349", 34900),
            ("349,5", 34950),
            ("349.50", 34950),
            ("349,-", 34900),
            ("349kr", 34900),
            ("349 kr.", 34900),
            ("kr349", 34900),
            ("Kr. 349", 34900),
            ("NOK 349", 34900),
            ("1234", 123400),
            ("1.234", 123400),
            ("1 234", 123400),
            ("1.234,50", 123450),
            ("1 234,50", 123450),
            ("12 345 678,00", 1234567800),
        ] {
            assert_eq!(amount_of(text), Ok(ore), "{text}");
        }
    }

    #[test]
    fn rejects_invalid_amounts() {
        for text in [
            "0",
            "-349",
            "349,505",
            "1,234.50",
            "12 34",
            "349 pizza",
            "pizza",
            "99999999999999999999",
        ] {
            assert_eq!(amount_of(text), Err(ParseError::InvalidAmount), "{text}");
        }
    }

    #[test]
    fn name_and_purpose_may_contain_numbers() {
        let receipt = parse("Kari 2\n349\n100 ballonger").unwrap();
        assert_eq!(receipt.name, "Kari 2");
        assert_eq!(receipt.amount, Amount(34900));
        assert_eq!(receipt.purpose, "100 ballonger");
    }

    #[test]
    fn purpose_may_contain_separators() {
        assert_eq!(
            parse("Kari; 349; Pizza; brus\nog is").unwrap().purpose,
            "Pizza; brus og is"
        );
    }

    #[test]
    fn reports_missing_fields() {
        assert_eq!(parse(""), Err(ParseError::MissingName));
        assert_eq!(parse("Kari 349 pizza"), Err(ParseError::MissingAmount));
        assert_eq!(parse("Kari; pizza"), Err(ParseError::InvalidAmount));
        assert_eq!(parse("Kari; 349 kr;"), Err(ParseError::MissingPurpose));
    }

    #[test]
    fn recognizes_the_club() {
        assert!(parse("klubben; 349; pizza").unwrap().paid_by_club());
        assert!(!parse("Kari; 349; pizza").unwrap().paid_by_club());
    }
}
