use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::serde_lenient::{
    i64_from_any, opt_f64_from_any, opt_i64_from_any, opt_string_from_any, opt_url_from_any,
    string_from_any, string_vec_from_any,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AuthResponse {
    pub user_info: UserInfo,
    #[serde(default)]
    pub server_info: Option<ServerInfo>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct UserInfo {
    #[serde(default, deserialize_with = "string_from_any")]
    pub username: String,
    #[serde(default, deserialize_with = "i64_from_any")]
    pub auth: i64,
    #[serde(default, deserialize_with = "string_from_any")]
    pub status: String,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub exp_date: Option<i64>,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub active_cons: Option<i64>,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub max_connections: Option<i64>,
    #[serde(default, deserialize_with = "string_vec_from_any")]
    pub allowed_output_formats: Vec<String>,
}

impl UserInfo {
    pub fn preferred_live_format(&self) -> String {
        if self.allowed_output_formats.iter().any(|f| f == "ts") {
            "ts".to_string()
        } else {
            self.allowed_output_formats
                .first()
                .cloned()
                .unwrap_or_else(|| "ts".to_string())
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ServerInfo {
    #[serde(default, deserialize_with = "string_from_any")]
    pub url: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub port: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub server_protocol: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub timezone: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Category {
    #[serde(default, deserialize_with = "string_from_any")]
    pub category_id: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub category_name: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub parent_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LiveStream {
    #[serde(default, deserialize_with = "i64_from_any")]
    pub num: i64,
    #[serde(default, deserialize_with = "string_from_any")]
    pub name: String,
    #[serde(default, deserialize_with = "i64_from_any")]
    pub stream_id: i64,
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub stream_icon: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub epg_channel_id: Option<String>,
    #[serde(default, deserialize_with = "string_from_any")]
    pub category_id: String,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub added: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VodStream {
    #[serde(default, deserialize_with = "i64_from_any")]
    pub num: i64,
    #[serde(default, deserialize_with = "string_from_any")]
    pub name: String,
    #[serde(default, deserialize_with = "i64_from_any")]
    pub stream_id: i64,
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub stream_icon: Option<String>,
    #[serde(default, deserialize_with = "opt_f64_from_any")]
    pub rating_5based: Option<f64>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub rating: Option<String>,
    #[serde(default, deserialize_with = "string_from_any")]
    pub category_id: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub container_extension: String,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub added: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VodInfoResponse {
    #[serde(default)]
    pub info: Option<VodDetailInfo>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VodDetailInfo {
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub cover_big: Option<String>,
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub movie_image: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub plot: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub cast: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub director: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub genre: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub releasedate: Option<String>,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub duration_secs: Option<i64>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub rating: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SeriesItem {
    #[serde(default, deserialize_with = "i64_from_any")]
    pub num: i64,
    #[serde(default, deserialize_with = "string_from_any")]
    pub name: String,
    #[serde(default, deserialize_with = "i64_from_any")]
    pub series_id: i64,
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub cover: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub plot: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub cast: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub genre: Option<String>,
    #[serde(
        default,
        rename = "releaseDate",
        alias = "releasedate",
        deserialize_with = "opt_string_from_any"
    )]
    pub release_date: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub rating: Option<String>,
    #[serde(default, deserialize_with = "string_vec_from_any")]
    pub backdrop_path: Vec<String>,
    #[serde(default, deserialize_with = "string_from_any")]
    pub category_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SeriesInfoResponse {
    #[serde(default)]
    pub info: Option<SeriesDetailInfo>,
    #[serde(default, deserialize_with = "deserialize_episodes_map")]
    pub episodes: BTreeMap<String, Vec<Episode>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SeriesDetailInfo {
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub name: Option<String>,
    /// Observed returning integer `5` on real servers; ignore non-URL values.
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub cover: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub plot: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub cast: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub director: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub genre: Option<String>,
    #[serde(
        default,
        rename = "releaseDate",
        alias = "releasedate",
        deserialize_with = "opt_string_from_any"
    )]
    pub release_date: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub rating: Option<String>,
    #[serde(default, deserialize_with = "string_vec_from_any")]
    pub backdrop_path: Vec<String>,
    #[serde(default, deserialize_with = "string_from_any")]
    pub category_id: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Episode {
    #[serde(default, deserialize_with = "string_from_any")]
    pub id: String,
    #[serde(default, deserialize_with = "i64_from_any")]
    pub episode_num: i64,
    #[serde(default, deserialize_with = "string_from_any")]
    pub title: String,
    #[serde(default, deserialize_with = "string_from_any")]
    pub container_extension: String,
    #[serde(default, deserialize_with = "i64_from_any")]
    pub season: i64,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub added: Option<i64>,
    #[serde(default)]
    pub info: Option<EpisodeInfo>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct EpisodeInfo {
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub plot: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub duration: Option<String>,
    #[serde(default, deserialize_with = "opt_i64_from_any")]
    pub duration_secs: Option<i64>,
    #[serde(default, deserialize_with = "opt_url_from_any")]
    pub movie_image: Option<String>,
    #[serde(default, deserialize_with = "opt_string_from_any")]
    pub releasedate: Option<String>,
}

/// Some panels return `episodes` as a JSON object keyed by season (`{"1": [...]}`),
/// while empty series may return `[]` or `null`.
fn deserialize_episodes_map<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, Vec<Episode>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let mut result = BTreeMap::new();
    match val {
        Some(serde_json::Value::Object(map)) => {
            for (season_key, ep_val) in map {
                if let Ok(eps) = serde_json::from_value::<Vec<Episode>>(ep_val) {
                    result.insert(season_key, eps);
                }
            }
        }
        Some(serde_json::Value::Array(arr)) => {
            for (idx, item) in arr.into_iter().enumerate() {
                if let Ok(eps) = serde_json::from_value::<Vec<Episode>>(item) {
                    result.insert((idx + 1).to_string(), eps);
                }
            }
        }
        _ => {}
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_real_quirky_categories() {
        let live_json = r#"[{"category_id":"11","category_name":"Beinsport","parent_id":0}]"#;
        let vod_json = r#"[{"category_id":"122","category_name":"افلام تونسية","parent_id":"0"}]"#;
        let live: Vec<Category> = serde_json::from_str(live_json).unwrap();
        let vod: Vec<Category> = serde_json::from_str(vod_json).unwrap();
        assert_eq!(live[0].parent_id, "0");
        assert_eq!(vod[0].parent_id, "0");
        assert_eq!(vod[0].category_name, "افلام تونسية");
    }

    #[test]
    fn deserializes_real_quirky_series_info_with_mixed_types() {
        // Mirrors exact quirks observed on the live Xtream server:
        // cover: 5, genre: 1, category_id: 1386, backdrop_path: string,
        // episode id: int, added: int, video/audio: "[]"
        let json = r#"{
            "seasons": [],
            "info": {
                "name": "قسمة العدل",
                "cover": 5,
                "plot": "Drama plot",
                "cast": "",
                "director": "2026-02-10",
                "genre": 1,
                "releaseDate": "2026-02-10",
                "rating": 5,
                "rating_5based": 2.75,
                "backdrop_path": "http://example.test/bg.jpg",
                "category_id": 1386
            },
            "episodes": {
                "1": [
                    {
                        "id": 156211,
                        "episode_num": 1,
                        "title": "قسمة العدل s01 ep01",
                        "container_extension": "mkv",
                        "added": 1773792000,
                        "season": 1,
                        "info": {
                            "releasedate": "2026-03-21 10:12:18",
                            "plot": " ",
                            "duration_secs": 360,
                            "duration": "00:49:00",
                            "movie_image": "http://example.test/ep1.jpg",
                            "video": "[]",
                            "audio": "[]"
                        }
                    }
                ]
            }
        }"#;

        let parsed: SeriesInfoResponse = serde_json::from_str(json).expect("must deserialize");
        let info = parsed.info.unwrap();
        assert_eq!(info.name.as_deref(), Some("قسمة العدل"));
        assert_eq!(info.cover, None); // integer `5` is not a URL
        assert_eq!(info.category_id, "1386");
        assert_eq!(info.backdrop_path, vec!["http://example.test/bg.jpg"]);

        let season1 = parsed.episodes.get("1").expect("season 1 present");
        assert_eq!(season1.len(), 1);
        assert_eq!(season1[0].id, "156211");
        assert_eq!(season1[0].container_extension, "mkv");
    }

    #[test]
    fn deserializes_empty_series_episodes_array() {
        let json = r#"{"info": {"name": "Empty"}, "episodes": []}"#;
        let parsed: SeriesInfoResponse = serde_json::from_str(json).unwrap();
        assert!(parsed.episodes.is_empty());
    }
}
