use std::error::Error as StdError;
use std::fmt;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::models::*;
use super::url_parser::XtreamCredentials;

pub const DEFAULT_USER_AGENT: &str = "VLC/3.0.21 LibVLC/3.0.21";

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct XtreamConnectionOptions {
    /// Ignore environment proxy variables (`ClientBuilder::no_proxy()`).
    pub bypass_proxy: bool,
    /// Optional explicit proxy URL (e.g. from Windows system proxy settings).
    pub custom_proxy: Option<String>,
    /// Optional custom User-Agent string; `None` uses [`DEFAULT_USER_AGENT`].
    pub user_agent: Option<String>,
    /// Accept invalid/self-signed TLS certificates (e.g. corporate HTTPS inspection).
    pub accept_invalid_certs: bool,
}

impl XtreamConnectionOptions {
    pub fn effective_user_agent(&self) -> &str {
        self.user_agent
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_USER_AGENT)
    }

    pub fn is_default(&self) -> bool {
        !self.bypass_proxy
            && self.custom_proxy.is_none()
            && self.user_agent.is_none()
            && !self.accept_invalid_certs
    }

    pub fn describe_fr(&self) -> String {
        let mut parts = Vec::new();
        if let Some(proxy) = &self.custom_proxy {
            parts.push(format!("Proxy explicite : {proxy}"));
        } else if self.bypass_proxy {
            parts.push("Proxy : désactivé (connexion directe)".to_string());
        } else {
            parts.push("Proxy : paramètres d'environnement par défaut".to_string());
        }
        parts.push(format!("User-Agent : {}", self.effective_user_agent()));
        if self.accept_invalid_certs {
            parts.push("TLS : vérification de certificat désactivée".to_string());
        } else {
            parts.push("TLS : vérification standard (rustls)".to_string());
        }
        parts.join(" | ")
    }
}

pub fn build_reqwest_client(
    options: &XtreamConnectionOptions,
    connect_timeout: Duration,
    total_timeout: Duration,
) -> Result<Client, reqwest::Error> {
    let mut builder = Client::builder()
        .user_agent(options.effective_user_agent())
        .connect_timeout(connect_timeout)
        .timeout(total_timeout);

    if options.accept_invalid_certs {
        builder = builder.danger_accept_invalid_certs(true);
    }

    if let Some(proxy_url) = options
        .custom_proxy
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        builder = builder.no_proxy().proxy(reqwest::Proxy::all(proxy_url)?);
    } else if options.bypass_proxy {
        builder = builder.no_proxy();
    }

    builder.build()
}

/// Walks the full `std::error::Error::source()` chain and returns all nested error messages.
pub fn collect_error_chain(err: &dyn StdError) -> Vec<String> {
    let mut chain = Vec::new();
    let mut current: Option<&dyn StdError> = Some(err);
    while let Some(e) = current {
        chain.push(e.to_string());
        current = e.source();
    }
    chain
}

/// Attempts to extract the lowest-level OS error code (`std::io::Error::raw_os_error`) from an error chain.
pub fn extract_os_error_code(err: &(dyn StdError + 'static)) -> Option<i32> {
    let mut current: Option<&(dyn StdError + 'static)> = Some(err);
    let mut found = None;
    while let Some(e) = current {
        if let Some(io_err) = e.downcast_ref::<std::io::Error>() {
            if let Some(code) = io_err.raw_os_error() {
                found = Some(code);
            }
        }
        current = e.source();
    }
    found
}

/// Human-readable French hint for common Windows Winsock / OS networking error codes.
pub fn describe_os_error_code_fr(code: i32) -> Option<&'static str> {
    match code {
        10013 => Some("WSAEACCES (10013) : accès socket refusé — souvent bloqué par le Pare-feu Windows ou un antivirus"),
        10051 => Some("WSAENETUNREACH (10051) : réseau inaccessible — vérifiez votre connexion Wi-Fi/Ethernet ou VPN"),
        10053 => Some("WSAECONNABORTED (10053) : connexion interrompue localement par un logiciel sécurité / pare-feu"),
        10054 => Some("WSAECONNRESET (10054) : connexion réinitialisée par le serveur, un pare-feu ou le FAI (DPI)"),
        10060 => Some("WSAETIMEDOUT (10060) : délai d'attente dépassé — port bloqué, pare-feu ou serveur injoignable"),
        10061 => Some("WSAECONNREFUSED (10061) : connexion refusée — le serveur ou le port refuse activement la connexion"),
        10065 => Some("WSAEHOSTUNREACH (10065) : hôte inaccessible — problème de routage ou blocage réseau"),
        11001 => Some("WSAHOST_NOT_FOUND (11001) : nom de domaine introuvable (DNS inexistant ou bloqué par le FAI)"),
        11002 => Some("WSATRY_AGAIN (11002) : échec temporaire de résolution DNS"),
        11004 => Some("WSANO_DATA (11004) : le domaine existe mais aucun enregistrement IP n'a été retourné"),
        _ => None,
    }
}

pub fn format_reqwest_error_summary_fr(err: &reqwest::Error) -> String {
    let chain_lower = collect_error_chain(err).join(" | ").to_lowercase();
    let os_code = extract_os_error_code(err);

    if let Some(status) = err.status() {
        return format!(
            "Le serveur a répondu avec une erreur HTTP {} ({})",
            status.as_u16(),
            status.canonical_reason().unwrap_or("Erreur HTTP")
        );
    }
    if err.is_timeout() || os_code == Some(10060) {
        return "Échec de la requête réseau : délai d'attente dépassé (timeout)".to_string();
    }
    if chain_lower.contains("dns")
        || chain_lower.contains("failed to lookup address")
        || chain_lower.contains("no such host")
        || os_code == Some(11001)
        || os_code == Some(11002)
    {
        return "Échec de la requête réseau : impossible de résoudre le nom de domaine (DNS)"
            .to_string();
    }
    if chain_lower.contains("certificate")
        || chain_lower.contains("rustls")
        || chain_lower.contains("tls")
        || chain_lower.contains("handshake")
        || chain_lower.contains("invalid peer")
        || chain_lower.contains("unknown issuer")
    {
        return "Échec de la requête réseau : erreur de certificat / négociation TLS (HTTPS)"
            .to_string();
    }
    if chain_lower.contains("proxy") {
        return "Échec de la requête réseau : erreur de connexion via le proxy".to_string();
    }
    if os_code == Some(10013) || chain_lower.contains("permission denied") {
        return "Échec de la requête réseau : accès réseau bloqué (pare-feu / antivirus)"
            .to_string();
    }
    if os_code == Some(10061) || chain_lower.contains("connection refused") {
        return "Échec de la requête réseau : connexion refusée par le serveur ou le port"
            .to_string();
    }
    if os_code == Some(10054) || chain_lower.contains("connection reset") {
        return "Échec de la requête réseau : connexion réinitialisée par le serveur ou le réseau"
            .to_string();
    }
    if err.is_connect() {
        return "Échec de la requête réseau : impossible d'établir la connexion au serveur"
            .to_string();
    }
    if err.is_redirect() {
        return "Échec de la requête réseau : trop de redirections HTTP".to_string();
    }
    if err.is_body() || err.is_decode() {
        return "Échec de la requête réseau : erreur lors de la lecture/décodage de la réponse"
            .to_string();
    }
    if err.is_builder() {
        return "Échec de la configuration du client HTTP (URL ou proxy invalide)".to_string();
    }
    "Échec de la requête réseau".to_string()
}

pub fn format_reqwest_error_details(
    err: &reqwest::Error,
    request_url: &str,
    options: &XtreamConnectionOptions,
) -> String {
    let mut lines = Vec::new();
    lines.push(format!("URL demandée : {request_url}"));
    lines.push(format!("Options actives : {}", options.describe_fr()));

    let mut flags = Vec::new();
    if err.is_connect() {
        flags.push("connect");
    }
    if err.is_timeout() {
        flags.push("timeout");
    }
    if err.is_request() {
        flags.push("request");
    }
    if err.is_body() {
        flags.push("body");
    }
    if err.is_decode() {
        flags.push("decode");
    }
    if err.is_redirect() {
        flags.push("redirect");
    }
    if err.is_builder() {
        flags.push("builder");
    }
    if let Some(status) = err.status() {
        flags.push("status");
        lines.push(format!(
            "Code HTTP : {} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        ));
    }
    if !flags.is_empty() {
        lines.push(format!("Catégorie reqwest : {}", flags.join(", ")));
    }

    if let Some(code) = extract_os_error_code(err) {
        if let Some(desc) = describe_os_error_code_fr(code) {
            lines.push(format!("Code erreur système : {desc}"));
        } else {
            lines.push(format!("Code erreur système (OS) : {code}"));
        }
    }

    let chain = collect_error_chain(err);
    lines.push("Chaîne complète des erreurs :".to_string());
    for (idx, item) in chain.iter().enumerate() {
        lines.push(format!("  [{idx}] {item}"));
    }

    lines.push(format!("Détail technique brut (Debug) : {err:?}"));
    lines.join("\n")
}

#[derive(Debug, Clone, Error)]
pub enum XtreamApiError {
    ClientBuild {
        summary: String,
        details: String,
    },
    Http {
        summary: String,
        details: String,
    },
    HttpStatus {
        status: u16,
        reason: String,
        url: String,
        details: String,
    },
    Parse {
        summary: String,
        details: String,
    },
    AuthFailed {
        status: String,
        details: String,
    },
}

impl XtreamApiError {
    pub fn summary(&self) -> String {
        match self {
            XtreamApiError::ClientBuild { summary, .. } => summary.clone(),
            XtreamApiError::Http { summary, .. } => summary.clone(),
            XtreamApiError::HttpStatus { status, reason, .. } => {
                format!("Erreur HTTP {status} ({reason})")
            }
            XtreamApiError::Parse { summary, .. } => summary.clone(),
            XtreamApiError::AuthFailed { status, .. } => {
                format!("Authentification refusée par le serveur (statut : {status})")
            }
        }
    }

    pub fn details(&self) -> &str {
        match self {
            XtreamApiError::ClientBuild { details, .. }
            | XtreamApiError::Http { details, .. }
            | XtreamApiError::HttpStatus { details, .. }
            | XtreamApiError::Parse { details, .. }
            | XtreamApiError::AuthFailed { details, .. } => details,
        }
    }
}

impl fmt::Display for XtreamApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\n\n--- Détails techniques ---\n{}", self.summary(), self.details())
    }
}

#[derive(Debug, Clone)]
pub struct XtreamClient {
    http: Client,
    creds: XtreamCredentials,
    options: XtreamConnectionOptions,
}

impl XtreamClient {
    pub fn new(creds: XtreamCredentials) -> Result<Self, XtreamApiError> {
        Self::with_options(creds, XtreamConnectionOptions::default())
    }

    pub fn with_options(
        creds: XtreamCredentials,
        options: XtreamConnectionOptions,
    ) -> Result<Self, XtreamApiError> {
        let http = build_reqwest_client(
            &options,
            Duration::from_secs(15),
            Duration::from_secs(45),
        )
        .map_err(|err| XtreamApiError::ClientBuild {
            summary: format_reqwest_error_summary_fr(&err),
            details: format_reqwest_error_details(&err, &creds.base_url, &options),
        })?;
        Ok(Self {
            http,
            creds,
            options,
        })
    }

    pub fn credentials(&self) -> &XtreamCredentials {
        &self.creds
    }

    pub fn options(&self) -> &XtreamConnectionOptions {
        &self.options
    }

    async fn fetch_json<T: serde::de::DeserializeOwned>(
        &self,
        action: Option<&str>,
        extra: &[(&str, &str)],
    ) -> Result<T, XtreamApiError> {
        let url = self.creds.player_api_url(action, extra);
        let resp = self.http.get(&url).send().await.map_err(|err| {
            XtreamApiError::Http {
                summary: format_reqwest_error_summary_fr(&err),
                details: format_reqwest_error_details(&err, &url, &self.options),
            }
        })?;

        let status = resp.status();
        let final_url = resp.url().to_string();
        let headers_summary = summarize_interesting_headers(resp.headers());

        let bytes = resp.bytes().await.map_err(|err| XtreamApiError::Http {
            summary: format_reqwest_error_summary_fr(&err),
            details: format_reqwest_error_details(&err, &final_url, &self.options),
        })?;

        if !status.is_success() {
            let reason = status.canonical_reason().unwrap_or("Erreur HTTP").to_string();
            let preview = preview_body(&bytes, 500);
            let mut details = vec![
                format!("URL demandée : {url}"),
                format!("URL finale : {final_url}"),
                format!("Options actives : {}", self.options.describe_fr()),
                format!("Code HTTP : {} {}", status.as_u16(), reason),
            ];
            if !headers_summary.is_empty() {
                details.push(format!("En-têtes HTTP : {headers_summary}"));
            }
            if !preview.is_empty() {
                details.push(format!("Aperçu de la réponse ({} octets) :\n{preview}", bytes.len()));
            } else {
                details.push("Corps de réponse vide (0 octet)".to_string());
            }
            return Err(XtreamApiError::HttpStatus {
                status: status.as_u16(),
                reason,
                url: final_url,
                details: details.join("\n"),
            });
        }

        serde_json::from_slice(&bytes).map_err(|e| {
            let preview = preview_body(&bytes, 400);
            let preview_lower = preview.to_lowercase();
            let summary = if preview_lower.contains("<html") || preview_lower.contains("<!doctype") {
                "Réponse serveur invalide : page HTML reçue au lieu de JSON (possible blocage Cloudflare, portail captif ou URL incorrecte)".to_string()
            } else if bytes.is_empty() {
                "Réponse serveur invalide : réponse vide (0 octet) reçue".to_string()
            } else {
                format!("Impossible d'analyser la réponse JSON du serveur : {e}")
            };

            let mut details = vec![
                format!("URL demandée : {url}"),
                format!("URL finale : {final_url}"),
                format!("Options actives : {}", self.options.describe_fr()),
                format!("Code HTTP : {} {}", status.as_u16(), status.canonical_reason().unwrap_or("")),
            ];
            if !headers_summary.is_empty() {
                details.push(format!("En-têtes HTTP : {headers_summary}"));
            }
            details.push(format!("Erreur JSON (serde) : {e}"));
            details.push(format!(
                "Aperçu de la réponse ({} octets) :\n{}",
                bytes.len(),
                if preview.is_empty() { "<vide>" } else { &preview }
            ));

            XtreamApiError::Parse {
                summary,
                details: details.join("\n"),
            }
        })
    }

    pub async fn authenticate(&self) -> Result<AuthResponse, XtreamApiError> {
        let auth: AuthResponse = self.fetch_json(None, &[]).await?;
        if auth.user_info.auth != 1 {
            let status_text = if auth.user_info.status.trim().is_empty() {
                "inconnu".to_string()
            } else {
                auth.user_info.status.clone()
            };
            let url = self.creds.player_api_url(None, &[]);
            let details = [
                format!("URL demandée : {url}"),
                format!("Options actives : {}", self.options.describe_fr()),
                format!("Champ auth : {}", auth.user_info.auth),
                format!("Statut retourné : {status_text}"),
                format!("Date d'expiration (timestamp) : {:?}", auth.user_info.exp_date),
                format!("Connexions max : {:?}", auth.user_info.max_connections),
            ]
            .join("\n");
            return Err(XtreamApiError::AuthFailed {
                status: status_text,
                details,
            });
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

pub(crate) fn summarize_interesting_headers(headers: &reqwest::header::HeaderMap) -> String {
    const INTERESTING: &[&str] = &[
        "server",
        "content-type",
        "location",
        "cf-ray",
        "cf-mitigated",
        "via",
        "proxy-authenticate",
        "www-authenticate",
        "x-cache",
    ];
    let mut parts = Vec::new();
    for name in INTERESTING {
        if let Some(val) = headers.get(*name) {
            if let Ok(s) = val.to_str() {
                parts.push(format!("{name}={s}"));
            }
        }
    }
    parts.join(", ")
}

pub(crate) fn preview_body(bytes: &[u8], max_bytes: usize) -> String {
    let slice = &bytes[..bytes.len().min(max_bytes)];
    let mut text = String::from_utf8_lossy(slice).trim().to_string();
    if bytes.len() > max_bytes {
        text.push_str(" ...[tronqué]");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collects_nested_error_chain_and_os_code() {
        let io_err = std::io::Error::from_raw_os_error(10061);
        let chain = collect_error_chain(&io_err);
        assert_eq!(chain.len(), 1);
        assert_eq!(extract_os_error_code(&io_err), Some(10061));
        assert!(describe_os_error_code_fr(10061)
            .unwrap()
            .contains("WSAECONNREFUSED"));
    }

    #[test]
    fn connection_options_describe_is_clear() {
        let opts = XtreamConnectionOptions {
            bypass_proxy: true,
            custom_proxy: None,
            user_agent: Some("CustomUA/1.0".to_string()),
            accept_invalid_certs: true,
        };
        let desc = opts.describe_fr();
        assert!(desc.contains("désactivé"));
        assert!(desc.contains("CustomUA/1.0"));
        assert!(desc.contains("désactivée"));
        assert!(!opts.is_default());
    }

    #[test]
    fn error_display_includes_summary_and_details() {
        let err = XtreamApiError::Http {
            summary: "Échec test".to_string(),
            details: "URL demandée : http://example.com\n[0] root cause".to_string(),
        };
        let full = err.to_string();
        assert!(full.contains("Échec test"));
        assert!(full.contains("URL demandée : http://example.com"));
        assert!(full.contains("[0] root cause"));
    }
}
