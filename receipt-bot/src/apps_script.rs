//! Client for the Google Apps Script in `apps-script/Code.gs`, which stores and lists receipts in Google Drive

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::ledger::Row;

const TIMEOUT: Duration = Duration::from_secs(120);
/// How much of an unexpected response to include in the error message
const MAX_ERROR_LENGTH: usize = 500;

pub struct AppsScript {
    http: Client,
    url: String,
    password: String,
    folder_id: String,
    spreadsheet_id: String,
}

/// The script can't set the HTTP status, so errors are reported in the body
#[derive(Debug, Deserialize)]
struct ScriptResponse {
    ok: bool,
    error: Option<String>,
    /// Only present when asked for
    rows: Option<Vec<Row>>,
}

impl AppsScript {
    /// Checks that the script is reachable and can open the folder and the spreadsheet, to find configuration mistakes
    /// before any receipts arrive
    pub async fn connect(
        url: String,
        password: String,
        folder_id: String,
        spreadsheet_id: String,
    ) -> Result<Self> {
        let script = Self {
            http: Client::builder().timeout(TIMEOUT).build()?,
            url,
            password,
            folder_id,
            spreadsheet_id,
        };
        script.call(Value::Null, false).await?;
        Ok(script)
    }

    /// Stores a receipt. Does nothing if it's already stored.
    pub async fn store(&self, receipt: Value) -> Result<()> {
        self.call(receipt, false).await?;
        Ok(())
    }

    /// Gets all rows in the spreadsheet, including the header row
    pub async fn rows(&self) -> Result<Vec<Row>> {
        self.call(Value::Null, true).await?.rows.ok_or_else(|| {
            anyhow!("The Apps Script did not return any rows. Is it updated to the latest version?")
        })
    }

    async fn call(&self, receipt: Value, wants_rows: bool) -> Result<ScriptResponse> {
        let request = json!({
            "password": self.password,
            "folderId": self.folder_id,
            "spreadsheetId": self.spreadsheet_id,
            "receipt": receipt,
            "wantsRows": wants_rows,
        });
        let body = self
            .post(&request)
            .await
            // Keep the script's URL out of the logs
            .map_err(reqwest::Error::without_url)?;
        parse_response(&body)
    }

    /// Google answers with a redirect to where the response can be fetched, which reqwest follows
    async fn post(&self, request: &Value) -> reqwest::Result<String> {
        self.http
            .post(&self.url)
            .json(request)
            .send()
            .await?
            .error_for_status()?
            .text()
            .await
    }
}

fn parse_response(body: &str) -> Result<ScriptResponse> {
    // If the script isn't deployed correctly, Google responds with a web page
    let response: ScriptResponse = serde_json::from_str(body).map_err(|_| {
        let start: String = body.chars().take(MAX_ERROR_LENGTH).collect();
        anyhow!(
            "Unexpected response from the Apps Script. Is it deployed as a web app which anyone can access? \
            The response starts with: {start}"
        )
    })?;

    if !response.ok {
        bail!(
            "The Apps Script failed: {}",
            response.error.unwrap_or_default()
        );
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_responses() {
        assert!(parse_response(r#"{"ok":true}"#).unwrap().rows.is_none());

        let response = parse_response(r#"{"ok":true,"rows":[["Kari",349.5]]}"#).unwrap();
        assert_eq!(response.rows, Some(vec![vec![json!("Kari"), json!(349.5)]]));

        let error = parse_response(r#"{"ok":false,"error":"Wrong password"}"#).unwrap_err();
        assert!(error.to_string().contains("Wrong password"), "{error}");

        let error = parse_response("<html>Log in</html>").unwrap_err();
        assert!(error.to_string().contains("Log in"), "{error}");
    }
}
