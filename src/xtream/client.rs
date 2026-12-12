use std::time::Duration;

use reqwest::Client;
use thiserror::Error;

use super::models::*;
use super::url_parser::XtreamCredentials;

#[derive(Debug, Error)]
pub enum XtreamApiError {
    #[error("Network request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Failed to parse server response: {0}")]
    Parse(String),
    #[error("Authentication rejected by server (status: {0})")]
    AuthFailed(String),
}

#[derive(Debug, Clone)]
pub struct XtreamClient {
    http: Client,
    creds: XtreamCredentials,
}

impl XtreamClient {
    pub fn new(creds: XtreamCredentials) -> Result<Self, XtreamApiError> {
        let http = Client::builder()
            .user_agent("VLC/3.0.21 LibVLC/3.0.21")
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(45))
            .build()?;
        Ok(Self { http, creds })
    }

    pub fn credentials(&self) -> &XtreamCredentials {
        &self.creds
    }

    async fn fetch_json<T: serde::de::DeserializeOwned>(
        &self,
        action: Option<&str>,
        extra: &[(&str, &str)],
    ) -> Result<T, XtreamApiError> {
        let url = self.creds.player_api_url(action, extra);
        let resp = self.http.get(&url).send().await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        serde_json::from_slice(&bytes).map_err(|e| {
            let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
            XtreamApiError::Parse(format!("{e} (preview: {preview})"))
        })
    }

    pub async fn authenticate(&self) -> Result<AuthResponse, XtreamApiError> {
        let auth: AuthResponse = self.fetch_json(None, &[]).await?;
        if auth.user_info.auth != 1 {
            return Err(XtreamApiError::AuthFailed(auth.user_info.status));
        }
        Ok(auth)
    }

    pub async fn get_live_categories(&self) -> Result<Vec<Category>, XtreamApiError> {
        self.fetch_json(Some("get_live_categories"), &[]).await
    }

    pub async fn get_live_streams(&self) -> Result<Vec<LiveStream>, XtreamApiError> {
        self.fetch_json(Some("get_live_streams"), &[]).await
    }

    pub async fn get_vod_categories(&self) -> Result<Vec<Category>, XtreamApiError> {
        self.fetch_json(Some("get_vod_categories"), &[]).await
    }

    pub async fn get_vod_streams(&self) -> Result<Vec<VodStream>, XtreamApiError> {
        self.fetch_json(Some("get_vod_streams"), &[]).await
    }

    pub async fn get_vod_info(&self, vod_id: i64) -> Result<VodInfoResponse, XtreamApiError> {
        let id = vod_id.to_string();
        self.fetch_json(Some("get_vod_info"), &[("vod_id", &id)])
            .await
    }

    pub async fn get_series_categories(&self) -> Result<Vec<Category>, XtreamApiError> {
        self.fetch_json(Some("get_series_categories"), &[]).await
    }

    pub async fn get_series(&self) -> Result<Vec<SeriesItem>, XtreamApiError> {
        self.fetch_json(Some("get_series"), &[]).await
    }

    pub async fn get_series_info(
        &self,
        series_id: i64,
    ) -> Result<SeriesInfoResponse, XtreamApiError> {
        let id = series_id.to_string();
        self.fetch_json(Some("get_series_info"), &[("series_id", &id)])
            .await
    }
}
