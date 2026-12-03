//! Глобальное состояние `deezer-tui v2.2`: связывает TUI (60 FPS), фоновый рантайм `tokio`,
//! потоковый `DeezerStream` в памяти, защиту от гонок переключения `playback_seq`,
//! переиспользование сессии `DeezerClient`, бесконечный `Flow` и адаптивный спектр.

#![allow(dead_code)]

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use ratatui::init::DefaultTerminal;
use ratatui::prelude::*;
use rtrb::Consumer;
use souvlaki::MediaControlEvent;
use tokio::sync::mpsc;

use crate::api::client::{DeezerClient, FlowPage};
use crate::api::models::{LyricLine, PlaylistData, TrackData};
use crate::audio::decoder::{
    push_all_cancelable, Decoder, DecoderCommand, StreamTechInfo,
};
use crate::audio::output::AudioOutput;
use crate::audio::prefetch::{GaplessPolicy, PrefetchSlot};
use crate::audio::ring_buffers::{create_rings, AUDIO_RING_BUFFER_CAPACITY};
use crate::audio::stream::DeezerStream;
use crate::config::AppConfig;
use crate::dsp::cavacore::{Cavacore, SpectrumResponse};
use crate::mpris::{self, Mpris};
use crate::ui::i18n::Language;
use crate::ui::theme;
use crate::ui::views::flow_lyrics::{FlowLyrics, FlowRow};
use crate::ui::views::library::{Library, LibraryFocus, LibrarySortBy, PlaylistEntry};
use crate::ui::views::now_playing::NowPlaying;
use crate::ui::views::search::{Search, SearchRow};
use crate::ui::views::settings::Settings;
use crate::ui::widgets::{CoverArt, Modal, Spectrum};

/// Предзагруженный в фоне следующий трек из очереди для мгновенного переключения.
pub struct PrefetchedTrack {
    pub track_id: String,
    pub stream: DeezerStream,
    pub is_preview: bool,
    pub cover: Option<CoverArt>,
    pub lyrics: Vec<LyricLine>,
}

/// Очередь воспроизведения для автоматического и ручного (`n`/`p`) переключения треков.
#[derive(Debug, Clone, Default)]
pub struct PlaybackQueue {
    pub tracks: Vec<TrackData>,
    pub current_index: usize,
}

impl PlaybackQueue {
    pub fn set_queue(&mut self, tracks: Vec<TrackData>, index: usize) -> Option<TrackData> {
        if tracks.is_empty() {
            self.tracks.clear();
            self.current_index = 0;
            return None;
        }
        let clamped = index.min(tracks.len() - 1);
        self.tracks = tracks;
        self.current_index = clamped;
        self.tracks.get(clamped).cloned()
    }

    pub fn peek_next(&self) -> Option<TrackData> {
        self.tracks.get(self.current_index + 1).cloned()
    }

    pub fn remaining(&self) -> usize {
        self.tracks
            .len()
            .saturating_sub(self.current_index.saturating_add(1))
    }

    pub fn append_tracks(&mut self, more: &[TrackData]) {
        for t in more {
            if !self.tracks.iter().any(|existing| existing.track_id == t.track_id) {
                self.tracks.push(t.clone());
            }
        }
    }

    pub fn next_track(&mut self) -> Option<TrackData> {
        if self.tracks.is_empty() {
            return None;
        }
        if self.current_index + 1 < self.tracks.len() {
            self.current_index += 1;
            self.tracks.get(self.current_index).cloned()
        } else {
            None
        }
    }

    pub fn prev_track(&mut self) -> Option<TrackData> {
        if self.tracks.is_empty() {
            return None;
        }
        if self.current_index > 0 {
            self.current_index -= 1;
        }
        self.tracks.get(self.current_index).cloned()
    }
}

/// События, приходящие из фонового пула `tokio` и потока декодера в TUI.
#[allow(clippy::large_enum_variant)]
pub enum BgEvent {
    LoggedIn {
        client: DeezerClient,
        user_name: String,
        playlists: Vec<PlaylistData>,
        favorites: Vec<TrackData>,
        flow: Vec<TrackData>,
    },
    AuthFailed(String),
    SearchDone(Vec<TrackData>),
    SearchMoreLoaded(Vec<TrackData>),
    ChartLoaded(Vec<TrackData>),
    PlaylistTracksLoaded {
        playlist_id: String,
        tracks: Vec<TrackData>,
    },
    PlaylistLoadFailed {
        playlist_id: String,
        error: String,
    },
    FlowMoreLoaded {
        generation: u64,
        page: FlowPage,
    },
    FlowLoadFailed {
        generation: u64,
    },
    TrackRadioLoaded {
        seed_title: String,
        tracks: Vec<TrackData>,
    },
    FlowModeTracksLoaded {
        generation: u64,
        mode_label: String,
        tracks: Vec<TrackData>,
    },
    PlaylistAddResult {
        playlist_id: String,
        playlist_title: String,
        track: TrackData,
        result: Result<(), String>,
    },
    PlaylistRemoveResult {
        playlist_id: String,
        playlist_title: String,
        track_id: String,
        title: String,
        result: Result<(), String>,
    },
    FavoriteToggleResult {
        track: TrackData,
        make_favorite: bool,
        result: Result<(), String>,
    },
    MprisCommand(MediaControlEvent),
    TrackStarted {
        req_id: u64,
        track: TrackData,
        badge: String,
        tech_info: StreamTechInfo,
        is_preview: bool,
        vis_consumer: Consumer<f32>,
        cover: Option<CoverArt>,
        lyrics: Vec<LyricLine>,
        decoder_tx: Option<std::sync::mpsc::Sender<DecoderCommand>>,
    },
    TrackEnded {
        req_id: u64,
    },
    PlaybackError(String),
}

pub const FLOW_MODES: &[(&str, &str, bool, &str)] = &[
    ("🎵 My Flow (personal endless radio)", "my_flow", false, "standard"),
    ("🧘 Mood: Chill (relax & unwind)", "mood_chill", false, "chill"),
    ("⚡ Mood: Motivation (energy & drive)", "mood_motivation", false, "motivation"),
    ("🎉 Mood: Party (dance & fun)", "mood_party", false, "party"),
    ("🎯 Mood: Focus (work & study)", "mood_focus", false, "focus"),
    ("💖 Mood: Romance (love & warmth)", "mood_romance", false, "romance"),
    ("🌧️ Mood: Melancholy (sad & reflective)", "mood_melancholy", false, "sad"),
    ("🏋️ Mood: Workout (gym & training)", "mood_workout", false, "workout"),
    ("🎸 Genre: Rock", "genre_rock", true, "152"),
    ("🎤 Genre: Pop", "genre_pop", true, "132"),
    ("🎧 Genre: Rap & Hip-Hop", "genre_rap", true, "116"),
    ("🎛️ Genre: Electronic & Dance", "genre_electronic", true, "113"),
    ("🤘 Genre: Metal", "genre_metal", true, "464"),
    ("🎷 Genre: Jazz & Blues", "genre_jazz", true, "129"),
    ("🎻 Genre: Classical", "genre_classical", true, "98"),
    ("🌴 Genre: Reggae", "genre_reggae", true, "144"),
    ("🪕 Genre: Indie & Alternative", "genre_indie", true, "85"),
    ("🎬 Genre: Soundtracks (film & TV)", "genre_soundtracks", true, "173"),
];

pub struct App {
    /// `true` только когда конфиг был прочитан с диска: тесты строят `App`
    /// из `AppConfig::default()` и не должны перезаписывать `~/.config`.
    pub persist_config: bool,
    pub now_playing: NowPlaying,
    pub search: Search,
    pub library: Library,
    pub flow_lyrics: FlowLyrics,
    pub settings: Settings,
    pub global_spectrum: Spectrum,
    pub active_tab: u8,
    pub search_input_focused: bool,
    pub running: bool,
    pub volume: f32,
    pub config: AppConfig,
    pub client: Arc<DeezerClient>,
    pub user_label: Option<String>,
    pub status_message: Option<String>,

    // Живые коллекции треков и активная очередь воспроизведения
    pub favorite_ids: HashSet<String>,
    pub favorite_tracks: Vec<TrackData>,
    pub search_tracks: Vec<TrackData>,
    pub library_tracks: Vec<TrackData>,
    pub playlist_tracks_cache: HashMap<String, Vec<TrackData>>,
    pub flow_tracks: Vec<TrackData>,
    pub queue: PlaybackQueue,
    pub playing_from_flow: bool,
    pub loading_more_flow: bool,
    pub search_loading_more: bool,
    pub search_end_reached: bool,
    pub search_page_index: usize,
    pub search_api_offset: usize,

    // Модальные окна и меню действий
    pub show_arl_modal: bool,
    pub arl_input: String,
    pub show_track_info_modal: bool,
    pub show_help_modal: bool,
    pub show_track_menu: bool,
    pub track_menu_target: Option<TrackData>,
    pub track_menu_selected: usize,
    pub show_playlist_picker: bool,
    pub playlist_picker_selected: usize,
    pub show_flow_mode_modal: bool,
    pub flow_mode_selected: usize,
    pub current_flow_mode_idx: usize,
    /// Index cursor for the next genre/mood flow page (unused by my_flow).
    pub flow_page: usize,
    /// Editorial playlist resolved for the current mood flow.
    pub flow_mood_playlist: Option<u64>,
    /// Mood playlist that just drained; skipped when resolving the next one.
    pub flow_mood_exclude: Option<u64>,
    /// Bumped on every flow-context switch; stale background results (carrying
    /// an older `generation`) are dropped instead of leaking into the new flow.
    pub flow_generation: u64,
    pub toast_message: Option<(String, Instant)>,

    // DSP, синхронизация прогресса, защита от гонок и аудиодвижок
    pub cavacore: Cavacore,
    pub vis_consumer: Option<Consumer<f32>>,
    pub audio_output: Option<AudioOutput>,
    pub stop_decode: Arc<AtomicBool>,
    pub paused_flag: Arc<AtomicBool>,
    pub played_frames: Arc<AtomicU64>,
    pub playback_seq: Arc<AtomicU64>,
    pub current_sample_rate: u32,
    pub current_duration_secs: u64,
    pub current_track: Option<TrackData>,
    pub current_tech_info: Option<StreamTechInfo>,
    pub current_is_preview: bool,
    pub decoder_tx: Option<std::sync::mpsc::Sender<DecoderCommand>>,

    // Асинхронные фоновые задачи и кэш мгновенной предзагрузки следующего трека
    pub rt: Arc<tokio::runtime::Runtime>,
    pub bg_tx: mpsc::UnboundedSender<BgEvent>,
    pub bg_rx: mpsc::UnboundedReceiver<BgEvent>,
    pub next_prefetch_cache: Arc<Mutex<Option<PrefetchedTrack>>>,

    pub prefetch_slot: Arc<PrefetchSlot>,
    pub gapless_policy: GaplessPolicy,
    pub mpris: Option<Mpris>,
    pub mpris_attached: bool,
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl App {
    pub fn new() -> Self {
        Self::with_config(AppConfig::default())
    }

    /// Конфигурация по умолчанию (тесты, демо-режим): запись на диск выключена.
    pub fn with_config(cfg: AppConfig) -> Self {
        let mut app = Self::with_loaded_config(cfg);
        app.persist_config = false;
        app
    }

    /// Боевой путь: конфиг прочитан с диска, поэтому изменения сохраняются.
    pub fn with_loaded_config(cfg: AppConfig) -> Self {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .enable_all()
                .build()
                .expect("build tokio runtime"),
        );
        let (bg_tx, bg_rx) = mpsc::unbounded_channel();
        let mpris = Mpris::new().ok();
        let mpris_attached = if let Some(ref m) = mpris {
            let m_tx = bg_tx.clone();
            m.attach(move |ev| {
                let _ = m_tx.send(BgEvent::MprisCommand(ev));
            })
            .is_ok()
        } else {
            false
        };

        let mut global_spectrum = Spectrum::new(64);
        let demo: Vec<f32> = (0..64)
            .map(|i| {
                let x = i as f32 / 64.0;
                ((x * std::f32::consts::PI * 3.0).sin().abs() * 0.65 + 0.1).clamp(0.0, 1.0)
            })
            .collect();
        global_spectrum.set_bars(&demo);

        let cavacore = Cavacore::new(cfg.sample_rate_hz, 64)
            .with_db_scale(cfg.db_scale)
            .with_scale_mode(cfg.effective_spectrum_scale())
            .with_spread_base(cfg.effective_spectrum_spread())
            .with_abs_window(cfg.effective_spectrum_abs_db_window())
            .with_response(if cfg.effective_spectrum_fast_response() {
                SpectrumResponse::Snappy
            } else {
                SpectrumResponse::Cava
            });
        let mut settings = Settings::new();
        settings.sync_from_config(&cfg, None, None);

        let now_playing = NowPlaying {
            show_lyrics: cfg.show_lyrics,
            language: cfg.language,
            ..Default::default()
        };
        let search = Search {
            language: cfg.language,
            ..Search::default()
        };
        let library = Library {
            language: cfg.language,
            ..Library::default()
        };
        let flow_lyrics = FlowLyrics {
            show_lyrics: cfg.show_lyrics,
            language: cfg.language,
            ..Default::default()
        };

        let app = Self {
            now_playing,
            search,
            library,
            flow_lyrics,
            settings,
            global_spectrum,
            active_tab: 1,
            search_input_focused: false,
            running: true,
            volume: cfg.volume.clamp(0.0, 1.0),
            config: cfg.clone(),
            client: Arc::new(DeezerClient::new().expect("build reqwest client")),
            user_label: None,
            status_message: None,
            favorite_ids: HashSet::new(),
            favorite_tracks: Vec::new(),
            search_tracks: Vec::new(),
            library_tracks: Vec::new(),
            playlist_tracks_cache: HashMap::new(),
            flow_tracks: Vec::new(),
            queue: PlaybackQueue::default(),
            playing_from_flow: false,
            loading_more_flow: false,
            search_loading_more: false,
            search_end_reached: false,
            search_page_index: 0,
            search_api_offset: 0,
            show_arl_modal: false,
            arl_input: cfg.effective_arl().unwrap_or_default(),
            show_track_info_modal: false,
            show_help_modal: false,
            show_track_menu: false,
            track_menu_target: None,
            track_menu_selected: 0,
            show_playlist_picker: false,
            playlist_picker_selected: 0,
            show_flow_mode_modal: false,
            flow_mode_selected: 0,
            current_flow_mode_idx: 0,
            flow_page: 0,
            flow_mood_playlist: None,
            flow_mood_exclude: None,
            flow_generation: 0,
            toast_message: None,
            persist_config: true,
            cavacore,
            vis_consumer: None,
            audio_output: None,
            stop_decode: Arc::new(AtomicBool::new(false)),
            paused_flag: Arc::new(AtomicBool::new(true)),
            played_frames: Arc::new(AtomicU64::new(0)),
            playback_seq: Arc::new(AtomicU64::new(0)),
            current_sample_rate: 44_100,
            current_duration_secs: 30,
            current_track: None,
            current_tech_info: None,
            current_is_preview: false,
            decoder_tx: None,
            rt,
            bg_tx,
            bg_rx,
            next_prefetch_cache: Arc::new(Mutex::new(None)),
            prefetch_slot: Arc::new(PrefetchSlot::new()),
            gapless_policy: GaplessPolicy::default(),
            mpris,
            mpris_attached,
        };

        app.spawn_initial_load();
        app
    }

    pub fn set_search_input_focus(&mut self, focused: bool) {
        self.search_input_focused = focused;
        self.search.input_focused = focused;
    }

    fn sync_settings_view(&mut self) {
        self.settings.sync_from_config(
            &self.config,
            self.user_label.as_deref(),
            self.status_message.as_deref(),
        );
    }

    pub fn apply_language(&mut self, lang: Language) {
        self.config.language = lang;
        self.now_playing.language = lang;
        self.search.language = lang;
        self.library.language = lang;
        self.flow_lyrics.language = lang;
        self.settings.language = lang;
        if let Some(fav_pl) = self.library.playlists.iter_mut().find(|p| p.id == "fav") {
            fav_pl.title = lang.favorites_title().to_string();
        }
        self.sync_settings_view();
        self.save_config();
    }

    fn spawn_initial_load(&self) {
        let tx = self.bg_tx.clone();
        let arl_opt = self.config.effective_arl();
        self.rt.spawn(async move {
            let mut client = match DeezerClient::new() {
                Ok(c) => c,
                Err(_) => return,
            };
            if let Some(arl) = arl_opt
                && !arl.is_empty()
            {
                match client.login_arl(&arl).await {
                    Ok(session) => {
                        let playlists = client.get_playlists().await.unwrap_or_default();
                        let favorites = client.get_favorites().await.unwrap_or_default();
                        let flow = client.get_flow().await.unwrap_or_default();
                        let _ = tx.send(BgEvent::LoggedIn {
                            client,
                            user_name: session.user_name,
                            playlists,
                            favorites,
                            flow,
                        });
                        return;
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::AuthFailed(e.to_string()));
                    }
                }
            }
            if let Ok(chart) = client.get_public_chart().await {
                let _ = tx.send(BgEvent::ChartLoaded(chart));
            }
        });
    }

    /// Асинхронно подгружает новую порцию треков для бесконечного Deezer Flow.
    pub fn spawn_fetch_more_flow(&mut self) {
        if self.loading_more_flow {
            return;
        }
        self.loading_more_flow = true;
        let tx = self.bg_tx.clone();
        let client = (*self.client).clone();
        let arl_opt = self.config.effective_arl();
        let mode = FLOW_MODES.get(self.current_flow_mode_idx).copied();
        let generation = self.flow_generation;
        let index = self.flow_page;
        let mood_cached = self.flow_mood_playlist;
        let mood_excl = self.flow_mood_exclude;
        self.rt.spawn(async move {
            if !client.is_authenticated()
                && let Some(arl) = arl_opt
                && !arl.is_empty()
            {
                let _ = client.ensure_authenticated(&arl).await;
            }
            let res = match mode {
                Some((_, code, is_genre, param)) if code != "my_flow" && is_genre => {
                    client.get_genre_flow(param, index).await
                }
                Some((_, code, _, param)) if code != "my_flow" => {
                    client
                        .get_mood_flow(param, mood_cached, mood_excl, index)
                        .await
                }
                _ => client.get_flow().await.map(|tracks| FlowPage {
                    tracks,
                    playlist_id: None,
                    has_more: true,
                }),
            };

            match res {
                Ok(page) => {
                    let _ = tx.send(BgEvent::FlowMoreLoaded { generation, page });
                }
                Err(_) => {
                    let _ = tx.send(BgEvent::FlowLoadFailed { generation });
                }
            }
        });
    }

    /// Merge one flow page into the flow lists and the queue.
    ///
    /// Pages carry the flow generation they were requested under; results from
    /// a previous mode (stale `generation`) are dropped so switching a mood/genre mid
    /// load never leaks the old mode's tracks into the new flow. When the
    /// current source drains (`has_more == false`), the cursor rewinds and a
    /// mood excludes the playlist that just ended, so the next request rotates
    /// to the next editorial source instead of returning the same first page.
    fn accept_flow_page(&mut self, generation: u64, page: FlowPage) -> bool {
        if generation != self.flow_generation {
            return false;
        }
        self.flow_page = self.flow_page.saturating_add(page.tracks.len());
        if let Some(pid) = page.playlist_id {
            self.flow_mood_playlist = Some(pid);
        }
        if !page.has_more {
            self.flow_page = 0;
            if let Some(pid) = page.playlist_id {
                self.flow_mood_exclude = Some(pid);
            }
            self.flow_mood_playlist = None;
        }
        let was_stopped_at_end = self.playing_from_flow
            && self.now_playing.paused
            && self.queue.remaining() == 0;
        for t in &page.tracks {
            if !self
                .flow_tracks
                .iter()
                .any(|existing| existing.track_id == t.track_id)
            {
                self.flow_tracks.push(t.clone());
                self.flow_lyrics.flow.push(FlowRow {
                    title: t.title.clone(),
                    artist: t.artist.clone(),
                });
            }
        }
        if self.playing_from_flow {
            self.queue.append_tracks(&page.tracks);
            if was_stopped_at_end
                && let Some(next_track) = self.queue.next_track()
            {
                self.start_track_playback(next_track);
            } else {
                self.spawn_prefetch_next();
            }
        }
        true
    }

    pub fn set_toast(&mut self, msg: impl Into<String>) {
        self.toast_message = Some((msg.into(), Instant::now()));
    }

    pub fn find_cached_track_id(&self, title: &str, artist: &str) -> Option<String> {
        let all = self
            .library_tracks
            .iter()
            .chain(self.playlist_tracks_cache.values().flatten());
        for t in all {
            if t.title.eq_ignore_ascii_case(title) && t.artist.eq_ignore_ascii_case(artist) {
                return Some(t.track_id.clone());
            }
        }
        None
    }

    pub fn search_local_tracks(&self, query: &str) -> Vec<TrackData> {
        let q_clean = DeezerClient::sanitize_query(query).to_lowercase();
        let terms: Vec<&str> = q_clean.split_whitespace().collect();
        if terms.is_empty() {
            return Vec::new();
        }

        let mut matches = Vec::new();
        let mut seen = std::collections::HashSet::new();

        let all_local = self
            .library_tracks
            .iter()
            .chain(self.playlist_tracks_cache.values().flatten());

        for track in all_local {
            let title = track.title.to_lowercase();
            let artist = track.artist.to_lowercase();
            let album = track.album.to_lowercase();

            let matches_all = terms.iter().all(|term| {
                title.contains(term) || artist.contains(term) || album.contains(term)
            });

            if matches_all && seen.insert(track.track_id.clone()) {
                matches.push(track.clone());
            }
        }

        matches
    }

    pub fn active_target_track(&self) -> Option<TrackData> {
        let selected_track = match self.active_tab {
            2 => self.search_tracks.get(self.search.selected).cloned(),
            3 => {
                if let Some(track) = self.library_tracks.get(self.library.selected_track) {
                    Some(track.clone())
                } else if let Some(row) = self
                    .library
                    .playlists
                    .get(self.library.selected_playlist)
                    .and_then(|p| p.tracks.get(self.library.selected_track))
                {
                    let real_tid = if !row.track_id.is_empty() && row.track_id != "0" {
                        row.track_id.clone()
                    } else {
                        self.find_cached_track_id(&row.track, &row.artist)
                            .unwrap_or_else(|| "0".into())
                    };
                    Some(TrackData {
                        track_id: real_tid,
                        title: row.track.clone(),
                        artist: row.artist.clone(),
                        album: row.album.clone(),
                        duration: row.time.clone(),
                        ..Default::default()
                    })
                } else {
                    self.current_track.clone()
                }
            }
            4 => self.flow_tracks.get(self.flow_lyrics.selected_flow).cloned(),
            _ => self.current_track.clone(),
        };

        selected_track
            .or_else(|| self.current_track.clone())
            .or_else(|| self.queue.tracks.get(self.queue.current_index).cloned())
    }

    pub fn is_track_favorite(&self, track_id: &str) -> bool {
        if track_id.is_empty() || track_id == "0" {
            return false;
        }
        self.favorite_ids.contains(track_id)
    }

    pub fn sync_favorites_views(&mut self) {
        self.favorite_ids = self
            .favorite_tracks
            .iter()
            .filter(|t| !t.track_id.is_empty() && t.track_id != "0")
            .map(|t| t.track_id.clone())
            .collect();

        self.playlist_tracks_cache
            .insert("fav".to_string(), self.favorite_tracks.clone());

        for (idx, r) in self.search.rows.iter_mut().enumerate() {
            let tid = self
                .search_tracks
                .get(idx)
                .map(|t| t.track_id.as_str())
                .unwrap_or(r.track_id.as_str());
            r.favorite = !tid.is_empty() && tid != "0" && self.favorite_ids.contains(tid);
        }

        for pl in &mut self.library.playlists {
            if pl.id == "fav" {
                pl.title = self.config.language.favorites_title().to_string();
                pl.tracks = self
                    .favorite_tracks
                    .iter()
                    .map(|t| SearchRow {
                        track_id: t.track_id.clone(),
                        artist: t.artist.clone(),
                        album: t.album.clone(),
                        track: t.title.clone(),
                        time: t.formatted_duration(),
                        added: t.formatted_date_add(),
                        favorite: true,
                    })
                    .collect();
                pl.num_tracks = pl.tracks.len() as u64;
            } else {
                for r in &mut pl.tracks {
                    r.favorite = !r.track_id.is_empty()
                        && r.track_id != "0"
                        && self.favorite_ids.contains(&r.track_id);
                }
            }
        }

        if self
            .library
            .playlists
            .get(self.library.selected_playlist)
            .is_some_and(|p| p.id == "fav")
        {
            self.resort_active_library_playlist();
        }

        self.now_playing.is_favorite = self
            .current_track
            .as_ref()
            .is_some_and(|t| self.is_track_favorite(&t.track_id));
    }

    pub fn spawn_toggle_favorite(&mut self, track: TrackData) {
        let arl_opt = self.config.effective_arl();
        if !self.client.is_authenticated() && arl_opt.is_none() {
            self.set_toast(self.config.language.toast_need_arl());
            return;
        }
        let make_favorite = !self.is_track_favorite(&track.track_id);
        let client = Arc::clone(&self.client);
        let bg_tx = self.bg_tx.clone();
        self.rt.spawn(async move {
            if !client.is_authenticated()
                && let Some(ref arl) = arl_opt
                && let Err(e) = client.ensure_authenticated(arl).await
            {
                let _ = bg_tx.send(BgEvent::FavoriteToggleResult {
                    track,
                    make_favorite,
                    result: Err(e.to_string()),
                });
                return;
            }
            let mut resolved = track.clone();
            if resolved.track_id.is_empty() || resolved.track_id == "0" {
                match client.resolve_track_id(&resolved).await {
                    Some(id) => resolved.track_id = id,
                    None => {
                        let _ = bg_tx.send(BgEvent::FavoriteToggleResult {
                            track: resolved,
                            make_favorite,
                            result: Err("Could not resolve track ID".into()),
                        });
                        return;
                    }
                }
            }
            let tid = resolved.track_id.clone();
            let res = if make_favorite {
                client.add_favorite(&tid).await
            } else {
                client.remove_favorite(&tid).await
            };
            let _ = bg_tx.send(BgEvent::FavoriteToggleResult {
                track: resolved,
                make_favorite,
                result: res.map_err(|e| e.to_string()),
            });
        });
    }

    pub fn spawn_add_to_playlist(&mut self, pl_id: String, pl_title: String, track: TrackData) {
        if pl_id == "fav" {
            if self.is_track_favorite(&track.track_id) {
                self.set_toast(self.config.language.toast_added_fav(&track.title));
                return;
            }
            self.spawn_toggle_favorite(track);
            return;
        }

        let arl_opt = self.config.effective_arl();
        if !self.client.is_authenticated() && arl_opt.is_none() {
            self.set_toast(self.config.language.toast_need_arl());
            return;
        }

        let client = Arc::clone(&self.client);
        let bg_tx = self.bg_tx.clone();
        self.rt.spawn(async move {
            if !client.is_authenticated()
                && let Some(ref arl) = arl_opt
                && let Err(e) = client.ensure_authenticated(arl).await
            {
                let _ = bg_tx.send(BgEvent::PlaylistAddResult {
                    playlist_id: pl_id,
                    playlist_title: pl_title,
                    track,
                    result: Err(e.to_string()),
                });
                return;
            }
            let mut resolved = track.clone();
            if resolved.track_id.is_empty() || resolved.track_id == "0" {
                match client.resolve_track_id(&resolved).await {
                    Some(id) => resolved.track_id = id,
                    None => {
                        let _ = bg_tx.send(BgEvent::PlaylistAddResult {
                            playlist_id: pl_id,
                            playlist_title: pl_title,
                            track: resolved,
                            result: Err("Could not resolve track ID".into()),
                        });
                        return;
                    }
                }
            }
            let tid = resolved.track_id.clone();
            let res = client.add_to_playlist(&pl_id, &[&tid]).await;
            let _ = bg_tx.send(BgEvent::PlaylistAddResult {
                playlist_id: pl_id,
                playlist_title: pl_title,
                track: resolved,
                result: res.map_err(|e| e.to_string()),
            });
        });
    }

    pub fn spawn_remove_selected_from_library(&mut self) {
        let Some(pl) = self.library.playlists.get(self.library.selected_playlist) else {
            return;
        };
        let pl_id = pl.id.clone();
        let pl_title = pl.title.clone();
        let Some(row) = pl.tracks.get(self.library.selected_track) else {
            return;
        };
        let tid = if !row.track_id.is_empty() && row.track_id != "0" {
            row.track_id.clone()
        } else if let Some(t) = self.library_tracks.get(self.library.selected_track) {
            t.track_id.clone()
        } else {
            return;
        };
        let title = row.track.clone();
        if pl_id == "fav" {
            let track = self
                .library_tracks
                .get(self.library.selected_track)
                .cloned()
                .unwrap_or_else(|| TrackData {
                    track_id: tid,
                    title,
                    artist: row.artist.clone(),
                    album: row.album.clone(),
                    duration: row.time.clone(),
                    ..Default::default()
                });
            self.spawn_toggle_favorite(track);
            return;
        }

        let arl_opt = self.config.effective_arl();
        if !self.client.is_authenticated() && arl_opt.is_none() {
            self.set_toast(self.config.language.toast_need_arl());
            return;
        }
        let client = Arc::clone(&self.client);
        let bg_tx = self.bg_tx.clone();
        self.rt.spawn(async move {
            if !client.is_authenticated()
                && let Some(ref arl) = arl_opt
                && let Err(e) = client.ensure_authenticated(arl).await
            {
                let _ = bg_tx.send(BgEvent::PlaylistRemoveResult {
                    playlist_id: pl_id,
                    playlist_title: pl_title,
                    track_id: tid,
                    title,
                    result: Err(e.to_string()),
                });
                return;
            }
            let res = client.remove_from_playlist(&pl_id, &[&tid]).await;
            let _ = bg_tx.send(BgEvent::PlaylistRemoveResult {
                playlist_id: pl_id,
                playlist_title: pl_title,
                track_id: tid,
                title,
                result: res.map_err(|e| e.to_string()),
            });
        });
    }

    pub fn execute_track_menu_action(&mut self) {
        let Some(track) = self.track_menu_target.clone() else {
            self.show_track_menu = false;
            return;
        };

        match self.track_menu_selected {
            0 => {
                self.show_track_menu = false;
                self.spawn_toggle_favorite(track);
            }
            1 => {
                if self.library.playlists.is_empty() {
                    self.show_track_menu = false;
                    self.set_toast(self.config.language.toast_no_playlists());
                } else {
                    self.show_track_menu = false;
                    self.show_playlist_picker = true;
                    self.playlist_picker_selected = 0;
                }
            }
            2 => {
                self.show_track_menu = false;
                let client = Arc::clone(&self.client);
                let bg_tx = self.bg_tx.clone();
                let mut tid = track.track_id.clone();
                let title = track.title.clone();
                let artist = track.artist.clone();
                self.set_toast(self.config.language.toast_loading_mix(&title));
                self.rt.spawn(async move {
                    if tid.is_empty() || tid == "0" {
                        let q = format!("track:\"{}\" artist:\"{}\"", title, artist);
                        if let Ok(res) = client.search_public(&q).await
                            && let Some(first) = res.data.first()
                        {
                            tid = first.track_id.clone();
                        }
                    }
                    let tracks = client.get_track_radio(&tid).await.unwrap_or_default();
                    let _ = bg_tx.send(BgEvent::TrackRadioLoaded {
                        seed_title: title,
                        tracks,
                    });
                });
            }
            3 => {
                self.show_track_menu = false;
                self.show_track_info_modal = true;
            }
            _ => {
                self.show_track_menu = false;
            }
        }
    }

    pub fn execute_add_to_selected_playlist(&mut self) {
        self.show_playlist_picker = false;
        let Some(track) = self.track_menu_target.clone() else {
            return;
        };
        let Some(pl) = self.library.playlists.get(self.playlist_picker_selected) else {
            return;
        };
        let pl_id = pl.id.clone();
        let pl_title = pl.title.clone();
        self.spawn_add_to_playlist(pl_id, pl_title, track);
    }

    pub fn execute_select_flow_mode(&mut self) {
        self.show_flow_mode_modal = false;
        self.current_flow_mode_idx = self.flow_mode_selected;
        let Some(mode) = FLOW_MODES.get(self.flow_mode_selected) else {
            return;
        };
        let (label, code, is_genre, param) = *mode;
        self.flow_lyrics.flow_mode_label = label.to_string();
        // Switching flow context: drop the pagination cursor and any resolved
        // playlist so a fresh page-0 request starts, and invalidate in-flight
        // results of the previous mode.
        self.flow_generation += 1;
        let generation = self.flow_generation;
        self.flow_page = 0;
        self.flow_mood_playlist = None;
        self.flow_mood_exclude = None;
        self.loading_more_flow = false;
        self.set_toast(self.config.language.toast_loading_flow(label));

        let client = Arc::clone(&self.client);
        let bg_tx = self.bg_tx.clone();
        let mode_label = label.to_string();
        let arl_opt = self.config.effective_arl();
        self.rt.spawn(async move {
            let client = (*client).clone();
            if !client.is_authenticated()
                && let Some(arl) = arl_opt
                && !arl.is_empty()
            {
                let _ = client.ensure_authenticated(&arl).await;
            }
            let tracks = if code == "my_flow" {
                client.get_flow().await.unwrap_or_default()
            } else if is_genre {
                client
                    .get_genre_flow(param, 0)
                    .await
                    .unwrap_or_default()
                    .tracks
            } else {
                client
                    .get_mood_flow(param, None, None, 0)
                    .await
                    .unwrap_or_default()
                    .tracks
            };
            let _ = bg_tx.send(BgEvent::FlowModeTracksLoaded {
                generation,
                mode_label,
                tracks,
            });
        });
    }

    /// Асинхронно подгружает треки выбранного плейлиста через `DeezerClient::get_playlist_tracks`.
    pub fn spawn_load_playlist_tracks(&mut self, playlist_id: String) {
        if playlist_id.is_empty() {
            return;
        }
        if let Some(cached) = self.playlist_tracks_cache.get(&playlist_id).cloned()
            && !cached.is_empty()
        {
            self.apply_playlist_tracks(&playlist_id, cached);
            return;
        }

        self.library.loading = true;
        let tx = self.bg_tx.clone();
        let client = (*self.client).clone();
        let arl_opt = self.config.effective_arl();
        self.rt.spawn(async move {
            if !client.is_authenticated()
                && let Some(arl) = arl_opt
                && !arl.is_empty()
            {
                let _ = client.ensure_authenticated(&arl).await;
            }
            let res = if playlist_id == "fav" {
                client.get_favorites().await
            } else {
                client.get_playlist_tracks(&playlist_id).await
            };
            match res {
                Ok(tracks) => {
                    let _ = tx.send(BgEvent::PlaylistTracksLoaded {
                        playlist_id,
                        tracks,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgEvent::PlaylistLoadFailed {
                        playlist_id,
                        error: e.to_string(),
                    });
                }
            }
        });
    }

    fn apply_playlist_tracks(&mut self, playlist_id: &str, tracks: Vec<TrackData>) {
        self.playlist_tracks_cache
            .insert(playlist_id.to_string(), tracks.clone());

        let is_selected_pl = self
            .library
            .playlists
            .get(self.library.selected_playlist)
            .is_some_and(|p| p.id == playlist_id);

        if is_selected_pl {
            self.library_tracks = tracks;
            self.resort_active_library_playlist();
        } else {
            let is_fav_pl = playlist_id == "fav";
            let rows: Vec<SearchRow> = tracks
                .iter()
                .map(|t| SearchRow {
                    track_id: t.track_id.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    track: t.title.clone(),
                    time: t.formatted_duration(),
                    added: t.formatted_date_add(),
                    favorite: is_fav_pl || self.is_track_favorite(&t.track_id),
                })
                .collect();
            if let Some(entry) = self
                .library
                .playlists
                .iter_mut()
                .find(|p| p.id == playlist_id)
            {
                entry.num_tracks = rows.len() as u64;
                entry.tracks = rows;
            }
        }
    }

    /// Применяет текущую сортировку (`sort_by` + `sort_asc`) к трекам выбранного плейлиста.
    pub fn resort_active_library_playlist(&mut self) {
        let Some(pl_id) = self
            .library
            .playlists
            .get(self.library.selected_playlist)
            .map(|p| p.id.clone())
        else {
            return;
        };

        if let Some(orig) = self.playlist_tracks_cache.get(&pl_id).cloned() {
            let mut sorted = orig;
            match self.library.sort_by {
                LibrarySortBy::Default => {
                    if sorted.iter().any(|t| t.date_add > 0) {
                        sorted.sort_by(|a, b| {
                            let cmp = a.date_add.cmp(&b.date_add);
                            if self.library.sort_asc {
                                cmp
                            } else {
                                cmp.reverse()
                            }
                        });
                    } else if !self.library.sort_asc {
                        sorted.reverse();
                    }
                }
                LibrarySortBy::Title => {
                    sorted.sort_by(|a, b| {
                        let cmp = a.title.to_lowercase().cmp(&b.title.to_lowercase());
                        if self.library.sort_asc {
                            cmp
                        } else {
                            cmp.reverse()
                        }
                    });
                }
                LibrarySortBy::Artist => {
                    sorted.sort_by(|a, b| {
                        let cmp = a.artist.to_lowercase().cmp(&b.artist.to_lowercase());
                        if self.library.sort_asc {
                            cmp
                        } else {
                            cmp.reverse()
                        }
                    });
                }
                LibrarySortBy::Album => {
                    sorted.sort_by(|a, b| {
                        let cmp = a.album.to_lowercase().cmp(&b.album.to_lowercase());
                        if self.library.sort_asc {
                            cmp
                        } else {
                            cmp.reverse()
                        }
                    });
                }
            }

            let is_fav_pl = pl_id == "fav";
            let rows: Vec<SearchRow> = sorted
                .iter()
                .map(|t| SearchRow {
                    track_id: t.track_id.clone(),
                    artist: t.artist.clone(),
                    album: t.album.clone(),
                    track: t.title.clone(),
                    time: t.formatted_duration(),
                    added: t.formatted_date_add(),
                    favorite: is_fav_pl || self.is_track_favorite(&t.track_id),
                })
                .collect();

            if let Some(entry) = self.library.playlists.get_mut(self.library.selected_playlist) {
                entry.tracks = rows;
                entry.num_tracks = entry.tracks.len() as u64;
            }
            self.library_tracks = sorted;
        } else if let Some(entry) = self.library.playlists.get_mut(self.library.selected_playlist) {
            match self.library.sort_by {
                LibrarySortBy::Default => {
                    if !self.library.sort_asc {
                        entry.tracks.reverse();
                    }
                }
                LibrarySortBy::Title => {
                    entry.tracks.sort_by(|a, b| {
                        let cmp = a.track.to_lowercase().cmp(&b.track.to_lowercase());
                        if self.library.sort_asc {
                            cmp
                        } else {
                            cmp.reverse()
                        }
                    });
                }
                LibrarySortBy::Artist => {
                    entry.tracks.sort_by(|a, b| {
                        let cmp = a.artist.to_lowercase().cmp(&b.artist.to_lowercase());
                        if self.library.sort_asc {
                            cmp
                        } else {
                            cmp.reverse()
                        }
                    });
                }
                LibrarySortBy::Album => {
                    entry.tracks.sort_by(|a, b| {
                        let cmp = a.album.to_lowercase().cmp(&b.album.to_lowercase());
                        if self.library.sort_asc {
                            cmp
                        } else {
                            cmp.reverse()
                        }
                    });
                }
            }
        }
    }

    pub fn attach_vis_consumer(&mut self, consumer: Consumer<f32>) {
        self.vis_consumer = Some(consumer);
    }

    /// Текущая позиция воспроизведения в секундах из реально сыгранных `CPAL` фреймов.
    pub fn elapsed_secs(&self) -> u64 {
        let frames = self.played_frames.load(Ordering::Relaxed);
        let sr = u64::from(self.current_sample_rate.max(1));
        frames / sr
    }

    pub fn format_mm_ss(secs: u64) -> String {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }

    /// Формирует строки модального окна `[i] Track & Stream Info`.
    pub fn track_info_lines(&self) -> Vec<String> {
        let track = self.current_track.clone().unwrap_or_else(|| TrackData {
            track_id: "N/A".into(),
            title: self.now_playing.track.clone(),
            artist: self.now_playing.artist.clone(),
            album: "—".into(),
            duration: Self::format_mm_ss(self.current_duration_secs),
            ..Default::default()
        });
        let tech = self.current_tech_info.clone().unwrap_or_default();
        let size_mb = if tech.file_size_bytes > 0 {
            format!(
                "{:.2} MB ({} bytes)",
                tech.file_size_bytes as f64 / (1024.0 * 1024.0),
                tech.file_size_bytes
            )
        } else {
            String::from("0.00 MB (Live / Synth Stream)")
        };
        let mode_str = if self.current_is_preview {
            "Guest Preview (30s Unencrypted CDN)"
        } else if self.user_label.is_some() || self.config.effective_arl().is_some() {
            "HiFi BF_CBC_STRIPE (Blowfish-CBC Decrypted)"
        } else {
            "Guest Preview / Synth Fallback"
        };

        vec![
            format!("Track ID    : {}", track.track_id),
            format!("Title       : {}", track.title),
            format!("Artist      : {}", track.artist),
            format!("Album       : {}", track.album),
            format!("Codec       : {}", tech.codec_name),
            format!(
                "Sample Rate : {} Hz ({:.1} kHz)",
                tech.sample_rate,
                tech.sample_rate as f32 / 1000.0
            ),
            format!("Bit Depth   : {}-bit", tech.bits_per_sample),
            format!("Bitrate     : {} kbps", tech.bitrate_kbps),
            format!("Stream Size : {}", size_mb),
            format!("Mode        : {}", mode_str),
        ]
    }

    /// Обновляет спектр 60 FPS и прогресс воспроизведения строго по `played_frames / sample_rate`.
    pub fn step_dsp(&mut self) {
        let mut samples = Vec::new();
        if let Some(ref mut consumer) = self.vis_consumer {
            while let Ok(s) = consumer.pop() {
                samples.push(s);
            }
        }

        if !samples.is_empty() {
            let bars = self.cavacore.process(&samples);
            self.global_spectrum.set_bars(bars);
            self.now_playing.spectrum.set_bars(bars);
            self.flow_lyrics.spectrum.set_bars(bars);
            let mini_len = bars.len().min(10);
            self.search.spectrum.set_bars(&bars[..mini_len]);
        } else if self.now_playing.paused && self.vis_consumer.is_some() {
            let silence = [0.0f32; 512];
            let bars = self.cavacore.process(&silence);
            self.global_spectrum.set_bars(bars);
            self.now_playing.spectrum.set_bars(bars);
            self.flow_lyrics.spectrum.set_bars(bars);
            let mini_len = bars.len().min(10);
            self.search.spectrum.set_bars(&bars[..mini_len]);
        }

        if !self.now_playing.paused && self.vis_consumer.is_some() {
            let frames = self.played_frames.load(Ordering::Relaxed);
            let sr = f64::from(self.current_sample_rate.max(1));
            let elapsed_s = frames as f64 / sr;
            let total_s = (self.current_duration_secs.max(1)) as f64;
            let prog = (elapsed_s / total_s).clamp(0.0, 1.0) as f32;
            self.now_playing.progress = prog;
            self.search.player.progress = prog;
            self.library.player.progress = prog;
            let pos_ms = (elapsed_s * 1000.0) as u64;
            self.now_playing.position_ms = pos_ms;
            self.flow_lyrics.position_ms = pos_ms;
        }
    }

    /// Обрабатывает события, пришедшие из фонового потока `tokio` и декодера.
    fn poll_bg_events(&mut self) {
        while let Ok(ev) = self.bg_rx.try_recv() {
            match ev {
                BgEvent::LoggedIn {
                    client,
                    user_name,
                    playlists,
                    favorites,
                    flow,
                } => {
                    self.client = Arc::new(client);
                    self.user_label = Some(user_name.clone());
                    self.status_message = Some(format!("Logged in as {user_name}"));
                    self.sync_settings_view();

                    self.favorite_tracks = favorites.clone();
                    self.library_tracks = favorites.clone();
                    let mut entries = vec![PlaylistEntry {
                        id: "fav".into(),
                        title: self.config.language.favorites_title().to_string(),
                        num_tracks: favorites.len() as u64,
                        tracks: Vec::new(),
                    }];
                    for p in playlists {
                        if p.playlist_id != "fav"
                            && !entries.iter().any(|e| e.id == p.playlist_id)
                        {
                            entries.push(PlaylistEntry {
                                id: p.playlist_id,
                                title: p.playlist_title,
                                num_tracks: p.num_tracks,
                                tracks: Vec::new(),
                            });
                        }
                    }
                    self.library.playlists = entries;
                    self.library.selected_playlist = 0;
                    self.library.selected_track = 0;
                    self.sync_favorites_views();

                    if !flow.is_empty() {
                        self.flow_lyrics.flow = flow
                            .iter()
                            .map(|t| FlowRow {
                                title: t.title.clone(),
                                artist: t.artist.clone(),
                            })
                            .collect();
                        self.flow_tracks = flow;
                    }
                }
                BgEvent::AuthFailed(err) => {
                    self.user_label = None;
                    self.status_message = Some(format!("ARL Error: {err}"));
                    self.sync_settings_view();
                }
                BgEvent::ChartLoaded(tracks) => {
                    self.search.rows = tracks
                        .iter()
                        .map(|t| SearchRow {
                            track_id: t.track_id.clone(),
                            artist: t.artist.clone(),
                            album: t.album.clone(),
                            track: t.title.clone(),
                            time: t.formatted_duration(),
                            added: t.formatted_date_add(),
                            favorite: self.is_track_favorite(&t.track_id),
                        })
                        .collect();
                    self.flow_lyrics.flow = tracks
                        .iter()
                        .map(|t| FlowRow {
                            title: t.title.clone(),
                            artist: t.artist.clone(),
                        })
                        .collect();
                    let chart_rows: Vec<SearchRow> = tracks
                        .iter()
                        .map(|t| SearchRow {
                            track_id: t.track_id.clone(),
                            artist: t.artist.clone(),
                            album: t.album.clone(),
                            track: t.title.clone(),
                            time: t.formatted_duration(),
                            added: t.formatted_date_add(),
                            favorite: self.is_track_favorite(&t.track_id),
                        })
                        .collect();
                    self.library.playlists = vec![PlaylistEntry {
                        id: "chart".into(),
                        title: "Guest Chart".into(),
                        num_tracks: chart_rows.len() as u64,
                        tracks: chart_rows,
                    }];
                    self.library.selected_playlist = 0;
                    self.library.selected_track = 0;
                    self.playlist_tracks_cache
                        .insert("chart".to_string(), tracks.clone());
                    self.search_tracks = tracks.clone();
                    self.library_tracks = tracks.clone();
                    self.flow_tracks = tracks;
                }
                BgEvent::SearchDone(tracks) => {
                    self.search.loading = false;
                    self.search_api_offset = tracks.len();
                    if tracks.is_empty() {
                        self.search_end_reached = true;
                    }
                    // Объединяем полученные треки с уже отображенными локальными, удаляя дубликаты
                    for t in tracks {
                        if !self
                            .search_tracks
                            .iter()
                            .any(|existing| existing.track_id == t.track_id)
                        {
                            self.search_tracks.push(t);
                        }
                    }
                    self.search_page_index = self.search_tracks.len();
                    self.search.rows = self
                        .search_tracks
                        .iter()
                        .map(|t| SearchRow {
                            track_id: t.track_id.clone(),
                            artist: t.artist.clone(),
                            album: t.album.clone(),
                            track: t.title.clone(),
                            time: t.formatted_duration(),
                            added: t.formatted_date_add(),
                            favorite: self.is_track_favorite(&t.track_id),
                        })
                        .collect();
                }
                BgEvent::SearchMoreLoaded(more_tracks) => {
                    self.search_loading_more = false;
                    let raw_len = more_tracks.len();
                    if raw_len == 0 {
                        self.search_end_reached = true;
                    } else {
                        self.search_api_offset += raw_len;
                        let mut added = 0;
                        for t in more_tracks {
                            if !self
                                .search_tracks
                                .iter()
                                .any(|existing| existing.track_id == t.track_id)
                            {
                                self.search_tracks.push(t.clone());
                                self.search.rows.push(SearchRow {
                                    track_id: t.track_id.clone(),
                                    artist: t.artist.clone(),
                                    album: t.album.clone(),
                                    track: t.title.clone(),
                                    time: t.formatted_duration(),
                                    added: t.formatted_date_add(),
                                    favorite: self.is_track_favorite(&t.track_id),
                                });
                                added += 1;
                            }
                        }
                        if added == 0 {
                            self.search_end_reached = true;
                        } else {
                            self.search_page_index += added;
                        }
                    }
                }
                BgEvent::PlaylistTracksLoaded {
                    playlist_id,
                    tracks,
                } => {
                    self.library.loading = false;
                    self.apply_playlist_tracks(&playlist_id, tracks);
                }
                BgEvent::PlaylistLoadFailed { playlist_id: _, error } => {
                    self.library.loading = false;
                    self.set_toast(self.config.language.toast_playlist_error(&error));
                }
                BgEvent::FlowMoreLoaded { generation, page } => {
                    self.loading_more_flow = false;
                    self.accept_flow_page(generation, page);
                }
                BgEvent::FlowLoadFailed { generation } => {
                    self.loading_more_flow = false;
                    if generation == self.flow_generation {
                        self.set_toast(self.config.language.toast_flow_more_failed());
                    }
                }
                BgEvent::TrackRadioLoaded { seed_title, tracks } => {
                    if !tracks.is_empty() {
                        self.flow_generation += 1;
                        self.playing_from_flow = false;
                        self.flow_lyrics.flow = tracks
                            .iter()
                            .map(|t| FlowRow {
                                title: t.title.clone(),
                                artist: t.artist.clone(),
                            })
                            .collect();
                        self.flow_tracks = tracks.clone();
                        self.flow_lyrics.selected_flow = 0;
                        if let Some(track) = self.queue.set_queue(tracks, 0) {
                            self.start_track_playback(track);
                        }
                        self.set_toast(self.config.language.toast_radio_started(&seed_title));
                    } else {
                        self.set_toast(self.config.language.toast_no_mix(&seed_title));
                    }
                }
                BgEvent::FlowModeTracksLoaded {
                    generation,
                    mode_label,
                    tracks,
                } => {
                    if generation != self.flow_generation {
                        continue;
                    }
                    if !tracks.is_empty() {
                        self.flow_lyrics.flow_mode_label = mode_label.clone();
                        self.flow_lyrics.flow = tracks
                            .iter()
                            .map(|t| FlowRow {
                                title: t.title.clone(),
                                artist: t.artist.clone(),
                            })
                            .collect();
                        self.flow_tracks = tracks.clone();
                        self.flow_lyrics.selected_flow = 0;
                        self.playing_from_flow = true;
                        if let Some(track) = self.queue.set_queue(tracks, 0) {
                            self.start_track_playback(track);
                        }
                        self.set_toast(self.config.language.toast_flow_started(&mode_label));
                    } else {
                        self.set_toast(self.config.language.toast_flow_failed(&mode_label));
                    }
                }
                BgEvent::PlaylistAddResult {
                    playlist_id,
                    playlist_title,
                    track,
                    result,
                } => match result {
                    Ok(()) => {
                        let already_cached = self.playlist_tracks_cache.contains_key(&playlist_id);
                        let known_empty = self
                            .library
                            .playlists
                            .iter()
                            .find(|p| p.id == playlist_id)
                            .is_some_and(|p| p.num_tracks == 0 && p.tracks.is_empty());
                        if already_cached || known_empty {
                            let cached = self
                                .playlist_tracks_cache
                                .entry(playlist_id.clone())
                                .or_default();
                            if !cached.iter().any(|t| t.track_id == track.track_id) {
                                cached.push(track.clone());
                            }
                            let updated_cache = cached.clone();
                            self.apply_playlist_tracks(&playlist_id, updated_cache);
                        } else {
                            if let Some(pl) = self
                                .library
                                .playlists
                                .iter_mut()
                                .find(|p| p.id == playlist_id)
                            {
                                pl.num_tracks = pl.num_tracks.saturating_add(1);
                            }
                            self.spawn_load_playlist_tracks(playlist_id);
                        }
                        self.set_toast(
                            self.config
                                .language
                                .toast_added_playlist(&track.title, &playlist_title),
                        );
                    }
                    Err(err) => {
                        self.set_toast(self.config.language.toast_playlist_error(&err));
                    }
                },
                BgEvent::PlaylistRemoveResult {
                    playlist_id,
                    playlist_title,
                    track_id,
                    title,
                    result,
                } => match result {
                    Ok(()) => {
                        if let Some(cached) = self.playlist_tracks_cache.get_mut(&playlist_id) {
                            cached.retain(|t| t.track_id != track_id);
                            let cloned = cached.clone();
                            self.apply_playlist_tracks(&playlist_id, cloned);
                        } else if let Some(pl) = self
                            .library
                            .playlists
                            .iter_mut()
                            .find(|p| p.id == playlist_id)
                        {
                            pl.tracks.retain(|r| r.track_id != track_id);
                            pl.num_tracks = pl.tracks.len() as u64;
                        }
                        if let Some(pl) = self.library.playlists.get(self.library.selected_playlist)
                            && pl.id == playlist_id
                            && self.library.selected_track >= pl.tracks.len()
                        {
                            self.library.selected_track = pl.tracks.len().saturating_sub(1);
                        }
                        self.set_toast(
                            self.config
                                .language
                                .toast_removed_playlist(&title, &playlist_title),
                        );
                    }
                    Err(err) => {
                        self.set_toast(self.config.language.toast_playlist_error(&err));
                    }
                },
                BgEvent::FavoriteToggleResult {
                    track,
                    make_favorite,
                    result,
                } => match result {
                    Ok(()) => {
                        if make_favorite {
                            if !self
                                .favorite_tracks
                                .iter()
                                .any(|t| t.track_id == track.track_id)
                            {
                                self.favorite_tracks.insert(0, track.clone());
                            }
                            self.set_toast(self.config.language.toast_added_fav(&track.title));
                        } else {
                            self.favorite_tracks
                                .retain(|t| t.track_id != track.track_id);
                            self.set_toast(self.config.language.toast_removed_fav(&track.title));
                        }
                        self.sync_favorites_views();
                    }
                    Err(err) => {
                        self.set_toast(self.config.language.toast_fav_error(&err));
                    }
                },
                BgEvent::MprisCommand(ev) => match ev {
                    MediaControlEvent::Play => {
                        if self.now_playing.paused {
                            self.toggle_play_pause();
                        }
                    }
                    MediaControlEvent::Pause => {
                        if !self.now_playing.paused {
                            self.toggle_play_pause();
                        }
                    }
                    MediaControlEvent::Toggle => self.toggle_play_pause(),
                    MediaControlEvent::Next => self.play_next_in_queue(),
                    MediaControlEvent::Previous => self.play_prev_in_queue(),
                    MediaControlEvent::Stop => {
                        if !self.now_playing.paused {
                            self.toggle_play_pause();
                        }
                    }
                    MediaControlEvent::SetVolume(vol) => {
                        self.volume = (vol as f32).clamp(0.0, 1.0);
                        if let Some(ref out) = self.audio_output {
                            out.set_volume(self.volume);
                        }
                        self.config.volume = self.volume;
                        self.save_config();
                    }
                    _ => {}
                },
                BgEvent::TrackStarted {
                    req_id,
                    track,
                    badge,
                    tech_info,
                    is_preview,
                    vis_consumer,
                    cover,
                    lyrics,
                    decoder_tx,
                } => {
                    // Отбрасываем устаревшие события от пропущенных треков
                    if req_id != self.playback_seq.load(Ordering::SeqCst) {
                        continue;
                    }
                    self.cavacore.reset_track_gain();
                    self.now_playing.badge = badge;
                    self.now_playing.track = track.title.clone();
                    self.now_playing.artist = format!("{} — {}", track.artist, track.album);
                    self.now_playing.paused = false;
                    self.now_playing.progress = 0.0;
                    self.now_playing.is_favorite = self.is_track_favorite(&track.track_id);
                    self.now_playing.queue_pos = if self.queue.tracks.is_empty() {
                        None
                    } else {
                        Some((self.queue.current_index + 1, self.queue.tracks.len()))
                    };
                    if let Some(c) = cover {
                        self.now_playing.cover = Some(c.clone());
                        self.flow_lyrics.cover = Some(c);
                    } else {
                        let placeholder = CoverArt::solid(0x4F, 0xD1, 0xC5);
                        self.now_playing.cover = Some(placeholder.clone());
                        self.flow_lyrics.cover = Some(placeholder);
                    }
                    self.now_playing.lyrics = lyrics.clone();
                    self.now_playing.position_ms = 0;
                    self.flow_lyrics.lyrics = lyrics;
                    self.flow_lyrics.position_ms = 0;

                    if tech_info.codec_name == "SYNTH" {
                        self.set_toast("Stream unavailable — playing synth fallback");
                    }

                    if self.mpris_attached
                        && let Some(ref mpris) = self.mpris
                    {
                        let cov_url = track
                            .cover_url_direct
                            .clone()
                            .or_else(|| mpris::cover_url(&track.album_picture));
                        let _ = mpris.set_track(
                            &track.title,
                            &track.artist,
                            &track.album,
                            Duration::from_secs(tech_info.duration_secs.max(1)),
                            cov_url.as_deref(),
                        );
                        let _ = mpris.set_playback(true, Duration::ZERO);
                    }

                    if self.playing_from_flow {
                        if let Some(pos) = self
                            .flow_tracks
                            .iter()
                            .position(|t| t.track_id == track.track_id)
                        {
                            self.flow_lyrics.selected_flow = pos;
                        }
                        if self.queue.remaining() <= 3 {
                            self.spawn_fetch_more_flow();
                        }
                    }

                    self.search.player.track = track.title.clone();
                    self.search.player.artist = track.artist.clone();
                    self.search.player.paused = false;
                    self.library.player.track = track.title.clone();
                    self.library.player.artist = track.artist.clone();
                    self.library.player.paused = false;
                    self.flow_lyrics.paused = false;

                    self.current_sample_rate = tech_info.sample_rate.max(1);
                    self.current_duration_secs = tech_info.duration_secs.max(1);
                    self.current_track = Some(track);
                    self.current_tech_info = Some(tech_info);
                    self.current_is_preview = is_preview;
                    self.decoder_tx = decoder_tx;
                    self.vis_consumer = Some(vis_consumer);
                }
                BgEvent::TrackEnded { req_id } => {
                    if req_id != self.playback_seq.load(Ordering::SeqCst) {
                        continue;
                    }
                    if let Some(next_track) = self.queue.next_track() {
                        self.start_track_playback(next_track);
                        if self.playing_from_flow && self.queue.remaining() <= 3 {
                            self.spawn_fetch_more_flow();
                        }
                    } else if self.playing_from_flow {
                        self.now_playing.paused = true;
                        self.paused_flag.store(true, Ordering::SeqCst);
                        self.spawn_fetch_more_flow();
                    } else {
                        self.now_playing.paused = true;
                        self.paused_flag.store(true, Ordering::SeqCst);
                    }
                }
                BgEvent::PlaybackError(msg) => {
                    self.status_message = Some(msg);
                }
            }
        }
    }

    /// Фоновая предзагрузка следующего трека в очереди (`queue.peek_next()`) сразу после старта текущего.
    fn spawn_prefetch_next(&self) {
        let Some(next_track) = self.queue.peek_next() else {
            return;
        };
        if next_track.track_id.is_empty() || next_track.track_id == "0" {
            return;
        }
        if let Ok(guard) = self.next_prefetch_cache.lock()
            && guard
                .as_ref()
                .is_some_and(|p| p.track_id == next_track.track_id)
        {
            return;
        }

        let cache = Arc::clone(&self.next_prefetch_cache);
        let client = (*self.client).clone();
        let arl_opt = self.config.effective_arl();
        let preferred_quality = self.config.preferred_audio_quality();

        self.rt.spawn(async move {
            let mut stream_opt: Option<(DeezerStream, bool)> = None;
            let mut lyrics = Vec::new();

            if !client.is_authenticated()
                && let Some(arl) = arl_opt
                && !arl.is_empty()
            {
                let _ = client.ensure_authenticated(&arl).await;
            }

            if client.is_authenticated() {
                if let Ok(lyr) = client.get_lyrics(&next_track.track_id).await {
                    lyrics = lyr.synced;
                }
                let mut stream_url_res = if next_track.has_track_token() {
                    client.get_stream_url(&next_track, preferred_quality).await
                } else {
                    Err(crate::api::models::DeezerError::TrackUnavailable(
                        "no token".into(),
                    ))
                };
                if stream_url_res.is_err()
                    && let Ok(fresh_track) = client.get_track(&next_track.track_id).await
                {
                    stream_url_res = client.get_stream_url(&fresh_track, preferred_quality).await;
                }
                if let Ok((url, _q)) = stream_url_res
                    && let Ok(s) = DeezerStream::fetch(client.http(), &url, &next_track.track_id).await
                {
                    stream_opt = Some((s, false));
                }
            }

            if stream_opt.is_none()
                && let Some(ref preview_url) = next_track.preview_url
                && let Ok(resp) = client.http().get(preview_url).send().await
                && let Ok(bytes) = resp.bytes().await
                && let Ok(s) = DeezerStream::try_from_decrypted(&bytes)
            {
                stream_opt = Some((s, true));
            }

            let Some((stream, is_preview)) = stream_opt else {
                return;
            };

            let cover_url = next_track
                .cover_url_direct
                .clone()
                .or_else(|| mpris::cover_url(&next_track.album_picture));
            let mut cover = None;
            if let Some(url) = cover_url
                && let Ok(resp) = client.http().get(&url).send().await
                && let Ok(bytes) = resp.bytes().await
            {
                cover = CoverArt::from_bytes(&bytes).ok();
            }

            if let Ok(mut guard) = cache.lock() {
                *guard = Some(PrefetchedTrack {
                    track_id: next_track.track_id,
                    stream,
                    is_preview,
                    cover,
                    lyrics,
                });
            }
        });
    }

    /// Запускает воспроизведение выбранного трека (из кэша предзагрузки за 0 мс либо потоково).
    fn start_track_playback(&mut self, track: TrackData) {
        // Останавливаем предыдущий поток декодера и увеличиваем счётчик поколения
        self.stop_decode.store(true, Ordering::SeqCst);
        let req_id = self.playback_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let seq_ref = Arc::clone(&self.playback_seq);

        let stop_flag = Arc::new(AtomicBool::new(false));
        self.stop_decode = Arc::clone(&stop_flag);

        self.paused_flag.store(false, Ordering::SeqCst);
        let paused_flag = Arc::clone(&self.paused_flag);

        let played_frames = Arc::new(AtomicU64::new(0));
        self.played_frames = Arc::clone(&played_frames);

        self.now_playing.track = track.title.clone();
        self.now_playing.artist = format!("{} — {}", track.artist, track.album);
        self.now_playing.lyrics.clear();
        self.now_playing.position_ms = 0;
        self.flow_lyrics.lyrics.clear();
        self.flow_lyrics.position_ms = 0;
        self.now_playing.progress = 0.0;
        self.decoder_tx = None;

        // Освобождаем предыдущий аудиопоток перед открытием нового
        self.audio_output = None;

        let (audio_ring, vis_ring) = create_rings();
        let (mut audio_prod, audio_cons) = audio_ring.split();
        let (vis_prod, vis_cons) = vis_ring.split();

        match AudioOutput::new_with_sync(
            audio_cons,
            Some(vis_prod),
            self.volume,
            Arc::clone(&paused_flag),
            Arc::clone(&played_frames),
        ) {
            Ok(out) => {
                self.current_sample_rate = out.sample_rate();
                self.audio_output = Some(out);
            }
            Err(e) => {
                tracing::warn!("Не удалось открыть аудиоустройство CPAL: {e}");
                self.audio_output = None;
                self.status_message = Some(format!("Audio device error: {e}"));
            }
        }

         // Проверяем, был ли этот трек уже предзагружен в `next_prefetch_cache` 
        let prefetched_hit = self.next_prefetch_cache.lock().ok().and_then(|mut guard| {
            if guard.as_ref().is_some_and(|p| p.track_id == track.track_id) {
                guard.take()
            } else {
                None
            }
        });

        // Немедленно запускаем предзагрузку СЛЕДУЮЩЕГО трека из очереди
        self.spawn_prefetch_next();
        if self.playing_from_flow && self.queue.remaining() <= 3 {
            self.spawn_fetch_more_flow();
        }

        let tx = self.bg_tx.clone();
        let client = (*self.client).clone();
        let arl_opt = self.config.effective_arl();
        let preferred_quality = self.config.preferred_audio_quality();

        self.rt.spawn(async move {
            if stop_flag.load(Ordering::Relaxed) || seq_ref.load(Ordering::SeqCst) != req_id {
                return;
            }

            let (stream_opt, cover, lyrics) = if let Some(hit) = prefetched_hit {
                (
                    Some((hit.stream, hit.is_preview)),
                    hit.cover,
                    hit.lyrics,
                )
            } else {
                let mut s_opt: Option<(DeezerStream, bool)> = None;
                let mut lyr_vec = Vec::new();

                if !client.is_authenticated()
                    && let Some(arl) = arl_opt
                    && !arl.is_empty()
                {
                    let _ = client.ensure_authenticated(&arl).await;
                }

                if stop_flag.load(Ordering::Relaxed) || seq_ref.load(Ordering::SeqCst) != req_id {
                    return;
                }

                if client.is_authenticated() {
                    if let Ok(lyr) = client.get_lyrics(&track.track_id).await {
                        lyr_vec = lyr.synced;
                    }
                    let mut stream_url_res = if track.has_track_token() {
                        client.get_stream_url(&track, preferred_quality).await
                    } else {
                        Err(crate::api::models::DeezerError::TrackUnavailable(
                            "no token".into(),
                        ))
                    };
                    // Если токен устарел или отсутствовал — запрашиваем свежие метаданные трека
                    if stream_url_res.is_err()
                        && let Ok(fresh_track) = client.get_track(&track.track_id).await
                    {
                        let target_id = fresh_track
                            .fallback
                            .as_ref()
                            .filter(|fb| !fb.track_id.is_empty())
                            .map(|fb| fb.track_id.clone());
                        stream_url_res = client.get_stream_url(&fresh_track, preferred_quality).await;
                        if stream_url_res.is_err()
                            && let Some(fb_id) = target_id
                            && let Ok(fb_track) = client.get_track(&fb_id).await
                        {
                            stream_url_res =
                                client.get_stream_url(&fb_track, preferred_quality).await;
                        }
                    }

                    if let Ok((url, _q)) = stream_url_res
                        && let Ok(s) =
                            DeezerStream::fetch_streaming(client.http(), &url, &track.track_id)
                                .await
                    {
                        s_opt = Some((s, false));
                    }
                }

                if s_opt.is_none()
                    && let Some(ref preview_url) = track.preview_url
                    && let Ok(resp) = client.http().get(preview_url).send().await
                    && let Ok(bytes) = resp.bytes().await
                    && let Ok(s) = DeezerStream::try_from_decrypted(&bytes)
                {
                    s_opt = Some((s, true));
                }

                let cover_url = track
                    .cover_url_direct
                    .clone()
                    .or_else(|| mpris::cover_url(&track.album_picture));
                let mut cov = None;
                if let Some(url) = cover_url
                    && let Ok(resp) = client.http().get(&url).send().await
                    && let Ok(bytes) = resp.bytes().await
                {
                    cov = CoverArt::from_bytes(&bytes).ok();
                }

                (s_opt, cov, lyr_vec)
            };

            if stop_flag.load(Ordering::Relaxed) || seq_ref.load(Ordering::SeqCst) != req_id {
                return;
            }

            thread::spawn(move || {
                if stop_flag.load(Ordering::Relaxed) || seq_ref.load(Ordering::SeqCst) != req_id {
                    return;
                }
                match stream_opt {
                    Some((stream, is_preview)) => {
                        let fallback_dur = if is_preview {
                            30
                        } else {
                            track.duration_secs()
                        };
                        match Decoder::new_seekable_with_stop(
                            Box::new(stream),
                            audio_prod,
                            fallback_dur,
                            Arc::clone(&stop_flag),
                        ) {
                            Ok((mut dec, mut tech_info)) => {
                                if stop_flag.load(Ordering::Relaxed)
                                    || seq_ref.load(Ordering::SeqCst) != req_id
                                {
                                    return;
                                }
                                if is_preview {
                                    tech_info.duration_secs = tech_info.duration_secs.min(30);
                                }
                                let badge = tech_info.badge(is_preview);
                                let sample_rate = u64::from(tech_info.sample_rate.max(1));
                                let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<DecoderCommand>();

                                let _ = tx.send(BgEvent::TrackStarted {
                                    req_id,
                                    track: track.clone(),
                                    badge,
                                    tech_info,
                                    is_preview,
                                    vis_consumer: vis_cons,
                                    cover,
                                    lyrics,
                                    decoder_tx: Some(cmd_tx),
                                });

                                while !stop_flag.load(Ordering::Relaxed)
                                    && !dec.audio_producer.is_abandoned()
                                {
                                    while let Ok(DecoderCommand::Seek(target_sec)) =
                                        cmd_rx.try_recv()
                                    {
                                        if let Ok(actual_frames) = dec.seek(target_sec) {
                                            played_frames.store(actual_frames, Ordering::SeqCst);
                                        } else {
                                            played_frames.store(
                                                target_sec.saturating_mul(sample_rate),
                                                Ordering::SeqCst,
                                            );
                                        }
                                    }

                                    if paused_flag.load(Ordering::Relaxed) {
                                        thread::sleep(Duration::from_millis(15));
                                        continue;
                                    }

                                    match dec.process_next() {
                                        Ok(Some(_)) => {}
                                        Ok(None) => {
                                            while !stop_flag.load(Ordering::Relaxed)
                                                && !dec.audio_producer.is_abandoned()
                                                && dec.audio_producer.slots()
                                                    < AUDIO_RING_BUFFER_CAPACITY
                                            {
                                                if paused_flag.load(Ordering::Relaxed) {
                                                    thread::sleep(Duration::from_millis(20));
                                                    continue;
                                                }
                                                thread::sleep(Duration::from_millis(20));
                                            }
                                            if !stop_flag.load(Ordering::Relaxed)
                                                && seq_ref.load(Ordering::SeqCst) == req_id
                                            {
                                                let _ = tx.send(BgEvent::TrackEnded { req_id });
                                            }
                                            break;
                                        }
                                        Err(_) => break,
                                    }
                                }
                            }
                            Err(e) => {
                                let _ = tx.send(BgEvent::PlaybackError(format!(
                                    "Decode error: {e}"
                                )));
                            }
                        }
                    }
                    None => {
                        let tech_info = StreamTechInfo {
                            codec_name: "SYNTH".into(),
                            sample_rate: 44_100,
                            bits_per_sample: 32,
                            total_frames: 44_100 * 30,
                            duration_secs: 30,
                            bitrate_kbps: 1411,
                            file_size_bytes: 0,
                        };
                        let _ = tx.send(BgEvent::TrackStarted {
                            req_id,
                            track: track.clone(),
                            badge: "SYNTH DEMO | 44.1 kHz".to_string(),
                            tech_info,
                            is_preview: true,
                            vis_consumer: vis_cons,
                            cover,
                            lyrics,
                            decoder_tx: None,
                        });

                        let mut phase = 0usize;
                        let chunk_frames = 1024usize;
                        let mut stereo = vec![0.0f32; chunk_frames * 2];
                        while !stop_flag.load(Ordering::Relaxed) && !audio_prod.is_abandoned() {
                            if paused_flag.load(Ordering::Relaxed) {
                                thread::sleep(Duration::from_millis(20));
                                continue;
                            }
                            for i in 0..chunk_frames {
                                let t = (phase + i) as f32 / 44_100.0;
                                let env = (t * 2.5).sin().abs();
                                let bass = (2.0 * std::f32::consts::PI * 110.0 * t).sin() * 0.45;
                                let mid =
                                    (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 0.25 * env;
                                let high = (2.0 * std::f32::consts::PI * 2200.0 * t).sin()
                                    * 0.15
                                    * (1.0 - env);
                                let s = (bass + mid + high).clamp(-1.0, 1.0);
                                stereo[2 * i] = s;
                                stereo[2 * i + 1] = s;
                            }
                            phase = phase.wrapping_add(chunk_frames);
                            push_all_cancelable(&mut audio_prod, &stereo, &stop_flag);
                            thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
            });
        });
    }

    pub fn play_next_in_queue(&mut self) {
        if let Some(next) = self.queue.next_track() {
            self.start_track_playback(next);
        } else if self.playing_from_flow {
            self.spawn_fetch_more_flow();
        }
    }

    pub fn play_prev_in_queue(&mut self) {
        if let Some(prev) = self.queue.prev_track() {
            self.start_track_playback(prev);
        }
    }

    fn trigger_search(&mut self) {
        let q = self.search.query.trim().to_string();
        if q.is_empty() {
            return;
        }
        self.search.loading = true;
        self.search.selected = 0;
        self.search_page_index = 0;
        self.search_api_offset = 0;
        self.search_end_reached = false;
        self.search_loading_more = false;

        // 1. Мгновенный поиск совпадений в локальной медиатеке пользователя
        let local_matches = self.search_local_tracks(&q);
        self.search_tracks = local_matches.clone();
        self.search.rows = local_matches
            .iter()
            .map(|t| SearchRow {
                track_id: t.track_id.clone(),
                artist: t.artist.clone(),
                album: t.album.clone(),
                track: t.title.clone(),
                time: t.formatted_duration(),
                added: t.formatted_date_add(),
                favorite: self.is_track_favorite(&t.track_id),
            })
            .collect();
        self.search_page_index = self.search_tracks.len();

        let tx = self.bg_tx.clone();
        let client = Arc::clone(&self.client);
        let arl_opt = self.config.effective_arl();
        self.rt.spawn(async move {
            if !client.is_authenticated()
                && let Some(arl) = arl_opt
                && !arl.is_empty()
            {
                let _ = client.ensure_authenticated(&arl).await;
            }
            if let Ok(res) = client.search_paged(&q, 0, 30).await {
                let _ = tx.send(BgEvent::SearchDone(res.data));
            } else if let Ok(res) = client.search_public_paged(&q, 0, 30).await {
                let _ = tx.send(BgEvent::SearchDone(res.data));
            } else {
                let _ = tx.send(BgEvent::SearchDone(Vec::new()));
            }
        });
    }

    pub fn spawn_load_more_search(&mut self) {
        let q = self.search.query.trim().to_string();
        if q.is_empty() || self.search_loading_more || self.search_end_reached {
            return;
        }
        self.search_loading_more = true;
        let index = self.search_api_offset;
        let tx = self.bg_tx.clone();
        let client = Arc::clone(&self.client);

        self.rt.spawn(async move {
            if let Ok(res) = client.search_paged(&q, index, 30).await {
                let _ = tx.send(BgEvent::SearchMoreLoaded(res.data));
            } else if let Ok(res) = client.search_public_paged(&q, index, 30).await {
                let _ = tx.send(BgEvent::SearchMoreLoaded(res.data));
            } else {
                let _ = tx.send(BgEvent::SearchMoreLoaded(Vec::new()));
            }
        });
    }

    fn current_clock_hhmm() -> String {
        static CACHE: std::sync::OnceLock<Mutex<(Instant, String)>> = std::sync::OnceLock::new();
        let cache = CACHE.get_or_init(|| {
            Mutex::new((
                Instant::now() - Duration::from_secs(60),
                String::from("00:00"),
            ))
        });
        if let Ok(mut guard) = cache.lock() {
            if guard.0.elapsed() >= Duration::from_secs(15) {
                let hhmm = std::process::Command::new("date")
                    .arg("+%H:%M")
                    .output()
                    .ok()
                    .and_then(|out| {
                        if out.status.success() {
                            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                            if s.len() == 5 && s.as_bytes()[2] == b':' {
                                return Some(s);
                            }
                        }
                        None
                    })
                    .unwrap_or_else(|| {
                        let secs = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        format!("{:02}:{:02}", (secs / 3600) % 24, (secs / 60) % 60)
                    });
                *guard = (Instant::now(), hhmm);
            }
            return guard.1.clone();
        }
        String::from("00:00")
    }

    fn display_width(text: &str) -> usize {
        text.chars()
            .map(|c| {
                let cp = c as u32;
                if cp >= 0x1F300 || (0x2600..=0x27BF).contains(&cp) {
                    2
                } else {
                    1
                }
            })
            .sum()
    }

    fn draw_top_bar(&self, buf: &mut Buffer, area: Rect) {
        let y = area.top();
        let title_style = Style::default()
            .fg(theme::color_from_hex(theme::GRAD_END))
            .bg(theme::color_from_hex(theme::BG_TERMINAL))
            .bold();
        let dim_style = Style::default()
            .fg(theme::color_from_hex(theme::TEXT_SECONDARY))
            .bg(theme::color_from_hex(theme::BG_TERMINAL));
        let primary_style = Style::default()
            .fg(theme::color_from_hex(theme::TEXT_PRIMARY))
            .bg(theme::color_from_hex(theme::BG_TERMINAL))
            .bold();

        let lang = self.config.language;
        let vol_pct = (self.volume * 100.0).round() as i32;
        let clock = Self::current_clock_hhmm();
        let full_status = if let Some(ref u) = self.user_label {
            format!("{} ({u})", lang.online())
        } else if self.client.is_authenticated() {
            lang.online().to_string()
        } else {
            lang.guest().to_string()
        };
        let short_status = if self.user_label.is_some() || self.client.is_authenticated() {
            lang.online()
        } else {
            lang.guest()
        };
        let full_right = format!("{full_status} | VOL {vol_pct}% | {clock}");
        let compact_right = format!("{short_status} {vol_pct}% {clock}");

        let tabs = lang.tabs();
        let full_tabs_w: usize = tabs
            .iter()
            .enumerate()
            .map(|(i, n)| format!("[{}]{n}", i + 1).chars().count() + 2)
            .sum();

        let (right_cluster, tab_gap) =
            if (area.width as usize) > 12 + full_tabs_w + full_right.chars().count() {
                (full_right, 2usize)
            } else if (area.width as usize) > 12 + full_tabs_w + compact_right.chars().count() {
                (compact_right, 1usize)
            } else {
                (format!("{vol_pct}% {clock}"), 1usize)
            };

        let cluster_len = right_cluster.chars().count();
        let right_start = if (area.width as usize) > cluster_len + 12 {
            let rx = area.right().saturating_sub(cluster_len as u16);
            buf.set_string(rx, y, &right_cluster, dim_style);
            rx as usize
        } else {
            area.right() as usize
        };

        buf.set_string(area.left(), y, "DEEZER-TUI", title_style);

        let mut x = (area.left() as usize) + 12;
        for (i, name) in tabs.iter().enumerate() {
            let tab_num = (i + 1) as u8;
            let style = if tab_num == self.active_tab {
                primary_style
            } else {
                dim_style
            };
            let full_label = format!("[{tab_num}]{name}");
            let label = if x + full_label.chars().count() < right_start {
                full_label
            } else {
                format!("[{tab_num}]")
            };
            let len = label.chars().count();
            if x + len < right_start {
                buf.set_string(x as u16, y, label.as_str(), style);
            }
            x += len + tab_gap;
        }
    }

    fn draw_global_sidebar(&self, buf: &mut Buffer, area: Rect) {
        if area.width < 4 || area.height < 2 {
            return;
        }
        let lang = self.config.language;
        let header_style = Style::default()
            .fg(theme::color_from_hex(theme::GRAD_END))
            .bold();
        let active_style = Style::default()
            .fg(theme::color_from_hex(theme::GRAD_START))
            .bold();
        let normal_style = Style::default().fg(theme::color_from_hex(theme::TEXT_PRIMARY));
        let dim_style = Style::default().fg(theme::color_from_hex(theme::TEXT_SECONDARY));

        let max_w = area.width.saturating_sub(1) as usize;
        buf.set_string(
            area.x,
            area.y,
            lang.nav_header().chars().take(max_w).collect::<String>(),
            header_style,
        );

        let tabs = lang.tabs();
        for (y, (idx, name)) in (area.y + 1..).zip(tabs.iter().enumerate()) {
            if y >= area.bottom() {
                break;
            }
            let tab_id = (idx + 1) as u8;
            let is_active = self.active_tab == tab_id;
            let line = format!("{} [{tab_id}] {name}", if is_active { "▶" } else { " " });
            buf.set_string(
                area.x,
                y,
                line.chars().take(max_w).collect::<String>(),
                if is_active { active_style } else { normal_style },
            );
        }

        let sep_x = area.right().saturating_sub(1);
        for ry in area.top()..area.bottom() {
            buf.set_string(sep_x, ry, "│", dim_style);
        }
    }

    fn draw_global_player_bar(&self, buf: &mut Buffer, area: Rect) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let y = area.y;
        let cur_str = Self::format_mm_ss(self.elapsed_secs());
        let tot_str = Self::format_mm_ss(self.current_duration_secs);
        let play_icon = if self.now_playing.paused {
            "[▶ Space]"
        } else {
            "[⏸ Space]"
        };
        let vol_pct = (self.volume * 100.0).round() as i32;
        let right_info = format!(
            "  [⏮ p] {play_icon} [⏭ n]  {}  Vol [-/+]: {vol_pct}%",
            self.now_playing.badge
        );

        let left_time = format!("{cur_str} [←] ");
        let right_time = format!(" [→] {tot_str}");
        let fixed_chars =
            left_time.chars().count() + right_time.chars().count() + right_info.chars().count();

        let text_style = Style::default()
            .fg(theme::color_from_hex(theme::TEXT_PRIMARY))
            .bg(theme::color_from_hex(theme::BG_TERMINAL));
        let accent_style = Style::default()
            .fg(theme::color_from_hex(theme::GRAD_START))
            .bg(theme::color_from_hex(theme::BG_TERMINAL))
            .bold();
        let dim_style = Style::default()
            .fg(theme::color_from_hex(theme::TEXT_SECONDARY))
            .bg(theme::color_from_hex(theme::BG_TERMINAL));

        if (area.width as usize) > fixed_chars + 8 {
            let bar_w = (area.width as usize - fixed_chars) as u16;
            let mut x = area.x;
            buf.set_string(x, y, &left_time, text_style);
            x += left_time.chars().count() as u16;

            let cursor =
                (self.now_playing.progress.clamp(0.0, 1.0) * bar_w.saturating_sub(1) as f32) as u16;
            for bx in 0..bar_w {
                if bx < cursor {
                    buf.set_string(x + bx, y, "━", accent_style);
                } else if bx == cursor {
                    buf.set_string(x + bx, y, "●", accent_style);
                } else {
                    buf.set_string(x + bx, y, "─", dim_style);
                }
            }
            x += bar_w;

            buf.set_string(x, y, &right_time, text_style);
            x += right_time.chars().count() as u16;
            buf.set_string(x, y, &right_info, accent_style);
        } else {
            let compact = format!(
                "{cur_str}/{tot_str} [⏮ p] {play_icon} [⏭ n] {}",
                self.now_playing.badge
            );
            let truncated: String = compact.chars().take(area.width as usize).collect();
            buf.set_string(area.x, y, &truncated, accent_style);
        }
    }

    fn help_lines(&self) -> Vec<String> {
        let strip_arrows = |s: &str| {
            s.trim()
                .trim_start_matches('◄')
                .trim_end_matches('►')
                .trim()
                .to_string()
        };
        let lang = self.config.language;
        let scale = self.config.effective_spectrum_scale().label();
        let spread = strip_arrows(&self.settings.spectrum_spread_label());
        let rows = strip_arrows(&self.settings.spectrum_rows_label());
        let abs_w = strip_arrows(&self.settings.spectrum_abs_window_label());
        let resp = strip_arrows(&self.settings.spectrum_response_label());
        let vol_pct = (self.volume * 100.0).round() as i32;
        match lang {
            Language::En => vec![
                "Space          Play / Pause".into(),
                "n / >, p / <   Next / Previous track".into(),
                "← / →          Seek ∓5 s (or switch pane/setting)".into(),
                "+ / -          Volume ±5%".into(),
                "1-5 / F1-F5    Switch tabs (Now, Search, Lib, Flow, Settings)".into(),
                "/              Focus search input".into(),
                "↑ / ↓, j / k   Navigate lists & settings".into(),
                "PgUp / PgDn    Scroll ±10 rows (load more in Search)".into(),
                "m              Track Menu (favorite, playlist, mix, info)".into(),
                "f / g          Flow Modes (on Search: f focuses input)".into(),
                "a / d (Lib)    Add to playlist / Remove track".into(),
                "o / r (Lib)    Cycle sort column / Flip sort direction".into(),
                "h / l / Tab    Switch Library pane (Playlists <-> Tracks)".into(),
                "y / s / v      Toggle Lyrics / Sidebar / Spectrum".into(),
                "i / L / ,      Track Info / Edit ARL / Settings".into(),
                "? / q          This Help / Quit".into(),
                format!("--- Scale: {scale} | Window: {abs_w}"),
                format!("--- Spread: {spread} | Resp: {resp}"),
                format!(
                    "--- Rows: {rows} | Quality: {} | Vol: {vol_pct}%",
                    self.config.preferred_quality
                ),
            ],
            Language::Ru => vec![
                "Space          Пауза / Воспроизведение".into(),
                "n / >, p / <   Следующий / Предыдущий трек".into(),
                "← / →          Перемотка ∓5 с (или панель/настройка)".into(),
                "+ / -          Громкость ±5%".into(),
                "1-5 / F1-F5    Вкладки (Сейчас, Поиск, Медиатека, Поток, Настр.)".into(),
                "/              Фокус строки поиска".into(),
                "↑ / ↓, j / k   Навигация по спискам и настройкам".into(),
                "PgUp / PgDn    Прокрутка ±10 строк (догрузка в Поиске)".into(),
                "m              Меню трека (избранное, плейлист, микс, инфо)".into(),
                "f / g          Режимы Flow (в Поиске f — ввод)".into(),
                "a / d (Мед.)   Добавить в плейлист / Удалить трек".into(),
                "o / r (Мед.)   Сортировка колонки / Направление".into(),
                "h / l / Tab    Панель Медиатеки (Плейлисты <-> Треки)".into(),
                "y / s / v      Текст песни / Сайдбар / Спектр".into(),
                "i / L / ,      Инфо о треке / Ввод ARL / Настройки".into(),
                "? / q          Справка / Выход".into(),
                format!("--- Спектр: {scale} | Окно: {abs_w}"),
                format!("--- Сглаж.: {spread} | Отклик: {resp}"),
                format!(
                    "--- Строки: {rows} | Качество: {} | Громк.: {vol_pct}%",
                    self.config.preferred_quality
                ),
            ],
        }
    }

    fn draw_bottom_bar(&self, buf: &mut Buffer, area: Rect) {
        let y = area.bottom() - 1;
        let style = Style::default()
            .fg(theme::color_from_hex(theme::TEXT_SECONDARY))
            .bg(theme::color_from_hex(theme::BG_TERMINAL));
        let hotkeys = self.config.language.bottom_hotkeys();
        let truncated: String = hotkeys.chars().take(area.width as usize).collect();
        buf.set_string(area.left(), y, &truncated, style);

        if let Some((msg, instant)) = &self.toast_message
            && instant.elapsed() < Duration::from_millis(3000)
        {
            let toast_style = Style::default()
                .fg(theme::color_from_hex(theme::BG_TERMINAL))
                .bg(theme::color_from_hex(theme::GRAD_END))
                .bold();
            let toast_text = format!(" {msg} ");
            let tw = Self::display_width(&toast_text) as u16;
            if tw < area.width {
                let tx = area.right().saturating_sub(tw);
                buf.set_string(tx, y, &toast_text, toast_style);
            }
        }
    }

    pub fn render(&self, buf: &mut Buffer, area: Rect) {
        if area.is_empty() {
            return;
        }
        let bg_style = Style::default()
            .bg(theme::color_from_hex(theme::BG_TERMINAL))
            .fg(theme::color_from_hex(theme::TEXT_PRIMARY));
        buf.set_style(area, bg_style);

        self.draw_top_bar(buf, area);
        self.draw_bottom_bar(buf, area);

        if area.height >= 3 {
            let inner = Rect::new(area.left(), area.top() + 1, area.width, area.height - 2);
            if !inner.is_empty() {
                let player_rows = if inner.height >= 5 { 1u16 } else { 0u16 };
                let spec_rows = Self::spectrum_rows_for(
                    inner.height,
                    self.config.show_spectrum,
                    self.config.effective_spectrum_rows(),
                );
                let footer_h = spec_rows + player_rows;
                let viewport_h = inner.height.saturating_sub(footer_h);

                let main_area = Rect::new(inner.x, inner.y, inner.width, viewport_h);

                let content_area = if !self.config.sidebar_collapsed && main_area.width >= 64 {
                    let sb_w = 22u16;
                    let sb_rect = Rect::new(main_area.x, main_area.y, sb_w, main_area.height);
                    self.draw_global_sidebar(buf, sb_rect);
                    Rect::new(
                        main_area.x + sb_w,
                        main_area.y,
                        main_area.width - sb_w,
                        main_area.height,
                    )
                } else {
                    main_area
                };

                if !content_area.is_empty() {
                    match self.active_tab {
                        1 => (&self.now_playing).render(content_area, buf),
                        2 => (&self.search).render(content_area, buf),
                        3 => (&self.library).render(content_area, buf),
                        4 => (&self.flow_lyrics).render(content_area, buf),
                        5 => (&self.settings).render(content_area, buf),
                        _ => {}
                    }
                }

                if player_rows > 0 {
                    let player_rect = Rect::new(inner.x, inner.y + viewport_h, inner.width, 1);
                    self.draw_global_player_bar(buf, player_rect);
                }

                if spec_rows > 0 {
                    let spec_rect = Rect::new(
                        inner.x,
                        inner.y + viewport_h + player_rows,
                        inner.width,
                        spec_rows,
                    );
                    (&self.global_spectrum).render(spec_rect, buf);
                }

                if self.show_track_info_modal {
                    let lines = self.track_info_lines();
                    let mw = 68.min(inner.width).max(3);
                    let mh = (lines.len() as u16 + 3).min(inner.height).max(3);
                    let mx = inner.x + (inner.width - mw) / 2;
                    let my = inner.y + (inner.height - mh) / 2;
                    let m_area = Rect::new(mx, my, mw, mh);
                    (&Modal::new(
                        self.config.language.track_info_title(),
                        lines,
                        usize::MAX,
                    ))
                        .render(m_area, buf);
                }

                if self.show_help_modal {
                    let lines = self.help_lines();
                    let mw = 72.min(inner.width).max(3);
                    let mh = (lines.len() as u16 + 3).clamp(6, inner.height.saturating_sub(1).max(3));
                    let mx = inner.x + (inner.width.saturating_sub(mw)) / 2;
                    let my = inner.y + (inner.height.saturating_sub(mh)) / 2;
                    let m_area = Rect::new(mx, my, mw, mh);
                    (&Modal::new(
                        self.config.language.help_title(),
                        lines,
                        usize::MAX,
                    ))
                        .render(m_area, buf);
                }

                if self.show_arl_modal {
                    let mw = 60.min(inner.width).max(3);
                    let mh = 6.min(inner.height).max(3);
                    let mx = inner.x + (inner.width - mw) / 2;
                    let my = inner.y + (inner.height - mh) / 2;
                    let m_area = Rect::new(mx, my, mw, mh);
                    let display_arl = if self.arl_input.is_empty() {
                        "<paste your Deezer ARL cookie here & press Enter>".to_string()
                    } else {
                        self.arl_input.clone()
                    };
                    (&Modal::new(
                        "DEEZER ARL LOGIN (Enter = Save, Esc = Cancel)",
                        vec![display_arl],
                        0,
                    ))
                        .render(m_area, buf);
                }

                if self.show_track_menu {
                    let lang = self.config.language;
                    let target_name = self
                        .track_menu_target
                        .as_ref()
                        .map(|t| format!("{} — {}", t.title, t.artist))
                        .unwrap_or_else(|| "Track".into());
                    let is_fav = self
                        .track_menu_target
                        .as_ref()
                        .map(|t| self.is_track_favorite(&t.track_id))
                        .unwrap_or(false);
                    let options = lang.track_menu_options(is_fav);
                    let title = lang.track_menu_title(&target_name);
                    let mw = (title.chars().count() as u16 + 8)
                        .max(48)
                        .min(inner.width)
                        .max(3);
                    let mh = (options.len() as u16 + 3).min(inner.height).max(3);
                    let mx = inner.x + (inner.width.saturating_sub(mw)) / 2;
                    let my = inner.y + (inner.height.saturating_sub(mh)) / 2;
                    let m_area = Rect::new(mx, my, mw, mh);
                    (&Modal::new(title, options, self.track_menu_selected)).render(m_area, buf);
                }

                if self.show_playlist_picker {
                    let lang = self.config.language;
                    let tracks_word = lang.tracks_word();
                    let rows: Vec<String> = self
                        .library
                        .playlists
                        .iter()
                        .enumerate()
                        .map(|(i, p)| {
                            format!(
                                "{}. {} ({} {tracks_word})",
                                i + 1,
                                p.title,
                                p.tracks.len().max(p.num_tracks as usize)
                            )
                        })
                        .collect();
                    let mw = 56.min(inner.width).max(3);
                    let mh = (rows.len() as u16 + 3)
                        .clamp(5, inner.height.saturating_sub(2).max(3));
                    let mx = inner.x + (inner.width.saturating_sub(mw)) / 2;
                    let my = inner.y + (inner.height.saturating_sub(mh)) / 2;
                    let m_area = Rect::new(mx, my, mw, mh);
                    (&Modal::new(
                        lang.choose_playlist_title(),
                        rows,
                        self.playlist_picker_selected,
                    ))
                        .render(m_area, buf);
                }

                if self.show_flow_mode_modal {
                    let rows: Vec<String> = FLOW_MODES
                        .iter()
                        .map(|(label, _, _, _)| label.to_string())
                        .collect();
                    let mw = 64.min(inner.width).max(3);
                    let mh = (rows.len() as u16 + 3)
                        .clamp(6, inner.height.saturating_sub(2).max(3));
                    let mx = inner.x + (inner.width.saturating_sub(mw)) / 2;
                    let my = inner.y + (inner.height.saturating_sub(mh)) / 2;
                    let m_area = Rect::new(mx, my, mw, mh);
                    (&Modal::new(
                        self.config.language.flow_mode_modal_title(),
                        rows,
                        self.flow_mode_selected,
                    ))
                        .render(m_area, buf);
                }
            }
        }
    }

    pub fn run(&mut self) -> Result<()> {
        let mut terminal = ratatui::init();
        let res = self.loop_(&mut terminal);
        self.stop_decode.store(true, Ordering::SeqCst);
        ratatui::restore();
        res
    }

    fn loop_(&mut self, terminal: &mut DefaultTerminal) -> Result<()> {
        let interval = Duration::from_millis(16);
        let mut last = Instant::now();
        while self.running {
            self.poll_bg_events();
            self.step_dsp();
            let _ = terminal.draw(|frame| {
                let area = frame.area();
                let desired_bars = ((area.width as usize).div_ceil(2)).clamp(8, 160);
                if self.cavacore.num_bars() != desired_bars && area.width >= 16 {
                    self.cavacore.set_num_bars(desired_bars);
                    let resized_bars = self.cavacore.process(&[]);
                    self.global_spectrum = Spectrum::new(desired_bars);
                    self.global_spectrum.set_bars(resized_bars);
                    self.now_playing.spectrum = Spectrum::new(desired_bars);
                    self.now_playing.spectrum.set_bars(resized_bars);
                    self.flow_lyrics.spectrum = Spectrum::new(desired_bars);
                    self.flow_lyrics.spectrum.set_bars(resized_bars);
                }
                self.render(frame.buffer_mut(), area);
            });
            self.handle_events()?;
            let now = Instant::now();
            let elapsed = now.duration_since(last);
            if elapsed < interval {
                thread::sleep(interval - elapsed);
            }
            last = Instant::now();
        }
        Ok(())
    }

    pub fn handle_key_event(&mut self, k: crossterm::event::KeyEvent) -> Result<()> {
        use crossterm::event::{KeyCode, KeyModifiers};

        if self.show_arl_modal {
            match k.code {
                KeyCode::Esc => self.show_arl_modal = false,
                KeyCode::Backspace => {
                    self.arl_input.pop();
                }
                KeyCode::Enter => {
                    self.show_arl_modal = false;
                    let trimmed = self.arl_input.trim().to_string();
                    self.config.arl = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed)
                    };
                    self.save_config();
                    self.sync_settings_view();
                    self.spawn_initial_load();
                }
                KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                    self.arl_input.push(c);
                }
                _ => {}
            }
            return Ok(());
        }

        if self.show_track_info_modal {
            match k.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('i') | KeyCode::Char('I') => {
                    self.show_track_info_modal = false;
                }
                _ => {}
            }
            return Ok(());
        }

        if self.show_help_modal {
            match k.code {
                KeyCode::Esc | KeyCode::Enter | KeyCode::Char('?') => {
                    self.show_help_modal = false;
                }
                _ => {}
            }
            return Ok(());
        }

        if self.show_track_menu {
            let options_count = 5;
            match k.code {
                KeyCode::Esc | KeyCode::Char('m') | KeyCode::Char('M') => {
                    self.show_track_menu = false;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if self.track_menu_selected > 0 {
                        self.track_menu_selected -= 1;
                    } else {
                        self.track_menu_selected = options_count - 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.track_menu_selected + 1 < options_count {
                        self.track_menu_selected += 1;
                    } else {
                        self.track_menu_selected = 0;
                    }
                }
                KeyCode::Enter => {
                    self.execute_track_menu_action();
                }
                _ => {}
            }
            return Ok(());
        }

        if self.show_playlist_picker {
            let count = self.library.playlists.len();
            match k.code {
                KeyCode::Esc => {
                    self.show_playlist_picker = false;
                    self.show_track_menu = true;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if self.playlist_picker_selected > 0 {
                        self.playlist_picker_selected -= 1;
                    } else if count > 0 {
                        self.playlist_picker_selected = count - 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.playlist_picker_selected + 1 < count {
                        self.playlist_picker_selected += 1;
                    } else {
                        self.playlist_picker_selected = 0;
                    }
                }
                KeyCode::Enter => {
                    self.execute_add_to_selected_playlist();
                }
                _ => {}
            }
            return Ok(());
        }

        if self.show_flow_mode_modal {
            let count = FLOW_MODES.len();
            match k.code {
                KeyCode::Esc | KeyCode::Char('f') | KeyCode::Char('F') => {
                    self.show_flow_mode_modal = false;
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    if self.flow_mode_selected > 0 {
                        self.flow_mode_selected -= 1;
                    } else {
                        self.flow_mode_selected = count - 1;
                    }
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if self.flow_mode_selected + 1 < count {
                        self.flow_mode_selected += 1;
                    } else {
                        self.flow_mode_selected = 0;
                    }
                }
                KeyCode::Enter => {
                    self.execute_select_flow_mode();
                }
                _ => {}
            }
            return Ok(());
        }

        if self.active_tab == 5 && self.settings.editing_arl {
            match k.code {
                KeyCode::Esc => {
                    self.settings.editing_arl = false;
                    self.sync_settings_view();
                }
                KeyCode::Backspace => {
                    self.settings.arl_input.pop();
                }
                KeyCode::Enter => {
                    self.settings.editing_arl = false;
                    let trimmed = self.settings.arl_input.trim().to_string();
                    self.arl_input = trimmed.clone();
                    self.config.arl = if trimmed.is_empty() {
                        None
                    } else {
                        Some(trimmed)
                    };
                    self.save_config();
                    self.sync_settings_view();
                    self.spawn_initial_load();
                }
                KeyCode::Char(c)
                    if !k.modifiers.contains(KeyModifiers::CONTROL)
                        && !k.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.settings.arl_input.push(c);
                }
                _ => {}
            }
            return Ok(());
        }

        match k.code {
            KeyCode::F(1) => {
                self.set_search_input_focus(false);
                self.active_tab = 1;
                return Ok(());
            }
            KeyCode::F(2) => {
                self.active_tab = 2;
                return Ok(());
            }
            KeyCode::F(3) => {
                self.set_search_input_focus(false);
                self.active_tab = 3;
                return Ok(());
            }
            KeyCode::F(4) => {
                self.set_search_input_focus(false);
                self.active_tab = 4;
                return Ok(());
            }
            KeyCode::F(5) => {
                self.set_search_input_focus(false);
                self.sync_settings_view();
                self.active_tab = 5;
                return Ok(());
            }
            _ => {}
        }

        if self.active_tab == 2 && self.search_input_focused {
            match k.code {
                KeyCode::Enter => {
                    self.set_search_input_focus(false);
                    self.trigger_search();
                }
                KeyCode::Esc => {
                    self.set_search_input_focus(false);
                }
                KeyCode::Backspace => {
                    self.search.query.pop();
                }
                KeyCode::Char(c)
                    if !k.modifiers.contains(KeyModifiers::CONTROL)
                        && !k.modifiers.contains(KeyModifiers::ALT) =>
                {
                    self.search.query.push(c);
                }
                _ => {}
            }
            return Ok(());
        }

        match k.code {
            KeyCode::Tab => {
                if self.active_tab == 3 && !self.library.show_choose_modal {
                    self.library.toggle_focus();
                } else {
                    self.active_tab = (self.active_tab % 5) + 1;
                    if self.active_tab == 5 {
                        self.sync_settings_view();
                    }
                }
            }
            KeyCode::BackTab => {
                if self.active_tab == 3 && !self.library.show_choose_modal {
                    self.library.toggle_focus();
                } else {
                    self.active_tab = if self.active_tab <= 1 {
                        5
                    } else {
                        self.active_tab - 1
                    };
                    if self.active_tab == 5 {
                        self.sync_settings_view();
                    }
                }
            }
            KeyCode::Char('/') => {
                self.active_tab = 2;
                self.set_search_input_focus(true);
            }
            KeyCode::Char('f') | KeyCode::Char('F') => {
                if self.active_tab == 2 {
                    self.set_search_input_focus(true);
                } else {
                    self.show_flow_mode_modal = true;
                    self.flow_mode_selected = self.current_flow_mode_idx;
                }
            }
            KeyCode::Char('g') | KeyCode::Char('G') => {
                self.show_flow_mode_modal = true;
                self.flow_mode_selected = self.current_flow_mode_idx;
            }
            KeyCode::Char('m') | KeyCode::Char('M') => {
                if let Some(track) = self.active_target_track() {
                    self.track_menu_target = Some(track);
                    self.track_menu_selected = 0;
                    self.show_track_menu = true;
                } else {
                    self.set_toast(self.config.language.toast_no_track());
                }
            }
            KeyCode::Char('?') => {
                self.show_help_modal = !self.show_help_modal;
            }
            KeyCode::Char('q') => self.running = false,
            KeyCode::Char('1') => self.active_tab = 1,
            KeyCode::Char('2') => self.active_tab = 2,
            KeyCode::Char('3') => self.active_tab = 3,
            KeyCode::Char('4') => self.active_tab = 4,
            KeyCode::Char('5') | KeyCode::Char(',') => {
                self.sync_settings_view();
                self.active_tab = 5;
            }
            KeyCode::Char('i') | KeyCode::Char('I') => {
                self.show_track_info_modal = !self.show_track_info_modal;
            }
            KeyCode::Char('y') | KeyCode::Char('Y') => {
                self.toggle_lyrics();
            }
            KeyCode::Char('o') | KeyCode::Char('O')
                if self.active_tab == 3 && !self.library.show_choose_modal =>
            {
                self.library.cycle_sort_by();
                self.resort_active_library_playlist();
            }
            KeyCode::Char('r') | KeyCode::Char('R')
                if self.active_tab == 3 && !self.library.show_choose_modal =>
            {
                self.library.toggle_sort_direction();
                self.resort_active_library_playlist();
            }
            KeyCode::Char('L') => {
                self.sync_settings_view();
                self.active_tab = 5;
                self.settings.selected_row = 1;
                self.settings.editing_arl = true;
            }
            KeyCode::Char('l') if self.active_tab == 3 && !self.library.show_choose_modal => {
                self.library.focus = LibraryFocus::Tracks;
            }
            KeyCode::Char('h') if self.active_tab == 3 && !self.library.show_choose_modal => {
                self.library.focus = LibraryFocus::Playlists;
            }
            KeyCode::Char('a') if self.active_tab == 3 => {
                self.library.modal_selected = self.library.selected_playlist;
                self.library.show_choose_modal = !self.library.show_choose_modal;
            }
            KeyCode::Char('d')
                if self.active_tab == 3
                    && !self.library.show_choose_modal
                    && self.library.focus == LibraryFocus::Tracks =>
            {
                self.spawn_remove_selected_from_library();
            }
            KeyCode::Char(' ') => self.toggle_play_pause(),
            KeyCode::Char('n') | KeyCode::Char('>') => self.play_next_in_queue(),
            KeyCode::Char('p') | KeyCode::Char('<') => self.play_prev_in_queue(),
            KeyCode::Char('v') | KeyCode::Char('V') => self.toggle_spectrum(),
            KeyCode::Char('s') | KeyCode::Char('S') => self.toggle_sidebar(),
            KeyCode::Char('+') | KeyCode::Char('=') => {
                self.volume = (self.volume + 0.05).min(1.0);
                self.config.volume = self.volume;
                if let Some(ref out) = self.audio_output {
                    out.set_volume(self.volume);
                }
                if self.mpris_attached
                    && let Some(ref mpris) = self.mpris
                {
                    let _ = mpris.set_volume(f64::from(self.volume));
                }
                self.save_config();
            }
            KeyCode::Char('-') => {
                self.volume = (self.volume - 0.05).max(0.0);
                self.config.volume = self.volume;
                if let Some(ref out) = self.audio_output {
                    out.set_volume(self.volume);
                }
                if self.mpris_attached
                    && let Some(ref mpris) = self.mpris
                {
                    let _ = mpris.set_volume(f64::from(self.volume));
                }
                self.save_config();
            }
            KeyCode::Up | KeyCode::Char('k') => self.navigate_up(),
            KeyCode::Down | KeyCode::Char('j') => self.navigate_down(),
            KeyCode::PageDown => {
                match self.active_tab {
                    2 if !self.search.rows.is_empty() => {
                        self.search.selected = (self.search.selected + 10)
                            .min(self.search.rows.len().saturating_sub(1));
                        if self.search.selected + 5 >= self.search.rows.len() {
                            self.spawn_load_more_search();
                        }
                    }
                    3 if !self.library.show_choose_modal
                        && self.library.focus == LibraryFocus::Tracks =>
                    {
                        if let Some(entry) = self.library.playlists.get(self.library.selected_playlist)
                            && !entry.tracks.is_empty()
                        {
                            self.library.selected_track = (self.library.selected_track + 10)
                                .min(entry.tracks.len().saturating_sub(1));
                        }
                    }
                    4 if !self.flow_lyrics.flow.is_empty() => {
                        self.flow_lyrics.selected_flow = (self.flow_lyrics.selected_flow + 10)
                            .min(self.flow_lyrics.flow.len().saturating_sub(1));
                        if self.flow_lyrics.selected_flow + 3 >= self.flow_lyrics.flow.len() {
                            self.spawn_fetch_more_flow();
                        }
                    }
                    _ => {}
                }
            }
            KeyCode::PageUp => match self.active_tab {
                2 => {
                    self.search.selected = self.search.selected.saturating_sub(10);
                }
                3 if !self.library.show_choose_modal
                    && self.library.focus == LibraryFocus::Tracks =>
                {
                    self.library.selected_track = self.library.selected_track.saturating_sub(10);
                }
                4 => {
                    self.flow_lyrics.selected_flow =
                        self.flow_lyrics.selected_flow.saturating_sub(10);
                }
                _ => {}
            },
            KeyCode::Left => self.navigate_left(),
            KeyCode::Right => self.navigate_right(),
            KeyCode::Enter => self.press_enter(),
            KeyCode::Esc => self.press_escape(),
            _ => {}
        }
        Ok(())
    }

    fn handle_events(&mut self) -> Result<()> {
        use crossterm::event::{self, Event, KeyEventKind};
        while let Ok(true) = event::poll(Duration::from_nanos(0)) {
            if let Ok(Event::Key(k)) = event::read()
                && k.kind == KeyEventKind::Press
            {
                self.handle_key_event(k)?;
            }
        }
        Ok(())
    }

    pub fn toggle_play_pause(&mut self) {
        let new_paused = !self.now_playing.paused;
        self.now_playing.paused = new_paused;
        self.search.player.paused = new_paused;
        self.library.player.paused = new_paused;
        self.flow_lyrics.paused = new_paused;
        self.paused_flag.store(new_paused, Ordering::SeqCst);
        if self.mpris_attached
            && let Some(ref mpris) = self.mpris
        {
            let _ = mpris.set_playback(!new_paused, Duration::from_secs(self.elapsed_secs()));
        }
    }

    pub fn toggle_spectrum(&mut self) {
        self.config.show_spectrum = !self.config.show_spectrum;
        self.settings.show_spectrum = self.config.show_spectrum;
        self.save_config();
    }

    pub fn toggle_lyrics(&mut self) {
        self.config.show_lyrics = !self.config.show_lyrics;
        self.now_playing.show_lyrics = self.config.show_lyrics;
        self.flow_lyrics.show_lyrics = self.config.show_lyrics;
        self.save_config();
    }

    pub fn toggle_db_scale(&mut self) {
        self.config.db_scale = !self.config.db_scale;
        self.settings.db_scale = self.config.db_scale;
        self.cavacore.set_db_scale(self.config.db_scale);
        self.save_config();
    }

    /// Высота панели спектра: AUTO даёт 4–6 строк по высоте окна, ручная высота
    /// из Settings ограничивается свободной высотой (минус строка плеера).
    fn spectrum_rows_for(inner_height: u16, show: bool, want: Option<u16>) -> u16 {
        if !show {
            return 0;
        }
        let player_rows = if inner_height >= 5 { 1u16 } else { 0u16 };
        let auto = if inner_height >= 22 {
            6u16
        } else if inner_height >= 12 {
            4u16
        } else {
            0u16
        };
        match want {
            None => auto,
            Some(n) if inner_height >= 12 => n.min(inner_height.saturating_sub(player_rows)),
            Some(_) => 0,
        }
    }

    /// Сохраняет конфигурацию, только если она была загружена с диска.
    fn save_config(&mut self) {
        if self.persist_config {
            let _ = self.config.save();
        }
    }

    /// Переключает шкалу высот спектра и применяет её к `Cavacore` сразу.
    pub fn cycle_spectrum_scale(&mut self, forward: bool) {
        let next = self.settings.cycle_spectrum_scale(forward);
        self.config.spectrum_scale = next.as_str().to_string();
        self.cavacore.set_scale_mode(next);
        self.save_config();
    }

    /// Переключает базу фильтра соседних полос и применяет её к `Cavacore` сразу.
    pub fn cycle_spectrum_spread(&mut self, forward: bool) {
        let next = self.settings.cycle_spectrum_spread(forward);
        self.config.spectrum_spread = next;
        self.cavacore.set_spread_base(next);
        self.save_config();
    }

    /// Ширина dB-окна шкалы `Absolute` (контраст пиков к фону): применяется к
    /// `Cavacore` сразу и сохраняется в `config.toml`. На другие шкалы не влияет.
    pub fn cycle_spectrum_abs_window(&mut self, forward: bool) {
        let next = self.settings.cycle_spectrum_abs_window(forward);
        self.config.spectrum_abs_db_window = Some(next);
        self.cavacore.set_abs_window(next);
        self.save_config();
    }

    /// Пресет отклика полос шкалы `Absolute`: дефолт cava или быстрый. Применяется
    /// к `Cavacore` сразу и сохраняется в `config.toml`. На другие шкалы не влияет.
    pub fn cycle_spectrum_response(&mut self, forward: bool) {
        let next = self.settings.cycle_spectrum_response(forward);
        self.config.spectrum_fast_response = Some(next == SpectrumResponse::Snappy);
        self.cavacore.set_response(next);
        self.save_config();
    }

    /// Переключает высоту панели спектра (AUTO -> 4 -> 6 -> ... -> 12).
    pub fn cycle_spectrum_rows(&mut self, forward: bool) {
        let next = self.settings.cycle_spectrum_rows(forward);
        self.config.spectrum_rows = next;
        self.save_config();
    }

    pub fn toggle_sidebar(&mut self) {
        self.config.sidebar_collapsed = !self.config.sidebar_collapsed;
        self.save_config();
    }

    pub fn seek(&mut self, forward: bool) {
        let step_secs = 5i64;
        let cur_secs = self.elapsed_secs() as i64;
        let max_secs = self.current_duration_secs as i64;
        let target_secs = if forward {
            (cur_secs + step_secs).clamp(0, max_secs) as u64
        } else {
            (cur_secs - step_secs).clamp(0, max_secs) as u64
        };

        let sr = u64::from(self.current_sample_rate.max(1));
        self.played_frames
            .store(target_secs.saturating_mul(sr), Ordering::SeqCst);

        if let Some(ref tx) = self.decoder_tx {
            let _ = tx.send(DecoderCommand::Seek(target_secs));
        }

        let total = self.current_duration_secs.max(1) as f32;
        let next_prog = (target_secs as f32 / total).clamp(0.0, 1.0);
        self.now_playing.progress = next_prog;
        self.search.player.progress = next_prog;
        self.library.player.progress = next_prog;
        let pos_ms = target_secs * 1000;
        self.now_playing.position_ms = pos_ms;
        self.flow_lyrics.position_ms = pos_ms;
        if self.mpris_attached
            && let Some(ref mpris) = self.mpris
        {
            let _ = mpris.set_playback(!self.now_playing.paused, Duration::from_secs(target_secs));
        }
    }

    fn adjust_setting(&mut self, forward: bool) {
        match self.settings.selected_row {
            0 => {
                let next_q = self.settings.cycle_quality(forward);
                self.config.preferred_quality = next_q;
                self.save_config();
            }
            1 => {
                self.settings.editing_arl = true;
            }
            2 => {
                self.toggle_spectrum();
            }
            3 => {
                self.toggle_db_scale();
            }
            4 => {
                self.cycle_spectrum_scale(forward);
            }
            5 => {
                self.cycle_spectrum_spread(forward);
            }
            6 => {
                self.cycle_spectrum_rows(forward);
            }
            7 => {
                self.cycle_spectrum_abs_window(forward);
            }
            8 => {
                self.cycle_spectrum_response(forward);
            }
            9 => {
                let next_lang = self.settings.cycle_language();
                self.apply_language(next_lang);
            }
            _ => {}
        }
    }

    fn navigate_up(&mut self) {
        match self.active_tab {
            2 => {
                if self.search.selected > 0 {
                    self.search.selected -= 1;
                }
            }
            3 => {
                if self.library.show_choose_modal {
                    if self.library.modal_selected > 0 {
                        self.library.modal_selected -= 1;
                    }
                } else {
                    match self.library.focus {
                        LibraryFocus::Playlists => {
                            if self.library.selected_playlist > 0 {
                                self.library.selected_playlist -= 1;
                                self.library.selected_track = 0;
                                if let Some(pl_id) = self
                                    .library
                                    .playlists
                                    .get(self.library.selected_playlist)
                                    .map(|p| p.id.clone())
                                {
                                    self.spawn_load_playlist_tracks(pl_id);
                                }
                            }
                        }
                        LibraryFocus::Tracks => {
                            if self.library.selected_track > 0 {
                                self.library.selected_track -= 1;
                            }
                        }
                    }
                }
            }
            4 if self.flow_lyrics.selected_flow > 0 => self.flow_lyrics.selected_flow -= 1,
            5 if self.settings.selected_row > 0 => self.settings.selected_row -= 1,
            _ => {}
        }
    }

    fn navigate_down(&mut self) {
        match self.active_tab {
            2 => {
                if !self.search.rows.is_empty()
                    && self.search.selected + 1 < self.search.rows.len()
                {
                    self.search.selected += 1;
                }
                if self.search.selected + 5 >= self.search.rows.len() {
                    self.spawn_load_more_search();
                }
            }
            3 => {
                if self.library.show_choose_modal {
                    if self.library.modal_selected + 1 < self.library.playlists.len() {
                        self.library.modal_selected += 1;
                    }
                } else {
                    match self.library.focus {
                        LibraryFocus::Playlists => {
                            if self.library.selected_playlist + 1 < self.library.playlists.len() {
                                self.library.selected_playlist += 1;
                                self.library.selected_track = 0;
                                if let Some(pl_id) = self
                                    .library
                                    .playlists
                                    .get(self.library.selected_playlist)
                                    .map(|p| p.id.clone())
                                {
                                    self.spawn_load_playlist_tracks(pl_id);
                                }
                            }
                        }
                        LibraryFocus::Tracks => {
                            if let Some(entry) =
                                self.library.playlists.get(self.library.selected_playlist)
                                && self.library.selected_track + 1 < entry.tracks.len()
                            {
                                self.library.selected_track += 1;
                            }
                        }
                    }
                }
            }
            4 if !self.flow_lyrics.flow.is_empty() => {
                if self.flow_lyrics.selected_flow + 1 < self.flow_lyrics.flow.len() {
                    self.flow_lyrics.selected_flow += 1;
                }
                if self.flow_lyrics.selected_flow + 3 >= self.flow_lyrics.flow.len() {
                    self.spawn_fetch_more_flow();
                }
            }
            5 if self.settings.selected_row + 1 < Settings::TOTAL_ROWS => {
                self.settings.selected_row += 1;
            }
            _ => {}
        }
    }

    fn navigate_left(&mut self) {
        if self.active_tab == 3 && !self.library.show_choose_modal {
            self.library.toggle_focus();
        } else if self.active_tab == 5 && self.settings.selected_row != 1 {
            self.adjust_setting(false);
        } else {
            self.seek(false);
        }
    }

    fn navigate_right(&mut self) {
        if self.active_tab == 3 && !self.library.show_choose_modal {
            self.library.toggle_focus();
        } else if self.active_tab == 5 && self.settings.selected_row != 1 {
            self.adjust_setting(true);
        } else {
            self.seek(true);
        }
    }

    fn press_enter(&mut self) {
        match self.active_tab {
            1 => {
                self.playing_from_flow = true;
                if let Some(track) = self.queue.set_queue(self.flow_tracks.clone(), 0) {
                    self.start_track_playback(track);
                } else {
                    let demo = TrackData {
                        track_id: "3135556".into(),
                        title: "Harder, Better, Faster, Stronger".into(),
                        artist: "Daft Punk".into(),
                        album: "Discovery".into(),
                        duration: "3:44".into(),
                        ..Default::default()
                    };
                    self.queue.set_queue(vec![demo.clone()], 0);
                    self.start_track_playback(demo);
                }
            }
            2 => {
                self.playing_from_flow = false;
                self.flow_generation += 1;
                if self.search.rows.is_empty() && self.search.query.trim().is_empty() {
                    self.set_search_input_focus(true);
                } else if !self.search.rows.is_empty()
                    && let Some(track) = self
                        .queue
                        .set_queue(self.search_tracks.clone(), self.search.selected)
                {
                    self.start_track_playback(track);
                } else if !self.search.query.trim().is_empty() {
                    self.trigger_search();
                }
            }
            3 => {
                self.playing_from_flow = false;
                self.flow_generation += 1;
                if self.library.show_choose_modal {
                    let src_pl = self.library.selected_playlist;
                    let src_tr = self.library.selected_track;
                    let dst_pl = self.library.modal_selected;
                    let track_opt = self.library_tracks.get(src_tr).cloned().or_else(|| {
                        self.library
                            .playlists
                            .get(src_pl)
                            .and_then(|p| p.tracks.get(src_tr))
                            .map(|row| TrackData {
                                track_id: if !row.track_id.is_empty() && row.track_id != "0" {
                                    row.track_id.clone()
                                } else {
                                    self.find_cached_track_id(&row.track, &row.artist)
                                        .unwrap_or_else(|| "0".into())
                                },
                                title: row.track.clone(),
                                artist: row.artist.clone(),
                                album: row.album.clone(),
                                duration: row.time.clone(),
                                ..Default::default()
                            })
                    });
                    let target_info = self
                        .library
                        .playlists
                        .get(dst_pl)
                        .map(|p| (p.id.clone(), p.title.clone()));
                    self.library.show_choose_modal = false;
                    if let (Some(track), Some((pl_id, pl_title))) = (track_opt, target_info) {
                        self.spawn_add_to_playlist(pl_id, pl_title, track);
                    }
                } else if self.library.focus == LibraryFocus::Playlists {
                    if let Some(pl_id) = self
                        .library
                        .playlists
                        .get(self.library.selected_playlist)
                        .map(|p| p.id.clone())
                    {
                        self.spawn_load_playlist_tracks(pl_id);
                    }
                    self.library.focus = LibraryFocus::Tracks;
                } else if let Some(track) = self
                    .queue
                    .set_queue(self.library_tracks.clone(), self.library.selected_track)
                {
                    self.start_track_playback(track);
                } else if let Some(row) = self
                    .library
                    .playlists
                    .get(self.library.selected_playlist)
                    .and_then(|p| p.tracks.get(self.library.selected_track))
                {
                    let real_tid = if !row.track_id.is_empty() && row.track_id != "0" {
                        row.track_id.clone()
                    } else {
                        self.find_cached_track_id(&row.track, &row.artist)
                            .unwrap_or_else(|| "0".into())
                    };
                    let track = TrackData {
                        track_id: real_tid,
                        title: row.track.clone(),
                        artist: row.artist.clone(),
                        album: row.album.clone(),
                        duration: row.time.clone(),
                        ..Default::default()
                    };
                    self.queue.set_queue(vec![track.clone()], 0);
                    self.start_track_playback(track);
                }
            }
            4 => {
                self.playing_from_flow = true;
                if let Some(track) = self
                    .queue
                    .set_queue(self.flow_tracks.clone(), self.flow_lyrics.selected_flow)
                {
                    self.start_track_playback(track);
                } else if let Some(row) = self.flow_lyrics.flow.get(self.flow_lyrics.selected_flow)
                {
                    let track = TrackData {
                        track_id: "0".into(),
                        title: row.title.clone(),
                        artist: row.artist.clone(),
                        album: "Deezer Flow".into(),
                        duration: "3:30".into(),
                        ..Default::default()
                    };
                    self.queue.set_queue(vec![track.clone()], 0);
                    self.start_track_playback(track);
                }
            }
            5 => {
                self.adjust_setting(true);
            }
            _ => {}
        }
    }

    fn press_escape(&mut self) {
        if self.show_track_menu {
            self.show_track_menu = false;
        } else if self.show_playlist_picker {
            self.show_playlist_picker = false;
            self.show_track_menu = true;
        } else if self.show_flow_mode_modal {
            self.show_flow_mode_modal = false;
        } else if self.show_arl_modal {
            self.show_arl_modal = false;
        } else if self.show_track_info_modal {
            self.show_track_info_modal = false;
        } else if self.show_help_modal {
            self.show_help_modal = false;
        } else if self.search_input_focused {
            self.set_search_input_focus(false);
        } else if self.library.show_choose_modal {
            self.library.show_choose_modal = false;
        } else {
            self.active_tab = 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::cavacore::SpectrumScale;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;

    fn render_ui(app: &App, width: u16, height: u16) -> Terminal<TestBackend> {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                let area = frame.area();
                app.render(frame.buffer_mut(), area);
            })
            .unwrap();
        terminal
    }

    fn at(terminal: &Terminal<TestBackend>, x: u16, y: u16) -> char {
        terminal
            .backend()
            .buffer()
            .cell((x, y))
            .expect("buffer cell out of bounds")
            .symbol()
            .chars()
            .next()
            .unwrap_or(' ')
    }

    fn row_has(terminal: &Terminal<TestBackend>, y: u16, needle: &str) -> bool {
        let width = terminal.size().unwrap().width;
        let row: String = (0..width).map(|x| at(terminal, x, y)).collect();
        row.contains(needle)
    }

    fn screen_has(terminal: &Terminal<TestBackend>, needle: &str) -> bool {
        let size = terminal.size().unwrap();
        (0..size.height).any(|y| row_has(terminal, y, needle))
    }

    #[test]
    fn spectrum_panel_height_follows_auto_and_manual_setting() {
        // AUTO: 6 строк на высоком окне, 4 на среднем, 0 на низком.
        assert_eq!(App::spectrum_rows_for(28, true, None), 6);
        assert_eq!(App::spectrum_rows_for(21, true, None), 4);
        assert_eq!(App::spectrum_rows_for(11, true, None), 0);
        assert_eq!(App::spectrum_rows_for(28, false, Some(10)), 0);
        // Ручная высота.
        assert_eq!(App::spectrum_rows_for(28, true, Some(12)), 12);
        assert_eq!(App::spectrum_rows_for(13, true, Some(12)), 12);
        // Ограничение свободной высотой: строка плеера всегда сохраняется.
        assert_eq!(App::spectrum_rows_for(28, true, Some(30)), 27);
        assert_eq!(App::spectrum_rows_for(12, true, Some(12)), 11);
        // На низком окне ручная высота не рисуется вовсе.
        assert_eq!(App::spectrum_rows_for(11, true, Some(6)), 0);
    }

    #[test]
    fn settings_spectrum_rows_are_applied_to_layout() {
        let mut app = App::new();
        app.config.spectrum_rows = Some(12);
        let terminal = render_ui(&app, 120, 30);
        // inner.height = 28 -> панель занимает строки 17..28, верхние столбики видны на 20.
        assert!(row_has(&terminal, 20, "\u{2588}"));
        app.config.spectrum_rows = Some(4);
        let small = render_ui(&app, 120, 30);
        assert!(!row_has(&small, 20, "\u{2588}"));
    }

    #[test]
    fn loaded_config_is_persisted_and_default_config_is_not() {
        assert!(
            App::with_loaded_config(AppConfig::default()).persist_config,
            "боевой путь из main.rs обязан сохранять config.toml"
        );
        assert!(
            !App::with_config(AppConfig::default()).persist_config,
            "тесты и демо-режим не должны писать реальный config.toml"
        );
        assert!(!App::new().persist_config);
    }

    #[test]
    fn settings_spectrum_scale_cycles_into_config_and_cavacore() {
        let mut app = App::new();
        app.active_tab = 5;
        app.settings.selected_row = 4;

        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert_eq!(
            app.config.effective_spectrum_scale(),
            SpectrumScale::TrackPeak
        );
        assert_eq!(app.cavacore.scale_mode(), SpectrumScale::TrackPeak);

        app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)).unwrap();
        assert_eq!(
            app.config.effective_spectrum_scale(),
            SpectrumScale::FramePeak
        );
        assert_eq!(app.cavacore.scale_mode(), SpectrumScale::FramePeak);

        app.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
        assert_eq!(
            app.config.effective_spectrum_scale(),
            SpectrumScale::TrackPeak
        );

        app.settings.selected_row = 5;
        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert!(
            (app.config.effective_spectrum_spread() - 3.0).abs() < 1e-3,
            "строка Neighbor Spread: OFF -> мягкая база 3.0"
        );
        assert!(
            (app.cavacore.spread_base() - 3.0).abs() < 1e-3,
            "база фильтра применяется к Cavacore сразу"
        );
        app.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.effective_spectrum_spread(), 0.0);
        assert_eq!(app.cavacore.spread_base(), 0.0, "OFF выключает фильтр");

        app.settings.selected_row = 6;
        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.effective_spectrum_rows(), Some(4));
        app.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.effective_spectrum_rows(), None);

        app.settings.selected_row = 7;
        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.effective_spectrum_abs_db_window(), 50.0);
        assert!(
            (app.cavacore.abs_window() - 50.0).abs() < 1e-3,
            "окно контраста применяется к Cavacore сразу"
        );
        app.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.effective_spectrum_abs_db_window(), 40.0);

        app.settings.selected_row = 8;
        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert!(app.config.effective_spectrum_fast_response());
        assert_eq!(app.cavacore.response(), SpectrumResponse::Snappy);
        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert!(!app.config.effective_spectrum_fast_response());
        assert_eq!(app.cavacore.response(), SpectrumResponse::Cava);

        app.settings.selected_row = 9;
        app.handle_key_event(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.language, Language::Ru);
        assert_eq!(app.settings.language, Language::Ru);
        app.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE)).unwrap();
        assert_eq!(app.config.language, Language::En);
    }

    #[test]
    fn renders_top_and_bottom_bars_with_1_to_5_tabs() {
        let app = App::new();
        let terminal = render_ui(&app, 120, 24);
        assert!(row_has(&terminal, 0, "DEEZER-TUI"));
        assert!(row_has(&terminal, 0, "[1]Now Playing"));
        assert!(row_has(&terminal, 0, "[2]Search"));
        assert!(row_has(&terminal, 0, "[3]Library"));
        assert!(row_has(&terminal, 0, "[4]Flow"));
        assert!(row_has(&terminal, 0, "[5]Settings"));
        assert!(row_has(&terminal, 23, "q quit"));
    }

    #[test]
    fn renders_each_tab_screen_with_global_player_and_sidebar() {
        let expectations: [(u8, &str); 5] = [
            (1, "FLAC | 1411 kbps"),
            (2, "ARTISTS"),
            (3, "LIBRARY"),
            (4, "FLOW"),
            (5, "SETTINGS & AUDIO CONFIGURATION"),
        ];
        for (tab, needle) in expectations {
            let mut app = App::new();
            app.active_tab = tab;
            let terminal = render_ui(&app, 120, 40);
            assert!(row_has(&terminal, 0, "DEEZER-TUI"));
            assert!(screen_has(&terminal, needle));
            assert!(screen_has(&terminal, "NAVIGATION [S]"));
            assert!(screen_has(&terminal, "00:00 [←]"));
            assert!(screen_has(&terminal, "[⏮ p]"));
            assert!(screen_has(&terminal, "Vol [-/+]:"));
        }
    }

    #[test]
    fn toggle_lyrics_works_on_y_hotkey() {
        let mut app = App::new();
        assert!(app.config.show_lyrics);
        app.handle_key_event(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE))
            .unwrap();
        assert!(!app.config.show_lyrics);
        assert!(!app.now_playing.show_lyrics);
        assert!(!app.flow_lyrics.show_lyrics);
    }

    #[test]
    fn library_sorting_hotkeys_o_and_r_work() {
        let mut app = App::new();
        app.active_tab = 3;
        assert_eq!(app.library.sort_by, LibrarySortBy::Default);
        app.handle_key_event(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.library.sort_by, LibrarySortBy::Title);
        app.handle_key_event(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
            .unwrap();
        assert!(!app.library.sort_asc);
    }

    #[test]
    fn settings_tab_opens_on_comma_and_updates_config() {
        let mut app = App::new();
        app.handle_key_event(KeyEvent::new(KeyCode::Char(','), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.active_tab, 5);
        assert_eq!(app.config.preferred_quality, "FLAC");

        app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.config.preferred_quality, "MP3_320");
    }

    #[test]
    fn track_info_modal_opens_on_i_and_renders_stream_details() {
        let mut app = App::new();
        app.current_track = Some(TrackData {
            track_id: "3135556".into(),
            title: "Harder, Better, Faster, Stronger".into(),
            artist: "Daft Punk".into(),
            album: "Discovery".into(),
            ..Default::default()
        });
        app.current_tech_info = Some(StreamTechInfo {
            codec_name: "FLAC".into(),
            sample_rate: 44_100,
            bits_per_sample: 16,
            total_frames: 44_100 * 224,
            duration_secs: 224,
            bitrate_kbps: 1411,
            file_size_bytes: 26_214_400,
        });

        app.handle_key_event(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.show_track_info_modal);

        let terminal = render_ui(&app, 120, 36);
        assert!(screen_has(&terminal, "TRACK & STREAM INFO"));
        assert!(screen_has(&terminal, "3135556"));
        assert!(screen_has(&terminal, "25.00 MB"));

        app.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert!(!app.show_track_info_modal);
    }

    #[test]
    fn search_modal_input_focus_and_global_hotkeys() {
        let mut app = App::new();
        app.active_tab = 2;
        assert!(!app.search_input_focused);

        let was_paused = app.now_playing.paused;
        app.handle_key_event(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE))
            .unwrap();
        assert_ne!(app.now_playing.paused, was_paused);
        assert!(app.search.query.is_empty());

        app.handle_key_event(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.search_input_focused);

        for ch in ['d', 'a', 'f', 't', ' ', '1'] {
            app.handle_key_event(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE))
                .unwrap();
        }
        assert_eq!(app.search.query, "daft 1");
        assert_eq!(app.active_tab, 2);

        app.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert!(!app.search_input_focused);
        app.handle_key_event(KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.active_tab, 3);
    }

    #[test]
    fn library_two_panel_focus_and_navigation() {
        let mut app = App::new();
        app.active_tab = 3;
        assert_eq!(app.library.focus, LibraryFocus::Tracks);

        assert_eq!(app.library.selected_playlist, 0);
        assert_eq!(app.library.selected_track, 0);
        app.navigate_down();
        assert_eq!(app.library.selected_track, 1);
        app.navigate_down();
        assert_eq!(
            app.library.selected_playlist, 0,
            "плейлист не должен переключаться при прокрутке таблицы треков"
        );

        app.navigate_left();
        assert_eq!(app.library.focus, LibraryFocus::Playlists);
        app.navigate_down();
        assert_eq!(app.library.selected_playlist, 1);
        assert_eq!(app.library.selected_track, 0);
    }

    #[test]
    fn sidebar_and_spectrum_toggles_work() {
        let mut app = App::new();
        assert!(!app.config.sidebar_collapsed);
        app.toggle_sidebar();
        assert!(app.config.sidebar_collapsed);
        let terminal = render_ui(&app, 120, 40);
        assert!(!screen_has(&terminal, "NAVIGATION [S]"));

        assert!(app.config.show_spectrum);
        app.toggle_spectrum();
        assert!(!app.config.show_spectrum);
    }

    #[test]
    fn playback_queue_advances_and_rewinds() {
        let mut q = PlaybackQueue::default();
        let tracks = vec![
            TrackData {
                track_id: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
            TrackData {
                track_id: "2".into(),
                title: "Two".into(),
                ..Default::default()
            },
        ];
        let first = q.set_queue(tracks, 0).unwrap();
        assert_eq!(first.title, "One");
        let second = q.next_track().unwrap();
        assert_eq!(second.title, "Two");
        assert!(q.next_track().is_none());
        let prev = q.prev_track().unwrap();
        assert_eq!(prev.title, "One");
    }

    #[test]
    fn seek_updates_played_frames_and_progress() {
        let mut app = App::new();
        app.current_sample_rate = 44_100;
        app.current_duration_secs = 100;
        app.seek(true);
        assert_eq!(app.elapsed_secs(), 5);
        assert!((app.now_playing.progress - 0.05).abs() < 1e-4);
    }

    #[test]
    fn modal_navigation_is_independent_of_library_table() {
        let mut app = App::new();
        app.active_tab = 3;
        app.library.selected_track = 0;
        app.library.show_choose_modal = true;
        app.library.modal_selected = 0;

        app.navigate_down();
        assert_eq!(app.library.modal_selected, 1);
        assert_eq!(
            app.library.selected_track, 0,
            "фоновая таблица треков не должна двигаться при открытом модальном окне!"
        );
    }

    #[test]
    fn track_context_menu_opens_navigates_and_toggles_favorite() {
        let mut app = App::new();
        app.active_tab = 1;
        let track = TrackData {
            track_id: "42".into(),
            title: "Test Track".into(),
            artist: "Test Artist".into(),
            ..Default::default()
        };
        app.current_track = Some(track.clone());
        app.library.playlists = vec![PlaylistEntry {
            id: "fav".into(),
            title: "Favorites".into(),
            num_tracks: 0,
            tracks: Vec::new(),
        }];

        // Открытие меню по 'm'
        app.handle_key_event(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.show_track_menu);
        assert_eq!(app.track_menu_selected, 0);

        // Навигация вниз/вверх
        app.handle_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.track_menu_selected, 1);
        app.handle_key_event(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.track_menu_selected, 0);

        // Без ARL Enter предупреждает, не делая ложного добавления
        assert!(!app.is_track_favorite("42"));
        app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();
        assert!(!app.show_track_menu);
        assert!(!app.is_track_favorite("42"));
        assert!(app.toast_message.is_some());

        // Ошибка API не добавляет трек и показывает ошибку
        app.bg_tx
            .send(BgEvent::FavoriteToggleResult {
                track: track.clone(),
                make_favorite: true,
                result: Err("API error".into()),
            })
            .unwrap();
        app.poll_bg_events();
        assert!(!app.is_track_favorite("42"));

        // Успешный ответ API обновляет favorite_ids, favorite_tracks и кэш "fav"
        app.bg_tx
            .send(BgEvent::FavoriteToggleResult {
                track,
                make_favorite: true,
                result: Ok(()),
            })
            .unwrap();
        app.poll_bg_events();
        assert!(app.is_track_favorite("42"));
        assert_eq!(app.library.playlists[0].num_tracks, 1);
        assert_eq!(app.playlist_tracks_cache["fav"].len(), 1);

        // Повторное открытие и закрытие по Esc
        app.handle_key_event(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.show_track_menu);
        app.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        assert!(!app.show_track_menu);
    }

    #[test]
    fn playlist_picker_modal_and_add_to_playlist() {
        let mut app = App::new();
        app.active_tab = 1;
        let track = TrackData {
            track_id: "99".into(),
            title: "Song 99".into(),
            artist: "Artist 99".into(),
            album: "Album 99".into(),
            ..Default::default()
        };
        app.current_track = Some(track.clone());
        app.library.playlists = vec![PlaylistEntry {
            id: "pl_1".into(),
            title: "Road Trip".into(),
            num_tracks: 0,
            tracks: Vec::new(),
        }];

        // Открываем меню трека
        app.handle_key_event(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE))
            .unwrap();
        // Переходим на пункт 1: "Add to playlist..."
        app.handle_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            .unwrap();
        app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();

        assert!(!app.show_track_menu);
        assert!(app.show_playlist_picker);
        assert_eq!(app.playlist_picker_selected, 0);

        // Выбираем плейлист
        app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();
        assert!(!app.show_playlist_picker);

        // Эмулируем успешный ответ сервера — обновляются и UI, и playlist_tracks_cache
        app.bg_tx
            .send(BgEvent::PlaylistAddResult {
                playlist_id: "pl_1".into(),
                playlist_title: "Road Trip".into(),
                track,
                result: Ok(()),
            })
            .unwrap();
        app.poll_bg_events();
        assert_eq!(app.library.playlists[0].num_tracks, 1);
        assert_eq!(app.library.playlists[0].tracks[0].track, "Song 99");
        assert_eq!(app.playlist_tracks_cache["pl_1"].len(), 1);

        // Сортировка не должна затереть добавленный трек
        app.library.cycle_sort_by();
        app.resort_active_library_playlist();
        assert_eq!(app.library.playlists[0].tracks.len(), 1);
    }

    #[test]
    fn flow_mode_modal_selects_mood_and_genre() {
        let mut app = App::new();
        app.active_tab = 4; // Flow view

        // Нажатие 'f' открывает выбор режимов Flow
        app.handle_key_event(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.show_flow_mode_modal);
        assert_eq!(app.flow_mode_selected, 0);

        // Листаем до Настроения: Chill (индекс 1)
        app.handle_key_event(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.flow_mode_selected, 1);

        // Выбираем по Enter
        app.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .unwrap();
        assert!(!app.show_flow_mode_modal);
        assert!(app.flow_lyrics.flow_mode_label.contains("Chill"));
        assert_eq!(app.current_flow_mode_idx, 1);
    }

    #[test]
    fn flow_mode_labels_have_no_cyrillic() {
        assert!(
            FLOW_MODES
                .iter()
                .all(|(label, ..)| !label.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))),
            "all user-facing flow labels must be English"
        );
    }

    #[test]
    fn flow_mode_switch_resets_pagination_and_generation() {
        let mut app = App::new();
        app.active_tab = 4;
        let gen_before = app.flow_generation;
        app.flow_page = 150;
        app.flow_mood_playlist = Some(1_925_105_902);
        app.flow_mood_exclude = Some(1);
        app.loading_more_flow = true;
        app.flow_mode_selected = 1; // Mood: Chill

        app.execute_select_flow_mode();

        assert_eq!(app.flow_generation, gen_before + 1);
        assert_eq!(app.flow_page, 0);
        assert!(app.flow_mood_playlist.is_none());
        assert!(app.flow_mood_exclude.is_none());
        assert!(!app.loading_more_flow);
        assert_eq!(app.current_flow_mode_idx, 1);
    }

    #[test]
    fn stale_flow_page_is_dropped_and_drained_source_rotates() {
        let mut app = App::new();
        app.flow_generation = 2;
        let page = |id: &str, playlist: Option<u64>, has_more: bool| FlowPage {
            tracks: vec![TrackData {
                track_id: id.into(),
                ..Default::default()
            }],
            playlist_id: playlist,
            has_more,
        };

        // A page from an older flow mode (generation 1) must not leak into generation 2.
        assert!(!app.accept_flow_page(1, page("777", None, true)));
        assert!(app.flow_tracks.is_empty());

        // Fresh page merges and advances the cursor.
        assert!(app.accept_flow_page(2, page("777", Some(10), true)));
        assert_eq!(app.flow_tracks.len(), 1);
        assert_eq!(app.flow_page, 1);
        assert_eq!(app.flow_mood_playlist, Some(10));

        // Duplicate page adds nothing (dedup still holds).
        assert!(app.accept_flow_page(2, page("777", Some(10), true)));
        assert_eq!(app.flow_tracks.len(), 1);

        // Drained playlist: cursor rewinds, id becomes the skip target.
        assert!(app.accept_flow_page(2, page("778", Some(10), false)));
        assert_eq!(app.flow_page, 0);
        assert_eq!(app.flow_mood_exclude, Some(10));
        assert_eq!(app.flow_mood_playlist, None);
    }

    #[test]
    fn cavacore_exact_octave_frequencies_15_and_30() {
        use crate::dsp::cavacore::bar_boundaries;

        let b15 = bar_boundaries(15);
        assert_eq!(b15.len(), 16);
        assert!((b15[0] - 20.0).abs() < 1e-3);
        assert!((b15[15] - 20_000.0).abs() < 1e-2);

        // Проверяем соответствие 15 стандартным полосам эквалайзера 2/3 октавы
        // 1: 20-31.7 Гц (~25 Гц центр)
        assert!((b15[1] - 31.7).abs() < 0.5);
        // 2: 31.7-50.2 Гц (~40 Гц центр)
        assert!((b15[2] - 50.2).abs() < 0.5);
        // 3: 50.2-79.6 Гц (~63 Гц центр)
        assert!((b15[3] - 79.6).abs() < 0.5);
        // 4: 79.6-126.2 Гц (~100 Гц центр)
        assert!((b15[4] - 126.2).abs() < 0.5);
        // 9: 796-1262 Гц (~1 кГц центр)
        assert!((b15[9] - 1261.9).abs() < 2.0);
        // 15: 12619-20000 Гц (~16 кГц центр)
        assert!((b15[14] - 12619.1).abs() < 10.0);

        let b30 = bar_boundaries(30);
        assert_eq!(b30.len(), 31);
        assert!((b30[0] - 20.0).abs() < 1e-3);
        assert!((b30[30] - 20_000.0).abs() < 1e-2);
        // Шаг 1/3 октавы (половина шага 2/3)
        assert!((b30[2] - b15[1]).abs() < 1e-3);
        assert!((b30[4] - b15[2]).abs() < 1e-3);
    }

    #[test]
    fn renders_on_narrow_terminal() {
        let app = App::new();
        let terminal = render_ui(&app, 30, 8);
        assert!(row_has(&terminal, 0, "DEEZER"));
        assert!(row_has(&terminal, 7, "q quit"));
    }

    #[test]
    fn search_local_tracks_finds_artist_and_title_with_hyphen() {
        let mut app = App::new();
        let favorite_track = TrackData {
            track_id: "3862908051".into(),
            title: "Перекуп".into(),
            artist: "BRUTALLIZM".into(),
            album: "НА ТАРАН!".into(),
            ..Default::default()
        };
        app.favorite_tracks.push(favorite_track.clone());
        app.library_tracks.push(favorite_track.clone());
        app.sync_favorites_views();

        // 1. Прямой вызов search_local_tracks с дефисом
        let matches = app.search_local_tracks("Перекуп - BRUTALLIZM");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].track_id, "3862908051");
        assert_eq!(matches[0].title, "Перекуп");
        assert_eq!(matches[0].artist, "BRUTALLIZM");

        // 2. Обратный порядок "BRUTALLIZM - Перекуп"
        let matches_rev = app.search_local_tracks("BRUTALLIZM - Перекуп");
        assert_eq!(matches_rev.len(), 1);
        assert_eq!(matches_rev[0].track_id, "3862908051");

        // 3. trigger_search немедленно заполняет search_tracks и search.rows
        app.search.query = "Перекуп - BRUTALLIZM".into();
        app.trigger_search();
        assert_eq!(app.search_tracks.len(), 1);
        assert_eq!(app.search.rows.len(), 1);
        assert_eq!(app.search.rows[0].track_id, "3862908051");
        assert_eq!(app.search.rows[0].track, "Перекуп");
        assert!(app.search.rows[0].favorite);
    }

    #[test]
    fn search_pagination_and_more_loading() {
        let mut app = App::new();
        app.active_tab = 2; // Search tab

        // Создаем 10 треков в поиске
        for i in 0..10 {
            let t = TrackData {
                track_id: format!("id_{i}"),
                title: format!("Track {i}"),
                artist: "Artist".into(),
                album: "Album".into(),
                ..Default::default()
            };
            app.search_tracks.push(t);
            app.search.rows.push(SearchRow {
                track_id: format!("id_{i}"),
                artist: "Artist".into(),
                album: "Album".into(),
                track: format!("Track {i}"),
                time: "3:00".into(),
                added: "2026-11-16".into(),
                favorite: false,
            });
        }
        app.search_page_index = 10;
        assert_eq!(app.search.selected, 0);

        // Листаем вниз до 6-го элемента (selected = 5) -> selected + 5 >= 10
        for _ in 0..5 {
            app.navigate_down();
        }
        assert_eq!(app.search.selected, 5);

        // Эмулируем приход следующей страницы
        let more = vec![TrackData {
            track_id: "id_10".into(),
            title: "Track 10".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            ..Default::default()
        }];
        app.bg_tx.send(BgEvent::SearchMoreLoaded(more)).unwrap();
        app.poll_bg_events();
        assert_eq!(app.search_tracks.len(), 11);
        assert_eq!(app.search.rows.len(), 11);
        assert_eq!(app.search.rows[10].track_id, "id_10");
        assert_eq!(app.search_page_index, 11);
    }

    #[test]
    fn favorites_stay_accurate_across_playlist_switches() {
        let mut app = App::new();
        let fav = TrackData {
            track_id: "fav_1".into(),
            title: "Fav Song".into(),
            ..Default::default()
        };
        let other = TrackData {
            track_id: "pl_9".into(),
            title: "Other Song".into(),
            ..Default::default()
        };
        app.favorite_tracks = vec![fav.clone()];
        app.library.playlists = vec![
            PlaylistEntry {
                id: "fav".into(),
                title: "Favorites".into(),
                num_tracks: 1,
                tracks: Vec::new(),
            },
            PlaylistEntry {
                id: "pl_a".into(),
                title: "Workout".into(),
                num_tracks: 1,
                tracks: Vec::new(),
            },
        ];
        app.sync_favorites_views();

        // Переключаемся на обычный плейлист Workout
        app.library.selected_playlist = 1;
        app.apply_playlist_tracks("pl_a", vec![other]);

        assert!(app.is_track_favorite("fav_1"));
        assert!(!app.is_track_favorite("pl_9"));
    }

    #[test]
    fn top_bar_80x24_does_not_overwrite_tabs_and_help_opens_on_question_mark() {
        let mut app = App::new();
        app.user_label = Some("krotofilmaxgame".into());
        app.active_tab = 3;
        let terminal = render_ui(&app, 80, 24);
        assert!(row_has(&terminal, 0, "[1]"));
        assert!(row_has(&terminal, 0, "[3]"));
        assert!(row_has(&terminal, 0, "[5]"));
        assert!(screen_has(&terminal, "My Mix"));

        app.config.sidebar_collapsed = true;
        let wide_lib = render_ui(&app, 80, 24);
        assert!(screen_has(&wide_lib, "PLAYLISTS"));
        app.config.sidebar_collapsed = false;

        app.handle_key_event(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE))
            .unwrap();
        assert!(app.show_help_modal);
        let help_term = render_ui(&app, 80, 24);
        assert!(screen_has(&help_term, "HELP & KEYBINDINGS"));

        // j/k navigation works in Settings
        app.handle_key_event(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .unwrap();
        app.active_tab = 5;
        app.settings.selected_row = 0;
        app.handle_key_event(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.settings.selected_row, 1);
        app.handle_key_event(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE))
            .unwrap();
        assert_eq!(app.settings.selected_row, 0);
    }

    #[test]
    fn playlist_add_to_unloaded_playlist_preserves_count_and_does_not_truncate_cache() {
        let mut app = App::new();
        app.library.playlists = vec![PlaylistEntry {
            id: "pl_unloaded".into(),
            title: "My Playlist".into(),
            num_tracks: 8,
            tracks: Vec::new(),
        }];
        let track = TrackData {
            track_id: "555".into(),
            title: "Added Track".into(),
            ..Default::default()
        };
        app.bg_tx
            .send(BgEvent::PlaylistAddResult {
                playlist_id: "pl_unloaded".into(),
                playlist_title: "My Playlist".into(),
                track,
                result: Ok(()),
            })
            .unwrap();
        app.poll_bg_events();

        assert_eq!(app.library.playlists[0].num_tracks, 9);
        assert!(
            !app.playlist_tracks_cache.contains_key("pl_unloaded"),
            "must not poison cache with a 1-track partial list before full load"
        );
    }
}
