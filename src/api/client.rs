//! Клиент Deezer API на базе `reqwest` 0.13:
//! - Полный режим по куке `arl` через `gw-light.php` + `media.deezer.com/v1/get_url` (FLAC/MP3_320);
//! - Гостевой режим (`GUEST`) через публичный `api.deezer.com` (поиск, чарты, обложки и 30с MP3-превью).

#![allow(dead_code)]

use std::collections::HashSet;
use std::sync::{Arc, RwLock};

use reqwest::{cookie::Jar, Client};
use serde_json::json;
use tokio::sync::Mutex as AsyncMutex;
use tracing::{debug, warn};

use super::models::{
    AudioQuality, DeezerError, LyricLine, Lyrics, PlaylistData, SearchResults, TrackData, UserData,
};

const GW_LIGHT_URL: &str = "https://www.deezer.com/ajax/gw-light.php";
const DEEZER_URL: &str = "https://www.deezer.com";
const MEDIA_URL: &str = "https://media.deezer.com/v1/get_url";
const PUBLIC_API_URL: &str = "https://api.deezer.com";

/// One page of an endless genre/mood flow.
#[derive(Debug, Clone, Default)]
pub struct FlowPage {
    pub tracks: Vec<TrackData>,
    /// Editorial Deezer playlist the page came from (mood flows only).
    pub playlist_id: Option<u64>,
    /// `true` when the source may hold more items beyond this page.
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub struct Session {
    pub api_token: String,
    pub license_token: String,
    pub user_id: String,
    pub user_name: String,
}

#[derive(Clone)]
pub struct DeezerClient {
    pub(crate) http: Client,
    pub(crate) cookie_jar: Arc<Jar>,
    pub(crate) session: Arc<RwLock<Option<Session>>>,
    pub(crate) stored_arl: Arc<RwLock<Option<String>>>,
    pub(crate) login_lock: Arc<AsyncMutex<()>>,
}

impl DeezerClient {
    pub fn new() -> Result<Self, DeezerError> {
        let cookie_jar = Arc::new(Jar::default());

        let http = Client::builder()
            .cookie_provider(Arc::clone(&cookie_jar))
            .user_agent(
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            )
            .timeout(std::time::Duration::from_secs(30))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        Ok(Self {
            http,
            cookie_jar,
            session: Arc::new(RwLock::new(None)),
            stored_arl: Arc::new(RwLock::new(None)),
            login_lock: Arc::new(AsyncMutex::new(())),
        })
    }

    pub fn http(&self) -> &Client {
        &self.http
    }

    pub fn is_authenticated(&self) -> bool {
        self.session.read().ok().is_some_and(|g| g.is_some())
    }

    pub fn session(&self) -> Option<Session> {
        self.session.read().ok().and_then(|g| g.clone())
    }

    /// Аутентификация по куке `arl` через `deezer.getUserData` (потокобезопасно, с сериализацией запросов).
    pub async fn login_arl(&mut self, arl: &str) -> Result<Session, DeezerError> {
        self.login_arl_shared(arl, true).await
    }

    /// Гарантирует активную сессию без повторного логина, если `arl` уже авторизован.
    pub async fn ensure_authenticated(&self, arl: &str) -> Result<Session, DeezerError> {
        let trimmed = arl.trim();
        if let Some(s) = self.session()
            && self
                .stored_arl
                .read()
                .ok()
                .is_some_and(|g| g.as_deref() == Some(trimmed))
        {
            return Ok(s);
        }
        self.login_arl_shared(trimmed, false).await
    }

    async fn login_arl_shared(&self, arl: &str, force: bool) -> Result<Session, DeezerError> {
        let _guard = self.login_lock.lock().await;
        let trimmed = arl.trim();
        if !force
            && let Some(s) = self.session()
            && self
                .stored_arl
                .read()
                .ok()
                .is_some_and(|g| g.as_deref() == Some(trimmed))
        {
            return Ok(s);
        }

        debug!(arl_len = trimmed.len(), "Authenticating with ARL token");

        let cookie = format!("arl={trimmed}; Domain=.deezer.com; Path=/");
        if let Ok(base_url) = DEEZER_URL.parse() {
            self.cookie_jar.add_cookie_str(&cookie, &base_url);
        }

        let url =
            format!("{GW_LIGHT_URL}?method=deezer.getUserData&input=3&api_version=1.0&api_token=");

        let resp = self
            .http
            .post(&url)
            .json(&json!({}))
            .send()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let results = body
            .get("results")
            .ok_or_else(|| DeezerError::Api("Missing 'results' in getUserData response".into()))?;

        let user_data: UserData = serde_json::from_value(results.clone())
            .map_err(|e| DeezerError::Api(format!("Failed to parse user data: {e}")))?;

        if user_data.user.user_id == "0" || user_data.api_token.is_empty() {
            if let Ok(mut g) = self.session.write() {
                *g = None;
            }
            return Err(DeezerError::Auth(
                "Invalid or expired ARL token (USER_ID == 0)".into(),
            ));
        }

        let session = Session {
            api_token: user_data.api_token,
            license_token: user_data.user.options.license_token,
            user_id: user_data.user.user_id,
            user_name: user_data.user.user_name,
        };

        if let Ok(mut g) = self.session.write() {
            *g = Some(session.clone());
        }
        if let Ok(mut g) = self.stored_arl.write() {
            *g = Some(trimmed.to_string());
        }
        Ok(session)
    }

    fn api_token(&self) -> Result<String, DeezerError> {
        self.session()
            .map(|s| s.api_token)
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))
    }

    async fn gw_call_once(
        &self,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, DeezerError> {
        let api_token = self.api_token()?;
        let url =
            format!("{GW_LIGHT_URL}?method={method}&input=3&api_version=1.0&api_token={api_token}");

        let resp = self
            .http
            .post(&url)
            .json(params)
            .send()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        if let Some(error) = body
            .get("error")
            .filter(|e| e.as_object().is_some_and(|o| !o.is_empty()))
        {
            return Err(DeezerError::Api(error.to_string()));
        }

        body.get("results")
            .cloned()
            .ok_or_else(|| DeezerError::Api("Missing 'results' in response".into()))
    }

    async fn gw_call(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, DeezerError> {
        match self.gw_call_once(method, &params).await {
            Ok(v) => Ok(v),
            Err(DeezerError::Api(ref msg)) if msg.contains("VALID_TOKEN_REQUIRED") => {
                let arl_opt = self.stored_arl.read().ok().and_then(|g| g.clone());
                if let Some(arl) = arl_opt {
                    warn!(method, "gw_call: CSRF token expired, refreshing session");
                    self.login_arl_shared(&arl, true).await?;
                    return self.gw_call_once(method, &params).await;
                }
                Err(DeezerError::Api(msg.clone()))
            }
            Err(e) => Err(e),
        }
    }

    async fn gw_call_void(
        &self,
        method: &str,
        params: serde_json::Value,
    ) -> Result<(), DeezerError> {
        let _ = self.gw_call(method, params).await?;
        Ok(())
    }

    /// Парсинг массива треков из публичного API `https://api.deezer.com`.
    fn parse_public_tracks(arr: &[serde_json::Value]) -> Vec<TrackData> {
        arr.iter()
            .filter_map(|item| {
                let id = item
                    .get("id")
                    .and_then(|v| v.as_u64().map(|n| n.to_string()))?;
                let title = item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown")
                    .to_string();
                let artist = item
                    .get("artist")
                    .and_then(|a| a.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown")
                    .to_string();
                let album = item
                    .get("album")
                    .and_then(|a| a.get("title"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown")
                    .to_string();
                let cover_url_direct = item
                    .get("album")
                    .and_then(|a| {
                        a.get("cover_big")
                            .or_else(|| a.get("cover_medium"))
                            .or_else(|| a.get("cover"))
                    })
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let duration_secs = item.get("duration").and_then(|v| v.as_u64()).unwrap_or(30);
                let preview_url = item
                    .get("preview")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);

                let date_add = item
                    .get("DATE_ADD")
                    .or_else(|| item.get("TIMELINE"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                Some(TrackData {
                    track_id: id,
                    date_add,
                    title,
                    artist,
                    album,
                    duration: format!("{}:{:02}", duration_secs / 60, duration_secs % 60),
                    album_picture: String::new(),
                    track_token: None,
                    md5_origin: String::new(),
                    nb_listen: 0,
                    explicit_lyrics: item
                        .get("explicit_lyrics")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                    fallback: None,
                    preview_url,
                    cover_url_direct,
                })
            })
            .collect()
    }

    /// Очищает строку поискового запроса: заменяет дефисы и спецсимволы операторов,
    /// чтобы Deezer не воспринимал их как оператор отрицания NOT (напр. "Перекуп - BRUTALLIZM").
    pub fn sanitize_query(query: &str) -> String {
        let cleaned: String = query
            .chars()
            .map(|c| {
                if c == '-' || c == '—' || c == '–' || c == '_' {
                    ' '
                } else {
                    c
                }
            })
            .collect();
        cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Публичный пагинированный поиск треков без авторизации (`https://api.deezer.com/search`).
    pub async fn search_public_paged(
        &self,
        query: &str,
        index: usize,
        limit: usize,
    ) -> Result<SearchResults, DeezerError> {
        let sanitized = Self::sanitize_query(query);
        let q = if sanitized.is_empty() { query } else { &sanitized };
        let index_str = index.to_string();
        let limit_str = limit.to_string();

        let resp = self
            .http
            .get(format!("{PUBLIC_API_URL}/search"))
            .query(&[("q", q), ("index", &index_str), ("limit", &limit_str)])
            .send()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let arr = body
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| DeezerError::Api("Missing 'data' in public search".into()))?;

        let mut data = Self::parse_public_tracks(arr);
        let total = body
            .get("total")
            .and_then(|v| v.as_u64())
            .unwrap_or(data.len() as u64);

        // Умный фоллбэк: если запрос содержал разделитель "Title - Artist" или "Artist - Title",
        // и первичный поиск вернул 0 результатов, пробуем искать по track:"..." или artist:"..."
        if data.is_empty()
            && (query.contains(" - ") || query.contains(" — ") || query.contains('-'))
        {
            let parts: Vec<&str> = query
                .split(['-', '—', '–'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if parts.len() >= 2 {
                for candidate in &[
                    format!("track:\"{}\"", parts[0]),
                    format!("track:\"{}\"", parts[1]),
                    format!("artist:\"{}\"", parts[1]),
                    format!("artist:\"{}\"", parts[0]),
                ] {
                    if let Ok(c_resp) = self
                        .http
                        .get(format!("{PUBLIC_API_URL}/search"))
                        .query(&[
                            ("q", candidate.as_str()),
                            ("index", &index_str),
                            ("limit", &limit_str),
                        ])
                        .send()
                        .await
                        && let Ok(c_body) = c_resp.json::<serde_json::Value>().await
                        && let Some(c_arr) = c_body.get("data").and_then(|d| d.as_array())
                    {
                        let parsed = Self::parse_public_tracks(c_arr);
                        if !parsed.is_empty() {
                            data = parsed;
                            break;
                        }
                    }
                }
            }
        }

        Ok(SearchResults { data, total })
    }

    /// Публичный поиск треков без авторизации (`https://api.deezer.com/search`).
    pub async fn search_public(&self, query: &str) -> Result<SearchResults, DeezerError> {
        self.search_public_paged(query, 0, 40).await
    }

    /// Публичный топ-чарт Deezer для заполнения экранов в режиме `GUEST`.
    pub async fn get_public_chart(&self) -> Result<Vec<TrackData>, DeezerError> {
        let resp = self
            .http
            .get(format!("{PUBLIC_API_URL}/chart/0/tracks?limit=30"))
            .send()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let arr = body
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| DeezerError::Api("Missing 'data' in public chart".into()))?;

        Ok(Self::parse_public_tracks(arr))
    }

    /// Поиск треков с поддержкой пагинации (`index` и `limit`).
    pub async fn search_paged(
        &self,
        query: &str,
        index: usize,
        limit: usize,
    ) -> Result<SearchResults, DeezerError> {
        if !self.is_authenticated() {
            return self.search_public_paged(query, index, limit).await;
        }

        let sanitized = Self::sanitize_query(query);
        let q = if sanitized.is_empty() { query } else { &sanitized };

        let params = json!({
            "query": q,
            "filter": "ALL",
            "output": "TRACK",
            "start": index,
            "nb": limit,
        });

        if let Ok(results) = self.gw_call("deezer.pageSearch", params).await
            && let Some(track_section) = results.get("TRACK")
        {
            let track_array = track_section.get("data").unwrap_or(track_section);
            if let Ok(data) = serde_json::from_value::<Vec<TrackData>>(track_array.clone())
                && !data.is_empty()
            {
                let total = track_section
                    .get("total")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(data.len() as u64);
                return Ok(SearchResults { data, total });
            }
        }

        // Фоллбэк на публичный пагинированный поиск
        self.search_public_paged(query, index, limit).await
    }

    /// Поиск треков: использует `gw-light.php` при наличии сессии, иначе публичный API Deezer.
    pub async fn search(&self, query: &str) -> Result<SearchResults, DeezerError> {
        self.search_paged(query, 0, 40).await
    }

    pub async fn get_favorites(&self) -> Result<Vec<TrackData>, DeezerError> {
        let session = self
            .session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))?;

        const PAGE_SIZE: usize = 1000;
        let mut start = 0usize;
        let mut all = Vec::new();
        let mut seen = HashSet::new();

        loop {
            let params = json!({
                "user_id": session.user_id,
                "start": start,
                "nb": PAGE_SIZE,
            });

            let results = self.gw_call("favorite_song.getList", params).await?;
            let total = results.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let data = results.get("data").unwrap_or(&results);

            let page: Vec<TrackData> = serde_json::from_value(data.clone())
                .map_err(|e| DeezerError::Api(format!("Failed to parse favorites: {e}")))?;
            let page_len = page.len();

            for t in page {
                if seen.insert(t.track_id.clone()) {
                    all.push(t);
                }
            }

            start += page_len;
            if page_len < PAGE_SIZE || (total > 0 && start >= total) || start >= 20_000 {
                break;
            }
        }

        Ok(all)
    }

    pub async fn add_favorite(&self, song_id: &str) -> Result<(), DeezerError> {
        let params = json!({ "SNG_ID": song_id });
        match self.gw_call_void("favorite_song.add", params).await {
            Ok(()) => Ok(()),
            Err(DeezerError::Api(ref msg)) if msg.contains("ERROR_DATA_EXISTS") => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub async fn remove_favorite(&self, song_id: &str) -> Result<(), DeezerError> {
        let params = json!({ "SNG_ID": song_id });
        self.gw_call_void("favorite_song.remove", params).await
    }

    pub async fn get_playlists(&self) -> Result<Vec<PlaylistData>, DeezerError> {
        let session = self
            .session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))?;

        let mut collected: Vec<PlaylistData> = Vec::new();

        // 1. Запрос через приватный gw-light.php (deezer.pageProfile)
        let params = json!({
            "user_id": session.user_id,
            "tab": "playlists",
            "nb": 2000,
        });

        let is_loved_playlist = |item: &serde_json::Value| -> bool {
            item.get("is_loved_track")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
                || item
                    .get("TYPE")
                    .and_then(|v| v.as_str())
                    .is_some_and(|t| t.eq_ignore_ascii_case("loved"))
        };

        if let Ok(results) = self.gw_call("deezer.pageProfile", params).await
            && let Some(arr) = results
                .get("TAB")
                .and_then(|t| t.get("playlists"))
                .and_then(|p| p.get("data"))
                .or_else(|| results.get("data"))
                .and_then(|d| d.as_array())
        {
            for item in arr {
                if is_loved_playlist(item) {
                    continue;
                }
                if let Ok(pl) = serde_json::from_value::<PlaylistData>(item.clone())
                    && !pl.playlist_id.is_empty()
                    && !pl.playlist_title.is_empty()
                {
                    collected.push(pl);
                }
            }
        }

        // 2. Дополняем / fallback через REST API https://api.deezer.com/user/{user_id}/playlists
        let public_url = format!(
            "{PUBLIC_API_URL}/user/{}/playlists?limit=100",
            session.user_id
        );
        if let Ok(resp) = self.http.get(&public_url).send().await
            && let Ok(body) = resp.json::<serde_json::Value>().await
            && let Some(arr) = body.get("data").and_then(|d| d.as_array())
        {
            for item in arr {
                if is_loved_playlist(item) {
                    continue;
                }
                if let Ok(pl) = serde_json::from_value::<PlaylistData>(item.clone())
                    && !pl.playlist_id.is_empty()
                    && !pl.playlist_title.is_empty()
                    && !collected.iter().any(|existing| existing.playlist_id == pl.playlist_id)
                {
                    collected.push(pl);
                }
            }
        }

        Ok(collected)
    }

    /// Resolves a real Deezer `SNG_ID` when a fallback/placeholder track carries `"0"` or empty id.
    pub async fn resolve_track_id(&self, track: &TrackData) -> Option<String> {
        if !track.track_id.is_empty() && track.track_id != "0" {
            return Some(track.track_id.clone());
        }
        let q = format!("track:\"{}\" artist:\"{}\"", track.title, track.artist);
        if let Ok(res) = self.search_public_paged(&q, 0, 5).await
            && let Some(first) = res.data.first()
            && !first.track_id.is_empty()
            && first.track_id != "0"
        {
            return Some(first.track_id.clone());
        }
        None
    }


    /// Загружает треки выбранного плейлиста:
    /// - в авторизованном режиме вызывает `playlist.getSongs` через `gw-light.php` с пагинацией;
    /// - в гостевом режиме (или как fallback) вызывает публичный `https://api.deezer.com/playlist/{id}/tracks`.
    pub async fn get_playlist_tracks(&self, playlist_id: &str) -> Result<Vec<TrackData>, DeezerError> {
        if self.is_authenticated() {
            const PAGE_SIZE: usize = 1000;
            let mut start = 0usize;
            let mut all = Vec::new();
            let mut seen = HashSet::new();

            loop {
                let params = json!({
                    "playlist_id": playlist_id,
                    "start": start,
                    "nb": PAGE_SIZE,
                });
                let Ok(results) = self.gw_call("playlist.getSongs", params).await else {
                    break;
                };
                let total = results.get("total").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let data = results.get("data").unwrap_or(&results);
                let Ok(page) = serde_json::from_value::<Vec<TrackData>>(data.clone()) else {
                    break;
                };
                let page_len = page.len();
                for t in page {
                    if seen.insert(t.track_id.clone()) {
                        all.push(t);
                    }
                }
                start += page_len;
                if page_len < PAGE_SIZE || (total > 0 && start >= total) || start >= 10_000 {
                    break;
                }
            }
            if !all.is_empty() {
                return Ok(all);
            }
        }

        let resp = self
            .http
            .get(format!("{PUBLIC_API_URL}/playlist/{playlist_id}/tracks?limit=200"))
            .send()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;

        let arr = body
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| DeezerError::Api("Missing 'data' in playlist tracks response".into()))?;

        Ok(Self::parse_public_tracks(arr))
    }

    pub async fn add_to_playlist(
        &self,
        playlist_id: &str,
        song_ids: &[&str],
    ) -> Result<(), DeezerError> {
        let songs_tuple: Vec<(&str, u8)> = song_ids.iter().map(|&id| (id, 0)).collect();
        let params = json!({
            "playlist_id": playlist_id,
            "songs": songs_tuple,
        });
        self.gw_call_void("playlist.addSongs", params).await
    }

    pub async fn create_playlist(&self, title: &str) -> Result<String, DeezerError> {
        let session = self
            .session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))?;

        let params = json!({
            "playlist_title": title,
            "owner_id": session.user_id,
        });
        let results = self.gw_call("playlist.create", params).await?;

        let playlist_id = results
            .get("playlist_id")
            .and_then(|v| {
                v.as_str()
                    .map(str::to_string)
                    .or_else(|| v.as_u64().map(|n| n.to_string()))
            })
            .ok_or_else(|| DeezerError::PlaylistUnavailable("Missing playlist_id".into()))?;

        Ok(playlist_id)
    }

    pub async fn remove_from_playlist(
        &self,
        playlist_id: &str,
        song_ids: &[&str],
    ) -> Result<(), DeezerError> {
        let songs_tuple: Vec<(&str, u8)> = song_ids.iter().map(|&id| (id, 0)).collect();
        let params = json!({
            "playlist_id": playlist_id,
            "songs": songs_tuple,
        });
        self.gw_call_void("playlist.deleteSongs", params).await
    }

    pub async fn get_track(&self, song_id: &str) -> Result<TrackData, DeezerError> {
        let params = json!({ "SNG_ID": song_id, "sng_id": song_id });
        let results = self.gw_call("song.getData", params).await?;

        serde_json::from_value(results)
            .map_err(|e| DeezerError::Api(format!("Failed to parse track data: {e}")))
    }

    pub async fn get_flow(&self) -> Result<Vec<TrackData>, DeezerError> {
        if !self.is_authenticated() {
            return self.get_public_chart().await;
        }
        let session = self
            .session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))?;

        let params = json!({ "user_id": session.user_id });
        let results = self.gw_call("radio.getUserRadio", params).await?;

        let data = results
            .get("data")
            .ok_or_else(|| DeezerError::Api("Missing 'data' in flow response".into()))?;

        serde_json::from_value(data.clone())
            .map_err(|e| DeezerError::Api(format!("Failed to parse flow: {e}")))
    }

    pub async fn get_track_radio(&self, track_id: &str) -> Result<Vec<TrackData>, DeezerError> {
        // 1. Официальный gateway-метод микса по треку song.getSearchTrackMix
        if self.is_authenticated() && !track_id.is_empty() && track_id != "0" {
            let params = json!({
                "SNG_ID": track_id,
                "sng_id": track_id,
                "start_with_input_track": "true",
            });
            if let Ok(results) = self.gw_call("song.getSearchTrackMix", params).await {
                let data = results.get("data").unwrap_or(&results);
                if let Ok(tracks) = serde_json::from_value::<Vec<TrackData>>(data.clone())
                    && !tracks.is_empty()
                {
                    return Ok(tracks);
                }
            }
        }

        // 2. Радио артиста через публичный API Deezer (/artist/{id}/radio)
        if !track_id.is_empty() && track_id != "0" {
            let track_url = format!("{PUBLIC_API_URL}/track/{track_id}");
            if let Ok(resp) = self.http.get(&track_url).send().await
                && let Ok(json) = resp.json::<serde_json::Value>().await
                && let Some(artist_id) = json
                    .get("artist")
                    .and_then(|a| a.get("id"))
                    .and_then(|v| v.as_u64())
            {
                let radio_url = format!("{PUBLIC_API_URL}/artist/{artist_id}/radio");
                if let Ok(r_resp) = self.http.get(&radio_url).send().await
                    && let Ok(r_json) = r_resp.json::<serde_json::Value>().await
                    && let Some(arr) = r_json.get("data").and_then(|d| d.as_array())
                {
                    let parsed = Self::parse_public_tracks(arr);
                    if !parsed.is_empty() {
                        return Ok(parsed);
                    }
                }

                let top_url = format!("{PUBLIC_API_URL}/artist/{artist_id}/top?limit=40");
                if let Ok(t_resp) = self.http.get(&top_url).send().await
                    && let Ok(t_json) = t_resp.json::<serde_json::Value>().await
                    && let Some(arr) = t_json.get("data").and_then(|d| d.as_array())
                {
                    let parsed = Self::parse_public_tracks(arr);
                    if !parsed.is_empty() {
                        return Ok(parsed);
                    }
                }
            }
        }

        // Fallback: общий чарт
        self.get_public_chart().await
    }

    /// Stable mood id -> human-readable term for playlist search.
    fn mood_query(mood_id: &str) -> &str {
        match mood_id {
            "chill" => "Chill",
            "motivation" => "Motivation",
            "party" => "Party",
            "focus" => "Focus",
            "romance" => "Romance",
            "sad" | "melancholy" => "Sad",
            "workout" => "Workout",
            other => other,
        }
    }

    /// Picks an editorial Deezer playlist among `search/playlist` candidates.
    /// Editorial owners are named like "Rudy - Deezer Moods Editor"; when none
    /// matches, the candidate with the most tracks wins. `exclude` skips the
    /// playlist that just ran dry so the next page rotates to a new source.
    fn pick_editorial_playlist(cands: &[serde_json::Value], exclude: Option<u64>) -> Option<u64> {
        let id_of = |p: &serde_json::Value| p.get("id").and_then(|v| v.as_u64());
        let usable = |p: &serde_json::Value| {
            id_of(p).is_some_and(|id| Some(id) != exclude)
        };
        let is_editorial = |p: &serde_json::Value| {
            p.get("user")
                .and_then(|u| u.get("name"))
                .and_then(|v| v.as_str())
                .is_some_and(|n| {
                    let n = n.to_lowercase();
                    n.contains("editor") || n.contains("deezer")
                })
        };
        cands
            .iter()
            .filter(|p| usable(p))
            .find(|p| is_editorial(p))
            .and_then(id_of)
            .or_else(|| {
                cands
                    .iter()
                    .filter(|p| usable(p))
                    .max_by_key(|p| p.get("nb_tracks").and_then(|v| v.as_u64()).unwrap_or(0))
                    .and_then(id_of)
            })
    }

    /// Fetches one public-API page of tracks with index pagination
    /// (`?limit=50&index=N`). The second tuple element is `false` once the
    /// endpoint returns a short (or empty) page, i.e. the source is drained.
    async fn public_tracks_page(
        &self,
        path: &str,
        index: usize,
    ) -> Result<(Vec<TrackData>, bool), DeezerError> {
        let url = format!("{PUBLIC_API_URL}/{path}?limit=50&index={index}");
        let resp = self
            .http
            .get(&url)
            .send()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;
        let body: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| DeezerError::Http(e.to_string()))?;
        let arr = body
            .get("data")
            .and_then(|d| d.as_array())
            .ok_or_else(|| DeezerError::Api(format!("Missing 'data' in {path} response")))?;
        let count = arr.len();
        Ok((Self::parse_public_tracks(arr), count >= 50))
    }

    /// Endless "flow" for a Deezer mood backed by official editorial playlists.
    ///
    /// `cached_playlist_id` reuses the playlist resolved earlier (so repeated
    /// "load more" walks down the same playlist via `index` instead of
    /// re-fetching its first page forever), `exclude_playlist_id` skips the
    /// playlist that just drained.
    pub async fn get_mood_flow(
        &self,
        mood_id: &str,
        cached_playlist_id: Option<u64>,
        exclude_playlist_id: Option<u64>,
        index: usize,
    ) -> Result<FlowPage, DeezerError> {
        if let Some(id) = cached_playlist_id {
            let (tracks, has_more) =
                self.public_tracks_page(&format!("playlist/{id}/tracks"), index)
                    .await?;
            return Ok(FlowPage {
                tracks,
                playlist_id: Some(id),
                has_more,
            });
        }

        let query = Self::mood_query(mood_id);
        if let Ok(resp) = self
            .http
            .get(format!("{PUBLIC_API_URL}/search/playlist"))
            .query(&[("q", query), ("limit", "8")])
            .send()
            .await
            && let Ok(json) = resp.json::<serde_json::Value>().await
            && let Some(arr) = json.get("data").and_then(|d| d.as_array())
            && let Some(pid) = Self::pick_editorial_playlist(arr, exclude_playlist_id)
        {
            let (tracks, has_more) =
                self.public_tracks_page(&format!("playlist/{pid}/tracks"), index)
                    .await?;
            if !tracks.is_empty() {
                return Ok(FlowPage {
                    tracks,
                    playlist_id: Some(pid),
                    has_more,
                });
            }
        }

        // Fallback: plain track search by mood word.
        if let Ok(results) = self.search_public(query).await
            && !results.data.is_empty()
        {
            return Ok(FlowPage {
                tracks: results.data,
                playlist_id: None,
                has_more: false,
            });
        }

        let tracks = self.get_public_chart().await?;
        Ok(FlowPage {
            tracks,
            ..Default::default()
        })
    }

    /// Endless "flow" for a Deezer genre: the genre's own chart walked page by
    /// page via `index`, then its first radio station, then the global chart.
    pub async fn get_genre_flow(
        &self,
        genre_id: &str,
        index: usize,
    ) -> Result<FlowPage, DeezerError> {
        if let Ok((tracks, has_more)) =
            self.public_tracks_page(&format!("chart/{genre_id}/tracks"), index)
                .await
            && !tracks.is_empty()
        {
            return Ok(FlowPage {
                tracks,
                playlist_id: None,
                has_more,
            });
        }

        if index == 0 {
            let radios_url = format!("{PUBLIC_API_URL}/genre/{genre_id}/radios");
            if let Ok(resp) = self.http.get(&radios_url).send().await
                && let Ok(json) = resp.json::<serde_json::Value>().await
                && let Some(first_radio) = json.get("data").and_then(|d| d.get(0))
                && let Some(radio_id) = first_radio.get("id").and_then(|v| v.as_u64())
                && let Ok((tracks, has_more)) = self
                    .public_tracks_page(&format!("radio/{radio_id}/tracks"), index)
                    .await
                && !tracks.is_empty()
            {
                return Ok(FlowPage {
                    tracks,
                    playlist_id: None,
                    has_more,
                });
            }
        }

        let tracks = self.get_public_chart().await?;
        Ok(FlowPage {
            tracks,
            ..Default::default()
        })
    }

    pub async fn get_lyrics(&self, track_id: &str) -> Result<Lyrics, DeezerError> {
        let session = self
            .session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))?;

        let params = json!({
            "SNG_ID": track_id,
            "sng_id": track_id,
            "user_id": session.user_id,
        });
        let results = self.gw_call("song.getLyrics", params).await?;
        let results_val = results.get("results").unwrap_or(&results);

        let plain = results_val
            .get("LYRICS_TEXT")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_default();

        let synced: Vec<LyricLine> = results_val
            .get("LYRICS_SYNC_JSON")
            .and_then(|v| v.as_array())
            .map_or_else(Vec::new, |arr| {
                arr.iter()
                    .filter_map(|item| {
                        let line = item
                            .get("line")
                            .or_else(|| item.get("Line"))
                            .and_then(|v| v.as_str())
                            .map(str::to_string)?;
                        if line.trim().is_empty() {
                            return None;
                        }
                        let time_ms = item
                            .get("milliseconds")
                            .or_else(|| item.get("TimeMS"))
                            .and_then(|v| {
                                v.as_u64()
                                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
                            })
                            .unwrap_or(0);
                        Some(LyricLine { time_ms, line })
                    })
                    .collect()
            });

        if plain.is_empty() && synced.is_empty() {
            return Err(DeezerError::NoLyrics);
        }

        Ok(Lyrics { plain, synced })
    }

    pub async fn get_stream_url(
        &self,
        track: &TrackData,
        quality: AudioQuality,
    ) -> Result<(String, AudioQuality), DeezerError> {
        let session = self
            .session()
            .ok_or_else(|| DeezerError::Auth("Not authenticated".into()))?;

        let track_token = track
            .track_token
            .as_deref()
            .ok_or_else(|| DeezerError::TrackUnavailable("Missing TRACK_TOKEN".into()))?;

        for q in quality.all_fallbacks() {
            let fmt = q.as_api_format();
            let payload = json!({
                "license_token": session.license_token,
                "media": [{
                    "type": "FULL",
                    "formats": [{
                        "cipher": "BF_CBC_STRIPE",
                        "format": fmt,
                    }]
                }],
                "track_tokens": [track_token],
            });

            let resp = self
                .http
                .post(MEDIA_URL)
                .json(&payload)
                .send()
                .await
                .map_err(|e| DeezerError::Http(e.to_string()))?;

            let body: serde_json::Value = resp
                .json()
                .await
                .map_err(|e| DeezerError::Http(e.to_string()))?;

            if let Some(url) = body
                .get("data")
                .and_then(|d| d.get(0))
                .and_then(|d| d.get("media"))
                .and_then(|m| m.get(0))
                .and_then(|m| m.get("sources"))
                .and_then(|s| s.get(0))
                .and_then(|s| s.get("url"))
                .and_then(|u| u.as_str())
            {
                return Ok((url.to_string(), q));
            }

            warn!(
                quality = fmt,
                track_id = %track.track_id,
                "get_stream_url: format unavailable, trying fallback"
            );
        }

        Err(DeezerError::QualityUnavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_client() {
        let client = DeezerClient::new().expect("new client");
        assert!(!client.is_authenticated());
    }

    #[test]
    fn pick_editorial_playlist_prefers_editor_then_busiest_and_skips_exclude() {
        let mk = |id: u64, name: &str, tracks: u64| {
            serde_json::json!({
                "id": id, "user": { "name": name }, "nb_tracks": tracks,
            })
        };
        let cands = vec![
            mk(10, "Random User", 500),
            mk(11, "Rudy - Deezer Moods Editor", 50),
            mk(12, "Laeti - Deezer Pop Editor", 80),
        ];
        assert_eq!(
            DeezerClient::pick_editorial_playlist(&cands, None),
            Some(11),
            "first editorial hit wins even when a bigger user playlist ranks higher"
        );
        assert_eq!(
            DeezerClient::pick_editorial_playlist(&cands, Some(11)),
            Some(12),
            "the playlist that just ran dry is skipped"
        );

        let plain = vec![mk(20, "Fan Curated", 30), mk(21, "My Mix", 120)];
        assert_eq!(
            DeezerClient::pick_editorial_playlist(&plain, None),
            Some(21),
            "no editorial owner -> pick the busiest playlist"
        );
        assert_eq!(DeezerClient::pick_editorial_playlist(&plain, Some(21)), Some(20));
        assert_eq!(DeezerClient::pick_editorial_playlist(&[], Some(1)), None);
    }

    #[test]
    fn mood_query_maps_aliases_and_stable_ids() {
        assert_eq!(DeezerClient::mood_query("chill"), "Chill");
        assert_eq!(DeezerClient::mood_query("sad"), "Sad");
        assert_eq!(
            DeezerClient::mood_query("melancholy"),
            "Sad",
            "the internal id is 'melancholy' but Deezer knows the 'Sad' shelf"
        );
        assert_eq!(DeezerClient::mood_query("workout"), "Workout");
    }

    #[test]
    fn test_search_results_default() {
        let results: SearchResults = serde_json::from_str("{}").unwrap();
        assert!(results.data.is_empty());
    }

    #[test]
    fn test_parse_track_search_payload() {
        let track = serde_json::json!([
            {
                "SNG_ID": 51300437,
                "SNG_TITLE": "Bohemian Rhapsody",
                "ART_NAME": "Queen",
                "ALB_TITLE": "A Night at the Opera",
                "DURATION": "05:55",
                "ALB_PICTURE": "https://e-cdns-images.dzcdn.net/images/cover/abc/264x264.jpg",
                "TRACK_TOKEN": "tok-bohemian",
                "MD5_ORIGIN": "0123456789abcdef0123456789abcdef",
                "NB_LISTEN": 1_234_567,
                "EXPLICIT_LYRICS": false
            },
            {
                "SNG_ID": 51300438,
                "SNG_TITLE": "Under Pressure",
                "ART_NAME": "Queen",
                "ALB_TITLE": "Hot Space",
                "DURATION": "03:51",
                "ALB_PICTURE": "https://e-cdns-images.dzcdn.net/images/cover/xyz/264x264.jpg",
                "MD5_ORIGIN": "fedcba9876543210fedcba9876543210",
                "NB_LISTEN": 888_000,
                "EXPLICIT_LYRICS": true
            }
        ]);
        let data: Vec<TrackData> = serde_json::from_value(track).unwrap();
        assert_eq!(data.len(), 2);
        assert_eq!(data[0].track_id, "51300437");
        assert!(data[0].has_track_token());
        assert!(!data[1].has_track_token());
    }

    #[test]
    fn test_parse_user_data_payload() {
        let payload = serde_json::json!({
            "USER": {
                "USER_ID": 51300437,
                "BLOG_NAME": "queen_fan",
                "OPTIONS": {
                    "license_token": "lic-tok",
                    "web_streaming": true,
                    "web_hq": true,
                    "web_lossless": false
                }
            },
            "checkForm": "cf-token",
            "OFFER": { "OFFER_NAME": "premium" }
        });
        let user: UserData = serde_json::from_value(payload).unwrap();
        assert_eq!(user.user.user_id, "51300437");
        assert_eq!(user.user.user_name, "queen_fan");
        assert_eq!(user.api_token, "cf-token");
    }

    #[test]
    fn test_sanitize_query() {
        assert_eq!(
            DeezerClient::sanitize_query("Перекуп - BRUTALLIZM"),
            "Перекуп BRUTALLIZM"
        );
        assert_eq!(
            DeezerClient::sanitize_query("Queen — Bohemian Rhapsody"),
            "Queen Bohemian Rhapsody"
        );
    }

    #[test]
    fn test_parse_lyric_line() {
        let line: LyricLine = serde_json::from_value(serde_json::json!({
            "TimeMS": 1_234,
            "line": "Is this the real life?"
        }))
        .unwrap();
        assert_eq!(line.time_ms, 1_234);
        assert_eq!(line.line, "Is this the real life?");
    }
}
