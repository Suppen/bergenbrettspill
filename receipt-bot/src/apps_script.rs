//! Client for the Google Apps Script in `apps-script/Code.gs`, which stores receipts in Google Drive

use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};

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
        script.call(Value::Null).await?;
        Ok(script)
    }

    /// Stores a receipt. Does nothing if it's already stored.
    pub async fn store(&self, receipt: Value) -> Result<()> {
        self.call(receipt).await
    }

    async fn call(&self, receipt: Value) -> Result<()> {
        let request = json!({
            "password": self.password,
            "folderId": self.folder_id,
            "spreadsheetId": self.spreadsheet_id,
            "receipt": receipt,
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

fn parse_response(body: &str) -> Result<()> {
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_responses() {
        assert!(parse_response(r#"{"ok":true}"#).is_ok());

        let error = parse_response(r#"{"ok":false,"error":"Wrong password"}"#).unwrap_err();
        assert!(error.to_string().contains("Wrong password"), "{error}");

        let error = parse_response("<html>Log in</html>").unwrap_err();
        assert!(error.to_string().contains("Log in"), "{error}");
    }
}
