use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct XtreamCredentials {
    pub base_url: String,
    pub username: String,
    pub password: String,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum XtreamUrlError {
    #[error("URL invalide : {0}")]
    InvalidUrl(String),
    #[error("L'URL ne contient pas de nom d'hôte")]
    MissingHost,
    #[error("Paramètre requis manquant dans l'URL : '{0}'")]
    MissingParam(&'static str),
    #[error("L'URL du serveur, le nom d'utilisateur et le mot de passe sont obligatoires")]
    EmptyField,
}

impl XtreamCredentials {
    /// Parses either a `get.php` M3U export URL or a `player_api.php` URL containing
    /// `username` and `password` query parameters.
    pub fn from_xtream_url(input: &str) -> Result<Self, XtreamUrlError> {
        let trimmed = input.trim();
        let parsed = Url::parse(trimmed).map_err(|e| XtreamUrlError::InvalidUrl(e.to_string()))?;

        let scheme = parsed.scheme();
        if scheme != "http" && scheme != "https" {
            return Err(XtreamUrlError::InvalidUrl(format!(
                "Unsupported scheme '{scheme}', expected http or https"
            )));
        }

        let host = parsed.host_str().ok_or(XtreamUrlError::MissingHost)?;
        let base_url = match parsed.port() {
            Some(port) => format!("{scheme}://{host}:{port}"),
            None => format!("{scheme}://{host}"),
        };

        let mut username = None;
        let mut password = None;
        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "username" | "user" if !v.is_empty() => username = Some(v.into_owned()),
                "password" | "pass" if !v.is_empty() => password = Some(v.into_owned()),
                _ => {}
            }
        }

        let username = username.ok_or(XtreamUrlError::MissingParam("username"))?;
        let password = password.ok_or(XtreamUrlError::MissingParam("password"))?;

        Ok(Self {
            base_url,
            username,
            password,
        })
    }

    /// Creates credentials from manual host/username/password inputs, normalizing trailing slashes.
    pub fn from_parts(
        server_url: &str,
        username: &str,
        password: &str,
    ) -> Result<Self, XtreamUrlError> {
        let server_trimmed = server_url.trim().trim_end_matches('/');
        let user_trimmed = username.trim();
        let pass_trimmed = password.trim();

        if server_trimmed.is_empty() || user_trimmed.is_empty() || pass_trimmed.is_empty() {
            return Err(XtreamUrlError::EmptyField);
        }

        let with_scheme = if server_trimmed.starts_with("http://")
            || server_trimmed.starts_with("https://")
        {
            server_trimmed.to_string()
        } else {
            format!("http://{server_trimmed}")
        };

        let parsed =
            Url::parse(&with_scheme).map_err(|e| XtreamUrlError::InvalidUrl(e.to_string()))?;
        let host = parsed.host_str().ok_or(XtreamUrlError::MissingHost)?;
        let base_url = match parsed.port() {
            Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
            None => format!("{}://{host}", parsed.scheme()),
        };

        Ok(Self {
            base_url,
            username: user_trimmed.to_string(),
            password: pass_trimmed.to_string(),
        })
    }

    /// Returns a stable identifier suitable as a Windows Credential Manager account key.
    pub fn account_key(&self) -> String {
        format!("{}|{}", self.base_url, self.username)
    }

    pub fn player_api_url(&self, action: Option<&str>, extra_params: &[(&str, &str)]) -> String {
        let mut url = Url::parse(&format!("{}/player_api.php", self.base_url))
            .expect("base_url was already validated");
        {
            let mut pairs = url.query_pairs_mut();
            pairs.append_pair("username", &self.username);
            pairs.append_pair("password", &self.password);
            if let Some(act) = action {
                pairs.append_pair("action", act);
            }
            for (k, v) in extra_params {
                pairs.append_pair(k, v);
            }
        }
        url.into()
    }

    pub fn live_stream_url(&self, stream_id: i64, output_format: &str) -> String {
        let ext = if output_format.trim().is_empty() {
            "ts"
        } else {
            output_format.trim().trim_start_matches('.')
        };
        format!(
            "{}/live/{}/{}/{}.{}",
            self.base_url, self.username, self.password, stream_id, ext
        )
    }

    pub fn vod_stream_url(&self, stream_id: i64, container_ext: &str) -> String {
        let ext = if container_ext.trim().is_empty() {
            "mkv"
        } else {
            container_ext.trim().trim_start_matches('.')
        };
        format!(
            "{}/movie/{}/{}/{}.{}",
            self.base_url, self.username, self.password, stream_id, ext
        )
    }

    pub fn series_episode_url(&self, episode_id: &str, container_ext: &str) -> String {
        let ext = if container_ext.trim().is_empty() {
            "mkv"
        } else {
            container_ext.trim().trim_start_matches('.')
        };
        format!(
            "{}/series/{}/{}/{}.{}",
            self.base_url,
            self.username,
            self.password,
            episode_id.trim(),
            ext
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_get_php_m3u_url() {
        let url = "http://example.iptv.test:2082/get.php?username=user123&password=pass456&type=m3u&output=mpegts";
        let creds = XtreamCredentials::from_xtream_url(url).expect("should parse");
        assert_eq!(creds.base_url, "http://example.iptv.test:2082");
        assert_eq!(creds.username, "user123");
        assert_eq!(creds.password, "pass456");
        assert_eq!(
            creds.live_stream_url(304, "ts"),
            "http://example.iptv.test:2082/live/user123/pass456/304.ts"
        );
        assert_eq!(
            creds.vod_stream_url(233, "mkv"),
            "http://example.iptv.test:2082/movie/user123/pass456/233.mkv"
        );
        assert_eq!(
            creds.series_episode_url("156211", "mkv"),
            "http://example.iptv.test:2082/series/user123/pass456/156211.mkv"
        );
    }

    #[test]
    fn parses_https_url_without_explicit_port() {
        let url = "https://panel.example.com/player_api.php?username=u&password=p";
        let creds = XtreamCredentials::from_xtream_url(url).expect("should parse");
        assert_eq!(creds.base_url, "https://panel.example.com");
        assert_eq!(creds.username, "u");
        assert_eq!(creds.password, "p");
    }

    #[test]
    fn rejects_missing_params_or_bad_scheme() {
        assert_eq!(
            XtreamCredentials::from_xtream_url("http://host:8080/get.php?username=only"),
            Err(XtreamUrlError::MissingParam("password"))
        );
        assert!(matches!(
            XtreamCredentials::from_xtream_url("ftp://host/get.php?username=a&password=b"),
            Err(XtreamUrlError::InvalidUrl(_))
        ));
    }

    #[test]
    fn from_parts_adds_http_scheme_if_missing() {
        let creds = XtreamCredentials::from_parts("panel.test:2082/", "alice", "secret")
            .expect("should construct");
        assert_eq!(creds.base_url, "http://panel.test:2082");
    }
}
