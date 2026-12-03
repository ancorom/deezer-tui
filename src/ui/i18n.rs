//! UI localization (`Language::En` default, `Language::Ru` optional via Settings).

#![allow(dead_code)]

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ru,
}

impl Language {
    pub fn toggle(self) -> Self {
        match self {
            Self::En => Self::Ru,
            Self::Ru => Self::En,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Ru => "Русский",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    pub fn tabs(self) -> [&'static str; 5] {
        match self {
            Self::En => ["Now Playing", "Search", "Library", "Flow", "Settings"],
            Self::Ru => ["Сейчас", "Поиск", "Медиатека", "Поток", "Настройки"],
        }
    }

    pub fn online(self) -> &'static str {
        match self {
            Self::En => "ONLINE",
            Self::Ru => "ОНЛАЙН",
        }
    }

    pub fn guest(self) -> &'static str {
        match self {
            Self::En => "GUEST",
            Self::Ru => "ГОСТЬ",
        }
    }

    pub fn nav_header(self) -> &'static str {
        match self {
            Self::En => "NAVIGATION [S]",
            Self::Ru => "НАВИГАЦИЯ [S]",
        }
    }

    pub fn favorites_title(self) -> &'static str {
        match self {
            Self::En => "Favorites",
            Self::Ru => "Избранное",
        }
    }

    pub fn bottom_hotkeys(self) -> &'static str {
        match self {
            Self::En => "q quit | ? help | 1-5 tabs | [/] search | [m] menu | [f] flow | [y] lyrics | [s] sidebar | [v] spectrum",
            Self::Ru => "q выход | ? помощь | 1-5 вкладки | [/] поиск | [m] меню | [f] поток | [y] текст | [s] сайдбар | [v] спектр",
        }
    }

    // Now Playing
    pub fn np_header(self) -> &'static str {
        match self {
            Self::En => "NOW PLAYING",
            Self::Ru => "СЕЙЧАС ИГРАЕТ",
        }
    }

    pub fn lyrics_header(self) -> &'static str {
        match self {
            Self::En => "LYRICS [Y to Hide]",
            Self::Ru => "ТЕКСТ [Y: скрыть]",
        }
    }

    pub fn no_lyrics_np(self) -> &'static str {
        match self {
            Self::En => "No synchronized lyrics for this track (press [y] to hide panel)",
            Self::Ru => "Нет синхронизированного текста для этого трека ([y] — скрыть панель)",
        }
    }

    pub fn no_lyrics_flow(self) -> &'static str {
        match self {
            Self::En => "No synchronized lyrics available (Instrumental / Unsynced)",
            Self::Ru => "Нет синхронизированного текста (инструментал / без таймкодов)",
        }
    }

    pub fn np_hints(self, show_lyrics: bool) -> String {
        let on_off = match (self, show_lyrics) {
            (Self::En, true) => "ON",
            (Self::En, false) => "OFF",
            (Self::Ru, true) => "ВКЛ",
            (Self::Ru, false) => "ВЫКЛ",
        };
        match self {
            Self::En => format!("[y] Lyrics: {on_off}  [m] Menu  [i] Info  [v] Spectrum  [?] Help"),
            Self::Ru => format!("[y] Текст: {on_off}  [m] Меню  [i] Инфо  [v] Спектр  [?] Помощь"),
        }
    }

    // Search
    pub fn search_label(self) -> &'static str {
        match self {
            Self::En => "Search:",
            Self::Ru => "Поиск:",
        }
    }

    pub fn loading(self) -> &'static str {
        match self {
            Self::En => "Loading…",
            Self::Ru => "Загрузка…",
        }
    }

    pub fn search_placeholder_focused(self) -> &'static str {
        match self {
            Self::En => "type a query…",
            Self::Ru => "введите запрос…",
        }
    }

    pub fn search_placeholder_unfocused(self) -> &'static str {
        match self {
            Self::En => "press [/] or [f] to type…",
            Self::Ru => "нажмите [/] или [f] для ввода…",
        }
    }

    pub fn search_hint_editing(self) -> &'static str {
        match self {
            Self::En => "[EDITING: Enter/Esc]",
            Self::Ru => "[ВВОД: Enter/Esc]",
        }
    }

    pub fn search_hint_idle(self) -> &'static str {
        match self {
            Self::En => "[/ or f: Edit]",
            Self::Ru => "[/ или f: Ввод]",
        }
    }

    pub fn search_no_results(self) -> &'static str {
        match self {
            Self::En => "No results",
            Self::Ru => "Ничего не найдено",
        }
    }

    pub fn col_artist(self) -> &'static str {
        match self {
            Self::En => "ARTIST",
            Self::Ru => "ИСПОЛНИТЕЛЬ",
        }
    }

    pub fn col_album(self) -> &'static str {
        match self {
            Self::En => "ALBUM",
            Self::Ru => "АЛЬБОМ",
        }
    }

    pub fn col_track(self) -> &'static str {
        match self {
            Self::En => "TRACK",
            Self::Ru => "ТРЕК",
        }
    }

    pub fn col_added(self) -> &'static str {
        match self {
            Self::En => "ADDED",
            Self::Ru => "ДОБАВЛЕН",
        }
    }

    pub fn col_time(self) -> &'static str {
        match self {
            Self::En => "TIME",
            Self::Ru => "ВРЕМЯ",
        }
    }

    // Library
    pub fn library_header(self) -> &'static str {
        match self {
            Self::En => "LIBRARY",
            Self::Ru => "МЕДИАТЕКА",
        }
    }

    pub fn playlists_header(self) -> &'static str {
        match self {
            Self::En => "PLAYLISTS",
            Self::Ru => "ПЛЕЙЛИСТЫ",
        }
    }

    pub fn focus_playlists(self) -> &'static str {
        match self {
            Self::En => "Playlists",
            Self::Ru => "Плейлисты",
        }
    }

    pub fn focus_tracks(self) -> &'static str {
        match self {
            Self::En => "Tracks",
            Self::Ru => "Треки",
        }
    }

    pub fn tracks_word(self) -> &'static str {
        match self {
            Self::En => "tracks",
            Self::Ru => "тр.",
        }
    }

    pub fn loading_playlists(self) -> &'static str {
        match self {
            Self::En => "Loading playlists…",
            Self::Ru => "Загрузка плейлистов…",
        }
    }

    pub fn library_hints(self) -> &'static str {
        match self {
            Self::En => "[Tab/h/l] Pane  [a] Add to playlist  [d] Remove  [o/r] Sort  [Enter] Play",
            Self::Ru => "[Tab/h/l] Панель  [a] В плейлист  [d] Удалить  [o/r] Сорт.  [Enter] Играть",
        }
    }

    pub fn choose_playlist_title(self) -> &'static str {
        match self {
            Self::En => "CHOOSE PLAYLIST [Enter: Add, Esc: Cancel]",
            Self::Ru => "ВЫБЕРИТЕ ПЛЕЙЛИСТ [Enter: Добавить, Esc: Отмена]",
        }
    }

    pub fn sort_label(self, key: &str) -> &'static str {
        match (self, key) {
            (Self::En, "Added") => "Added",
            (Self::En, "Title") => "Title",
            (Self::En, "Artist") => "Artist",
            (Self::En, "Album") => "Album",
            (Self::Ru, "Added") => "Добавлен",
            (Self::Ru, "Title") => "Название",
            (Self::Ru, "Artist") => "Исполнитель",
            (Self::Ru, "Album") => "Альбом",
            _ => "Added",
        }
    }

    // Flow
    pub fn flow_queued(self, count: usize) -> String {
        match self {
            Self::En => format!("DEEZER FLOW ({count} tracks queued)"),
            Self::Ru => format!("DEEZER FLOW (треков в очереди: {count})"),
        }
    }

    pub fn flow_header(self, mode_label: &str, show_lyrics: bool) -> String {
        match self {
            Self::En => format!(
                "FLOW ● {mode_label}  │ [f] Flow Mode  [m] Track Menu  [y: Lyrics {}]",
                if show_lyrics { "ON" } else { "OFF" }
            ),
            Self::Ru => format!(
                "ПОТОК ● {mode_label}  │ [f] Режим  [m] Меню трека  [y: Текст {}]",
                if show_lyrics { "ВКЛ" } else { "ВЫКЛ" }
            ),
        }
    }

    pub fn flow_mode_modal_title(self) -> &'static str {
        match self {
            Self::En => " FLOW MODE [Enter: start, Esc: cancel] ",
            Self::Ru => " РЕЖИМ FLOW [Enter: пуск, Esc: отмена] ",
        }
    }

    // Track Menu & Track Info & Help
    pub fn track_menu_title(self, target_name: &str) -> String {
        match self {
            Self::En => format!(" TRACK MENU: {target_name} "),
            Self::Ru => format!(" МЕНЮ ТРЕКА: {target_name} "),
        }
    }

    pub fn track_menu_options(self, is_fav: bool) -> Vec<String> {
        match self {
            Self::En => vec![
                if is_fav {
                    "💔  Remove from Favorites".into()
                } else {
                    "❤️   Add to Favorites".into()
                },
                "➕  Add to playlist...".into(),
                "📻  Start Track Mix / Radio".into(),
                "ℹ️   Track & Stream Info".into(),
                "✕   Close menu [Esc]".into(),
            ],
            Self::Ru => vec![
                if is_fav {
                    "💔  Удалить из Любимых треков".into()
                } else {
                    "❤️   Добавить в Любимые треки".into()
                },
                "➕  Добавить в плейлист...".into(),
                "📻  Запустить Микс по треку".into(),
                "ℹ️   Информация о треке и потоке".into(),
                "✕   Закрыть меню [Esc]".into(),
            ],
        }
    }

    pub fn track_info_title(self) -> &'static str {
        match self {
            Self::En => "TRACK & STREAM INFO [i / Esc to close]",
            Self::Ru => "ИНФОРМАЦИЯ О ТРЕКЕ [i / Esc — закрыть]",
        }
    }

    pub fn help_title(self) -> &'static str {
        match self {
            Self::En => "HELP & KEYBINDINGS [? / Esc to close]",
            Self::Ru => "СПРАВКА И ГОРЯЧИЕ КЛАВИШИ [? / Esc — закрыть]",
        }
    }

    // Settings
    pub fn settings_title(self) -> &'static str {
        match self {
            Self::En => "SETTINGS & AUDIO CONFIGURATION",
            Self::Ru => "НАСТРОЙКИ И КОНФИГУРАЦИЯ ЗВУКА",
        }
    }

    pub fn account_status_label(self) -> &'static str {
        match self {
            Self::En => "Account Status:",
            Self::Ru => "Статус аккаунта:",
        }
    }

    pub fn arl_not_set(self) -> &'static str {
        match self {
            Self::En => "<not set — press Enter to paste ARL cookie>",
            Self::Ru => "<не задан — нажмите Enter чтобы вставить ARL>",
        }
    }

    pub fn arl_edit_hint(self) -> &'static str {
        match self {
            Self::En => "[Enter: Save & Login | Esc: Cancel]",
            Self::Ru => "[Enter: Сохранить | Esc: Отмена]",
        }
    }

    // Toasts
    pub fn toast_added_fav(self, title: &str) -> String {
        match self {
            Self::En => format!("♥ Added \"{title}\" to Favorites"),
            Self::Ru => format!("♥ «{title}» добавлен в Избранное"),
        }
    }

    pub fn toast_removed_fav(self, title: &str) -> String {
        match self {
            Self::En => format!("♡ Removed \"{title}\" from Favorites"),
            Self::Ru => format!("♡ «{title}» удалён из Избранного"),
        }
    }

    pub fn toast_fav_error(self, err: &str) -> String {
        match self {
            Self::En => format!("Favorites error: {err}"),
            Self::Ru => format!("Ошибка Избранного: {err}"),
        }
    }

    pub fn toast_added_playlist(self, title: &str, pl: &str) -> String {
        match self {
            Self::En => format!("✓ Added \"{title}\" to \"{pl}\""),
            Self::Ru => format!("✓ «{title}» добавлен в «{pl}»"),
        }
    }

    pub fn toast_removed_playlist(self, title: &str, pl: &str) -> String {
        match self {
            Self::En => format!("✓ Removed \"{title}\" from \"{pl}\""),
            Self::Ru => format!("✓ «{title}» удалён из «{pl}»"),
        }
    }

    pub fn toast_playlist_error(self, err: &str) -> String {
        match self {
            Self::En => format!("Playlist error: {err}"),
            Self::Ru => format!("Ошибка плейлиста: {err}"),
        }
    }

    pub fn toast_no_playlists(self) -> &'static str {
        match self {
            Self::En => "No playlists available",
            Self::Ru => "Нет доступных плейлистов",
        }
    }

    pub fn toast_no_track(self) -> &'static str {
        match self {
            Self::En => "No track selected",
            Self::Ru => "Нет выбранного трека",
        }
    }

    pub fn toast_loading_mix(self, title: &str) -> String {
        match self {
            Self::En => format!("Loading track mix for \"{title}\"…"),
            Self::Ru => format!("Загрузка микса для «{title}»…"),
        }
    }

    pub fn toast_radio_started(self, title: &str) -> String {
        match self {
            Self::En => format!("Radio mix started for \"{title}\""),
            Self::Ru => format!("Запущен микс для «{title}»"),
        }
    }

    pub fn toast_no_mix(self, title: &str) -> String {
        match self {
            Self::En => format!("No mix found for \"{title}\""),
            Self::Ru => format!("Микс для «{title}» не найден"),
        }
    }

    pub fn toast_loading_flow(self, label: &str) -> String {
        match self {
            Self::En => format!("Loading flow: {label}"),
            Self::Ru => format!("Загрузка потока: {label}"),
        }
    }

    pub fn toast_flow_started(self, label: &str) -> String {
        match self {
            Self::En => format!("Flow started: {label}"),
            Self::Ru => format!("Поток запущен: {label}"),
        }
    }

    pub fn toast_flow_failed(self, label: &str) -> String {
        match self {
            Self::En => format!("Could not load flow: {label}"),
            Self::Ru => format!("Не удалось загрузить поток: {label}"),
        }
    }

    pub fn toast_flow_more_failed(self) -> &'static str {
        match self {
            Self::En => "Flow: could not load more tracks",
            Self::Ru => "Flow: не удалось догрузить треки",
        }
    }

    pub fn toast_need_arl(self) -> &'static str {
        match self {
            Self::En => "Set your Deezer ARL in Settings [5] to edit favorites/playlists",
            Self::Ru => "Укажите Deezer ARL в Настройках [5] для изменения избранного и плейлистов",
        }
    }
}
