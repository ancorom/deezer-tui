# Progress

Примечание: корпуса `gemini_review/` (диагнозы и пофайловые слайсы внешних LLM-ревью v2.0–v2.2) не трекаются в git — они локальные и в репозиторий не публикуются; ссылки на них ниже указывают на локальную копию в рабочем дереве.

## Phase 4 — API layer (crypto, stream, models, client) [x]
- [x] `src/api/crypto.rs` — 16-byte key from SNG_ID (MD5 hex + XOR `g4el58wc0zvf9na1`), `decrypt_chunk` via `cbc::Decryptor<blowfish::Blowfish>` IV `[0..8]`. 7 crypto tests green; `#[allow(dead_code)]` on public items.
- [x] `src/audio/stream.rs` — `DeezerStream` (Read + Seek + Send + Sync + MediaSource), per-chunk `chunk_idx % 3 == 0` decryption, `tempfile` for instant Seek. 4 stream tests green.
- [x] `src/api/models.rs` — `DeezerError` (thiserror), `AudioQuality`, `UserData`, `UserInfo`, `UserOptions`, `UserOffer`, `TrackData`, `TrackFallback`, `SearchResults`, `PlaylistData`, `LyricLine`, `Lyrics`, `deserialize_id_to_string` (by-value `D`). All pub items `#[allow(dead_code)]`.
- [x] `src/api/client.rs` — `Session`, `DeezerClient` (reqwest 0.13). `login_arl`, `gw_call`, `search`, favorites, playlists (add/create/remove), `get_track`, `get_flow`, `get_lyrics`, `get_stream_url`. All pub items `#[allow(dead_code)]`. Тесты парсинга JSON Deezer: `TRACK`-массив → `Vec<TrackData>` (числовой SNG_ID→String, TRACK_TOKEN, NB_LISTEN), `getUserData` → `UserData` (USER_ID/OPTIONS/OFFER), `LYRICS_SYNC_JSON` → `Vec<LyricLine>`.
- [x] `src/api/mod.rs` — `pub mod client; pub mod crypto; pub mod models;`.

## Phase 5 — UI views [x]
- [x] `src/ui/widgets/modal.rs` — `Modal`/`ModalRow`, manual box drawing (top/bottom/side borders), title + truncated list rows, `Modal::selected_style()` (inverted gradient). Render tests at 120x40, 40x12, tiny (4x3). 59/59 tests green, clippy `-D warnings` clean.
- [x] `src/ui/widgets/mod.rs` — `pub use modal::Modal;` (with `#[allow(unused_imports, dead_code)]`).
- [x] `src/ui/views/search.rs` — NAVIGATION sidebar (HOME/SEARCH/LIBRARY/FLOW + 10-bar mini-`Spectrum` внизу) слева при ширине ≥ 48, query field, three-column results table (ARTISTS / ALBUMS / TRACKS), compact mini-player at the bottom. Render tests at 120x40, 40x12, tiny (15x8) + сайдбар-тест (NAVIGATION + бары спектра). 82/82, clippy `-D warnings` clean.
- [x] `src/ui/views/library.rs` — `PlaylistEntry` + `Library` (tree с ▶-выделением и num_tracks, таблица `# / TRACK / ARTIST / ALBUM / TIME / ♥` выбранного плейлиста (♥ только у favorite), кнопка CHOOSE PLAYLIST, `Modal`-chooser в центре, мини-плеер). 4 render-теста (120x40, 40x12, modal, tiny 15x8). 82/82 тестов, clippy `-D warnings` clean.
- [x] `src/ui/views/flow_lyrics.rs` — `FlowLyrics` (Экран 04: обложка `CoverArt` + транспорт `⏮ ▶/❚❚ ⏭` + DEEZER FLOW-лист слева, синхронные LYRICS справа с активной строкой (бирюзовый фон `#4FD1C5`, тёмный текст) по `position_ms`, `Spectrum` снизу). `active_lyric_index()`. 5 тестов (120x40, 40x12, active-line, turquoise bg, tiny). 82/82, clippy clean.
- [x] MPRIS via souvlaki 0.9 `use_zbus` in `src/mpris.rs` — `Mpris` (Mutex\<MediaControls\>): `new`, `attach` (forward events), `set_track` (metadata), `set_playback` (status+position), `set_volume`, `cover_url`. DBUS_NAME `deezer_tui`, DISPLAY_NAME. 4 теста (new, ThreadNotRunning, cover_url, attach+drop). 75/75, clippy clean.
- [x] Gapless `src/audio/prefetch.rs` — `GaplessPolicy` (default threshold 20 s, `should_prefetch`), `PreparedTrack` (DeezerStream + `into_reader`), `PrefetchSlot` (Mutex slot: store/take/is_ready). 4 теста. 79/79, clippy clean.
- [x] Wire views into `App::render` (by `active_tab`) + keys (arrows/Enter/Esc/space/+/-) — `App` owns `search`, `library`, `flow_lyrics`, `volume`, `client: Arc<DeezerClient>`; top bar GUEST/CONNECTED + dynamic VOL. Тест `renders_each_tab_screen` (все 4 таба рендерят свой экран). 80/80, clippy clean.
- [x] Remove `#[allow(dead_code)]` from `DeezerClient::new`/`is_authenticated` (теперь используются `App`); `MediaControls`/MPRIS — без dead-code warnings (allows на местах).
- [x] Final `cargo test` + `cargo clippy -- -D warnings`. **85/85 passed, clippy `-D warnings` = clean (exit 0), 0 test-build warnings.**

## Audit `1_2_deezer_tui.md` fixes (Phase 1–2 rewrite) [x]
- [x] Перезаписаны 6 файлов по готовым реворкам аудита: `main.rs` (логгер `~/.config/deezer-tui` + `tracing_appender::rolling::daily` + `mod mpris`/`App::run` сохранены + лог config), `config.rs` (`load_from`/`save_to`, `PartialEq`, NaN→0.8, `effective_arl`), `dsp/cavacore.rs` (FFTW bass/mid-high, monstercat, parabolic gravity, autosens, 5 тестов), `audio/ring_buffers.rs` (`split()`, `Default`, сохранён оригинальный round-trip тест), `audio/decoder.rs` (`process_next`/`run`/`into_producers`, 4 теста), `audio/output.rs` (cpal F32-stereo поиск конфига, `stream.play()`, atomic volume, 4 теста).
- [x] Фикс API symphonia 0.6: `decoded.spec().channels().count()` вместо `decoded.channels()` (decoder.rs).
- [x] Фикс 3 doc-тестов (автор не прогонял — код не компилировался под наши версии зависимостей): decoder 100Гц/5000Гц — 9 кадров до сходимости интегрального фильтра (0.77) + реалистичные пороги (0.2 / 0.15); cavacore decay — параболическая гравитация стартует с нулевого наклона и IIR догоняет уровень, поэтому 2 первых кадра тишины допускаются в пределах пика (≤1.08·peak), дальше монотонный спад.
- [x] 14 clippy-замечаний в тестовом коде (bin-gate их не видел): `u32::from` no-op (output), `1 * CHUNK_SIZE` ×4 (crypto), `loop{match}` → `while let` ×2 (ring_buffers), `at(&terminal,…)` в `row_has` ×6 (app/flow_lyrics/library/search/modal), `iter().any` → `contains` (now_playing).
- [x] Гейт: `cargo check --all-targets` + `cargo test` **85/85** + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## Gemini review fixes (6 файлов) [x]
- [x] `src/api/crypto.rs` — `generate_blowfish_key` (имя из ARCHITECTURE.md §4.2) + `generate_key` как синоним, file-level `#![allow(dead_code)]`, `Md5::digest` + `hex::encode`, `anyhow!`-ошибки. `as_chunks_mut::<CHUNK_SIZE>()` (clippy 1.99 `chunks_exact_to_as_chunks`).
- [x] `src/audio/stream.rs` — `impl MediaSource for DeezerStream` (`is_seekable → true`, `byte_len → Some(total_len)`), конструктор `from_encrypted(&[u8], &[u8;16])` (потоковая расшифровка в tempfile), `try_from_decrypted`, `is_empty`. Тест 8192 байта (4 чанка, зашифрованы idx 0 и 3) с произвольными Seek из PLAN.md (`read_exact` побайтово). Stream-тестов: 5 → 3.
- [x] `src/api/client.rs` — фикс двойного `.get("results")` в `get_lyrics` (fallback `unwrap_or`), поддержка обоих форматов `TRACK: {data:[…], total}` (реальный API) и `TRACK: […]` (тесты), tuple-array `[[sng_id, 0]]` в `add_to_playlist`/`remove_from_playlist`, фолбэк-ключи `milliseconds`/`line` в LYRICS_SYNC_JSON. 5/5 тестов.
- [x] `src/ui/theme.rs` — фикс градиента: `t as i32` обнулял дробную часть (градиент не работал) → f32-интерполяция с `.round().clamp(0.0, 255.0)`. Тест midpoint `Rgb(103,150,219)`.
- [x] `src/ui/widgets/spectrum.rs` — `set_bars` больше не сбрасывает `peak_holds` на каждом кадре (плавный decay `PEAK_DECAY_PER_FRAME = 0.015`, `max(bar)`); `set_peak_holds` — явная установка. 8/8 тестов (2 из старой версии перенесены).
- [x] `src/ui/widgets/modal.rs` — `ratatui::widgets::Clear` под модальным окном (ARCHITECTURE.md §6.2). 3/3.
- [x] `src/ui/views/now_playing.rs` — спектр в `Rect::new(area.x, area.y + content_h, …)` (был `(0, …)` — сдвиг на 1 строку в App), `rel_x` вместо сравнения `width > meta_x`, кнопки `[PAUSE] ⏮ ▶ ⏭ [FLOW]` (ARCHITECTURE.md §6.2), 32-столбичковый стартовый спектр в `default_screen()`.
- [x] `src/ui/views/search.rs` — фикс двойного прибавления `area.y` в `draw_query` (строка поиска рисовалась под заголовками), `saturating_sub` в `draw_status` (underflow-паника на узком терминале). 6/6 (1 новый + 2 старых перенесены).
- [x] `src/ui/views/library.rs` — CHOOSE PLAYLIST рисуется поверх отрисованного экрана (ранний `return` убран — экран Фонотеки больше не пропадает). 4/4 (новый `choose_modal_renders_over_background_screen`).
- [x] `src/ui/views/flow_lyrics.rs` — спектр в `Rect::new(area.x, area.y + body_h, …)` (был `(0, spec_top)`), автоскролл `scroll_offset` синхронных строк (активная строка в центре видимой области). 5/5.
- [x] `src/ui/app.rs` — вкладки `[1]..[4]` (было `[0]..[3]`, хоткеи 1–4), часы `HH:MM` в статус-баре, off-by-one в `navigate_down`/`navigate_right` (`selected_track + 1 < len`), `App::with_config(cfg)`, `attach_vis_consumer`, `step_dsp()` (Cavacore 60 FPS: вычитка `VisRingBuffer` → `Cavacore::process` → спектры NowPlaying/Search/Flow), `Mpris::set_volume` на `+`/`-`.
- [x] `src/main.rs` — `App::with_config(cfg)` (было `App::new()` — конфиг не влиял на приложение).
- [x] Гейт: `cargo check --all-targets` + `cargo test` **84/84** (85 → 84: stream 5→3, +1 search-тест) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## Gemini review round 2 (7_arl_guest.md + 8_ui.md) [x]
- [x] `src/api/models.rs` — `TrackData` +`preview_url`/`cover_url_direct` (`skip`), `formatted_duration()`/`duration_secs()`, `Default` derive; `AudioQuality`-метки `MP3 | 64 kbps`/`FLAC | 1411 kbps`. 4/4.
- [x] `src/api/client.rs` — `search_public`/`get_public_chart` (публичный `api.deezer.com`, `?q=&limit=40`), `get_lyrics` (fallback `line`/`milliseconds`), `get_stream_url` через `media.deezer.com/v1/get_url` с фолбэком качества, `search`/`get_flow` гостевые fallback-и. 5/5.
- [x] `src/ui/widgets/cover_art.rs` — `from_bytes(&[u8])` (JPEG из CDN через `ImageReader`), half-block render. 5/5 (3 старых перенесены).
- [x] `src/ui/views/now_playing.rs` — квадратная обложка 2:1, прогресс-бар, спектр на всю ширину. 2/2.
- [x] `src/ui/views/library.rs` — `modal_selected`, `a`/`p`-модалка, `draw_mini_player`. 4/4 (2 перенесены).
- [x] `src/ui/views/flow_lyrics.rs` — квадратная обложка 2:1, спектр на всю ширину. 5/5 (3 перенесены).
- [x] `src/ui/app.rs` — полный rewrite: `BgEvent` + tokio multi-thread runtime `rt`, `spawn_initial_load` (login ARL → else публичный чарт), `poll_bg_events`, `start_track_playback` (create_rings→cpal `AudioOutput` + поток Symphonia/демо-синтезатор), `step_dsp` (60 FPS: vis-ring→Cavacore→3 спектра), `trigger_search`, ARL-модалка (L), F1–F4/Tab, live-ввод Search, `loop_` с подгонкой числа баров под ширину. 4/4 (1 перенесён: `renders_on_narrow_terminal`; +`modal_navigation_is_independent_of_library_table`).
- [x] `Cargo.toml` — reqwest +`"query"` feature (`.query(&[…])` в `search_public`).
- [x] 3 clippy: `large_enum_variant` на `BgEvent` (allow), identical if/else в render → прямой `(&self.now_playing).render`, collapsible `KeyCode::Char` guard в ARL-модалке.
- [x] Гейт: `cargo check --all-targets` + `cargo test` **85/85** (84→85: app +1) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## v2.0 Phases 6–7 — Unified Shell Layout + Zero-Latency Audio Pipeline [x]
Источник: `gemini_review/v2/Phases 6-7.md` (шаги извлечены в `gemini_review/v2/steps/`, сверены с ручной нарезкой `gemini_review/v2/handcut/`).
- [x] **Шаг 6.1 `src/audio/output.rs`** — синхронный выводит: `fill_buffer_synced(buffer, consumer, vis_producer, volume, paused, played_frames)` (пауза → тишина без вычитки; stereo-пары через `consumer.pop()`, mono `(L+R)*0.5` → vis, счётчик `played_frames` в `Arc<AtomicU64>`), `AudioOutput::new_with_sync(consumer, Option<Producer<f32>>, volume, paused, played_frames)` + accessors (`volume_atomic`, `paused_atomic`, `played_frames_atomic`, `set_volume`, `sample_rate`). CPAL-колбэк владеет Arc-клубами. `as_chunks_mut::<2>()` (clippy 1.99), `vis_producer.as_mut()` (rtrb `Producer` без `DerefMut`). 5 тестов (+`paused_callback_writes_silence_without_draining_consumer`).
- [x] **Шаг 6.2 `src/audio/decoder.rs`** — `DecoderCommand::Seek(u64)`, `StreamTechInfo` (+`Default`, `badge(is_preview)`), `codec_display_name`, `push_all_blocking` → pub, `new_seekable(source: Box<dyn MediaSource>, audio_producer, fallback_duration)` на `MediaSourceStream`+probe, `seek(target_secs)` (`SeekMode::Accurate` → `SeekTo::Time`, `actual_ts`), `sample_rate` в struct. Фиксы symphonia 0.6.1: `Time::from(u64)` не существует → `Time::from(u32::try_from(...).unwrap_or(u32::MAX))`; `Timestamp` — обёртка (`> Timestamp::ZERO`, `.get()`); `MediaSourceStream<'static>` (иначе borrowck `dyn FormatReader + 's`). 5 тестов (+`tech_info_badge_formats_correctly`).
- [x] **Шаг 7.1 `src/config.rs`** — +`preferred_quality` (default "FLAC"), `show_spectrum` (default true), `db_scale`, `sidebar_collapsed`; `preferred_audio_quality() -> AudioQuality`.
- [x] **Шаг 7.2a `src/ui/views/search.rs`** — сайдбар `NAVIGATION` и мини-плеер убраны из `render` (теперь глобальные в `App::render`); контент на всю область. −1 тест (`sidebar_has_navigation_and_mini_spectrum` — сайдбар теперь тестится в app.rs).
- [x] **Шаг 7.2b `src/ui/views/library.rs`** — мини-плеер убран из `render` (глобальный); таблица на всю область. 4/4.
- [x] **Шаг 7.2c `src/ui/views/flow_lyrics.rs`** — сообщение «No synchronized lyrics available (Instrumental / Unsynced)» при пустом `lyrics` в панели LYRICS.
- [x] **Шаг 6.3+7.2d `src/ui/app.rs`** (объединённый rewrite, 1592 строки) — `PlaybackQueue` (`set_queue`/`next_track`/`prev_track`), AppShell: 5 вкладок `[1]..[5]` (Settings — placeholder, без `views::settings` до фазы 9), глобальный сайдбар `NAVIGATION [S]` (свёртывается по `s`, конфиг `sidebar_collapsed`), глобальный плеер-бар (прогресс строго по `played_frames/sample_rate`, `[⏮] [⏸/▶] [⏭]`, seek `<`/`>`/`n`/`p` по `DecoderCommand::Seek`), глобальный спектроанализатор (3 строки, `v`, конфиг `show_spectrum`), `step_dsp` 60 FPS (vis→Cavacore→4 спектра + прогресс по реальным фреймам), `elapsed_secs`, `format_mm_ss`, `start_track_playback` (new_seekable + Seek-channel + EOF→TrackEnded→queue), `poll_bg_events` (TrackStarted с `StreamTechInfo`), hotkeys-строка. Фиксы doc: `pub audio_producer` в `Decoder` (`dec.audio_producer.slots()`), `needless_borrows_for_generic_args` ×3. 7 тестов (+`playback_queue_advances_and_rewinds`, `seek_updates_played_frames_and_progress`, `sidebar_and_spectrum_toggles_work`, `renders_each_tab_screen_with_global_player_and_sidebar`, `renders_top_and_bottom_bars_with_1_to_5_tabs`; −2 старых 4-tab-теста).
- [x] Гейт: `cargo check --all-targets` + `cargo test` **89/89** (85→86: output +1; →87: decoder +1; →86: search −1 sidebar; →89: app +3) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## v2.0 Phase 8 — Modal Search Focus + Two-Panel Library + Playlist Loading [x]
Источник: `gemini_review/v2/handcut/` (ФАЗА 8, Шаг 8.1b+8.2c app.rs, Шаг 8.2a client.rs, Шаг 8.2b library.rs); слайсы извлечены в `gemini_review/v2/steps/8_*.rs`. Все полные файлы doc — строгий superset v2-состояния (проверено диффом до применения).
- [x] **Шаг 8.1a `src/ui/views/search.rs`** — `pub input_focused: bool` (default false), `draw_query`: курсор `█`/`|`, индикатор `[EDITING: Enter/Esc]` / `[/ or f: Edit]`, подсказка «press [/] or [f] to type…» при пустом query вне фокуса, подсветка query/label при фокусе; scroll-offset в `draw_table` (выбранная строка всегда видна). 6 тестов (+`shows_editing_badge_when_input_focused`).
- [x] **Шаг 8.2a `src/api/client.rs`** — `get_playlist_tracks(&self, playlist_id: &str) -> Result<Vec<TrackData>, DeezerError>` после `get_playlists`: авторизованный `playlist.getSongs` (gw-light, nb=2000) с парсингом `data`, fallback — публичный `https://api.deezer.com/playlist/{id}/tracks?limit=200` через `parse_public_tracks`.
- [x] **Шаг 8.2b `src/ui/views/library.rs`** — `pub enum LibraryFocus { Playlists, Tracks }` (default Tracks) + `pub focus: LibraryFocus` + `toggle_focus()`; заголовок `LIBRARY • [Focus: Playlists|Tracks | Tab/←/→: Switch]` (при width ≥ 48); scroll-offset для списка плейлистов и таблицы треков; маркер `▶` (фокус Playlists) / `•` (выбран вне фокуса); стиль выбранного зависит от фокуса; модалка «Enter to load/play». 6 тестов (+`toggle_focus_switches_between_playlists_and_tracks`).
- [x] **Шаг 8.1b+8.2c `src/ui/app.rs`** (rewrite, 1798 строк) — `handle_key_event(&mut self, k: KeyEvent) -> Result<()>` (pub, единая точка обработки) + тонкий `handle_events` (poll/read/Press); режим `search_input_focused` (`/` — глобально в вкладку 2, `f`/`F` на вкладке 2; Enter → `trigger_search`, Esc — выход; вне режима `Space`, `1–5`, `n`, `p`, `←/→`, `v`, `s` — глобальные хоткеи); `BgEvent::PlaylistTracksLoaded { playlist_id, tracks }` + `playlist_tracks_cache: HashMap<String, Vec<TrackData>>` + `spawn_load_playlist_tracks` (кэш → иначе tokio-задача; `"fav"` → `get_favorites`) + `apply_playlist_tracks` (строки в `PlaylistEntry.tracks`/`num_tracks`, `library_tracks` если плейлист выбран); двухпанельный фокус Library: `Tab`/`←`/`→`/`h`/`l` переключают `LibraryFocus`, Up/Down строго внутри активной панели (Playlists → смена плейлиста + подгрузка треков, Tracks → только `selected_track`); F1–F5 сбрасывают фокус ввода; `l` на вкладке 3 без модалки → фокус Tracks (иначе ARL). Фиксы doc: `needless_borrows_for_generic_args` ×3 (`&…collect::<String>()` в сайдбаре). 9 тестов (+`search_modal_input_focus_and_global_hotkeys`, `library_two_panel_focus_and_navigation`).
- [x] Гейт: `cargo check --all-targets` + `cargo test` **93/93** (89→93: search +1, library +1, app +2) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## Status
v2.0 phases 6–8 применены (фазы 6–7: 7 шагов; фаза 8: 4 шага search → client → library → app). Phase 5 + audit + gemini-review r1/r2 + v2 6–8: done. cargo test 93 passed; cargo clippy -- -D warnings = clean, exit 0; 0 warning в test-сборке.

## v2.0 Phase 9 — Screen [5] Settings + Modal [i] Track & Stream Info [x]
Источник: `gemini_review/v2/handcut/` (ФАЗА 9, Шаг 9.1b mod.rs, Шаг 9.1c+9.2 app.rs); слайсы в `gemini_review/v2/steps/9_*.rs`. Полные файлы doc — superset v2-состояния (проверено диффом).
- [x] **Шаг 9.1a `src/ui/views/settings.rs`** (новый файл, 294 строки) — `Settings` (4 пункта: Preferred Audio Quality / Deezer ARL Token / Show Spectrum / dB Scale), `QUALITY_CODES`, `sync_from_config(cfg, user_label, status_message)`, `cycle_quality(forward) -> String`, `masked_arl()` (первые 4 + 8 звёзд + последние 4 символа), `render` (заголовок `SETTINGS & AUDIO CONFIGURATION`, статус `CONNECTED as …` / `GUEST (30s MP3 Previews)`, редактор ARL `[Enter: Save & Login | Esc: Cancel]`). 4 теста (+`quality_cycles_in_order`, `masks_arl_token_and_shows_editor`, `tiny_area_does_not_panic`, +1).
- [x] **Шаг 9.1b `src/ui/views/mod.rs`** — `pub mod settings;` (+1 строка, superset).
- [x] **Шаг 9.1c+9.2 `src/ui/app.rs`** (rewrite, 2026 строк) — вкладка `[5]` по `5`/`,`/F5: `active_tab = 5` + `sync_settings_view()`; `↑/↓` — курсор по 4 настройкам; Enter/←/→ — `adjust_setting` (качество → `config.preferred_quality`+save, ARL → `editing_arl`, `toggle_spectrum`, `toggle_db_scale` + `cavacore.set_db_scale` + save); ARL-редактирование прямо на вкладке (Enter → `config.arl` + `config.save()` + `spawn_initial_load`, Esc — выход); `l`/`L` → вкладка 5, строка 1, `editing_arl = true` (старая ARL-модалка `show_arl_modal` сохранена как fallback, не триггерится); модальное окно `[i] Track & Stream Info` (`i`/`I` на любой вкладке, закрывается `Esc`/`Enter`/`i`): `track_info_lines()` — Track ID, Title, Artist, Album, Codec, Sample Rate, Bit Depth, Bitrate, Stream Size MB, Mode (`HiFi BF_CBC_STRIPE` / `Guest Preview`); `BgEvent::TrackStarted +is_preview`, `current_track`/`current_is_preview`; hotkeys-строка +`[i] info`. Фиксы doc: `needless_borrows_for_generic_args` ×3. 11 тестов (+`settings_tab_opens_on_comma_and_updates_config`, `track_info_modal_opens_on_i_and_renders_stream_details`).
- [x] Гейт: `cargo check --all-targets` + `cargo test` **99/99** (93→99: settings +4, app +2) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## Status
v2.0 phases 6–9 применены — весь v2.0 план выполнен (фазы 6–7: 7 шагов; фаза 8: 4 шага; фаза 9: 3 шага settings → mod → app). cargo test 99 passed; cargo clippy -- -D warnings = clean, exit 0; 0 warning в test-сборке. TODO.md: все шаги `[x]`.

## v2.1 Phase 10 — Релиз v2.1: Масштабный дебаг и доработки [x]
Источник: `gemini_review/v2.1/handcut/` (диагноз 5 багов + Шаги 10.1–10.9); слайсы в `gemini_review/v2.1/steps/`. Все полные файлы doc — строгий superset v2.0-состояния (проверено диффом до применения; локальных только-локальных добавлений нет).
- [x] **Шаг 10.1 `src/api/models.rs`** — `TrackData.date_add: u64` (rename `DATE_ADD`, alias `TIMELINE`, `deserialize_u64_flexible`) + алиасы `PlaylistData` (`id`/`title`/`nb_tracks`/`COUNT`/`CREATED_AT`/`creation_date`), `deserialize_u64_flexible` (u64/i64.max(0)/строкa/14 ascii-цифр из даты) для `NB_SONG`/`DATE_ADD`, `visit_unit`/`visit_none` в десериализаторах. 1 тест (+`test_playlist_deserialization_with_string_dates_and_counts`).
- [x] **Шаг 10.2 `src/api/client.rs`** — `get_playlists` поэлементно из `deezer.pageProfile` (`serde_json::from_value::<PlaylistData>` + фильтр пустых id/title, без whole-array unwrap) + публичный fallback `/user/{id}/playlists?limit=100` с дедупликацией. Фикс интеграции: ручной конструктор `TrackData` в gw-light парсере +`date_add` (из `DATE_ADD`/`TIMELINE`).
- [x] **Шаг 10.3 `src/audio/stream.rs`** — `fetch_streaming` (общий temp-файл, `total_len`/`written_len: Arc<AtomicU64>`, `finished`, `abort_download`; пребуфер 256 КБ, затем background tokio-задача chunk-декодирование; `Read` ждёт дописанное, `Seek` ждёт ≤1.5 с и клампится до конца загрузки). 3 теста (без изменений).
- [x] **Шаг 10.4 `src/audio/decoder.rs`** — `push_all_cancelable(dst, src, stop_flag)`: `stop_flag.load() || dst.is_abandoned()` → break, `thread::sleep(5 мс)` вместо busy-spin; `Decoder` +`stop_flag: Arc<AtomicBool>`, `new_seekable_with_stop`; `push_all_blocking` — совместимая обёртка. 6 тестов (+`abandoned_consumer_or_stop_flag_never_spins_forever`).
- [x] **Шаг 10.5 `src/config.rs`** — `show_lyrics: bool` (default true) + тест-покрытие.
- [x] **Шаг 10.6 `src/ui/views/now_playing.rs`** (rewrite) — `lyrics: Vec<LyricLine>`, `position_ms`, `show_lyrics`; левая панель (обложка + `wrap_text` метаданные + бейдж + подсказка) / правая `LYRICS [Y to Hide]` (разделитель `│`, подсветка активной строки, автопрокрутка); прогресс/кнопки/спектр — глобально в `App::render`. 3 теста (+`renders_cover_metadata_and_lyrics_in_normal_size`, `hides_lyrics_panel_when_toggled_off`; −`renders_in_normal_size`).
- [x] **Шаг 10.7 `src/ui/views/flow_lyrics.rs`** — убран второй спектр, header `FLOW • Infinite Recommendations [y: Lyrics ON/OFF]`, панель Flow (автопрокрутка) + панель `LYRICS [Y to Hide]` (wrap, разделитель, подсветка активной). 6 тестов (+`long_track_title_never_overwrites_lyrics_column`).
- [x] **Шаг 10.8 `src/ui/views/library.rs`** — `LibrarySortBy` (Default/Title/Artist/Album) + `sort_by`/`sort_asc`, `cycle_sort_by`/`toggle_sort_direction`, бейдж `[Sort [o/r]: … ▲/▼]`, сортируемые заголовки, шире колонки. 1 тест переименован/расширен (`toggle_focus_and_sort_work`).
- [x] **Шаг 10.9 `src/ui/app.rs`** (rewrite, 2300+ строк) — `PrefetchedTrack`-кэш (`spawn_prefetch_next` после старта текущего трека; `DeezerStream::fetch` целиком для prefetch, `fetch_streaming` для интерактива), `spawn_fetch_more_flow` + автоподгрузка Flow при ≤3 треках, `resort_active_library_playlist` (кэш `playlist_tracks_cache` → сортировка `sort_by`/`sort_asc` без деструкции), хоткеи `y` (toggle_lyrics → `config.show_lyrics`+save, both views), `o`/`r` (сортировка на вкладке 3), адаптивный спектр (6 строк ≥22h / 4 строки ≥12h / 3 строки иначе), глобальные `now_playing.position_ms`/`lyrics`. 13 тестов (+`toggle_lyrics_works_on_y_hotkey`, `library_sorting_hotkeys_o_and_r_work`).
- [x] Фиксы doc (не компилировалось автором): `FlowLyrics::truncate` вместо `Self::truncate` в `impl Widget for &FlowLyrics` (Self=&T); `body_h.min(4).max(1)` → `.clamp(1,4)` (manual_clamp); `field_reassign_with_default` ×2 → struct literals `..Default::default()`; `needless_borrows` в app.rs в этот раз не проявились.
- [x] Гейт: `cargo check --all-targets` + `cargo test` **105/105** (99→100: models +1; →101: decoder +1; →103: now_playing +1, flow +1; →105: app +2) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## Status
v2.1 Phase 10 применена — все 5 diagnosed-багов закрыты (CPU-зомби при смене трека, тишина на старте трека, пустая Library/плейлисты, дубль Now Playing, Flow-макет). cargo test 105 passed; cargo clippy -- -D warnings = clean, exit 0; 0 warning в test-сборке. TODO.md: все шаги `[x]` вплоть до фазы 10.

## v2.2 Phase 11 — Релиз v2.2: Дебаг по диагнозу Gemini (4 проблемы) [x]
Источник: `gemini_review/v2.2/handcut/` (диагноз «Технический разбор причин» + Шаги 11.1–11.7); слайсы в `gemini_review/v2.2/steps/`. Полные файлы doc (app.rs 2561 строка, library.rs, cover_art.rs, spectrum.rs, stream.rs) — строгий superset v2.1-состояния (проверено диффом до применения; только-локальные строки — заменяемые v2.1-комментарии/код).
- [x] **Шаг 11.1 `src/audio/stream.rs`** (rewrite) — `File::try_clone()` → in-memory буфер `Arc<RwLock<Vec<u8>>>` + независимый курсор `pos: usize` (каждый `Clone` — новый курсор 0): гонки двух FD на один OS offset, портившие FLAC-заголовок при быстрой смене трека, устранены; `read()` проверяет `abort_download` → `Ok(0)`; `Seek` через `pos` с ожиданием ≤1.5 с для in-flight региона. 3 теста.
- [x] **Шаг 11.2 `src/api/models.rs` + `src/api/client.rs` + `src/mpris.rs`** — `TrackData::formatted_date_add() -> String` (`YYYY-MM-DD`; `date_add >= 1970_01_01_00_00_00` → строка `YYYYMMDDHHMMSS`, иначе Unix-секунды → civil calendar Howard Hinnant; `—` при 0; `#[allow(clippy::inconsistent_digit_grouping)]`); `parse_public_tracks`: `cover_big` → `cover_medium` → `cover`; MPRIS `cover_url` 264x264 → 500x500 HD (+тест `cover_url_from_album_picture`).
- [x] **Шаг 11.3 `src/ui/widgets/cover_art.rs`** (rewrite) — quad subpixel 2x2: `QUADRANT_GLYPHS` (16 глифов), `resized_quadrant` (2x2 суперсэмплинг), `best_quadrant_cell` (4-битная маска fg/bg + минимизация цвета, приоритет 0.95 для горизонтального полублока) = 2x горизонтальное разрешение. 4 теста (тестовое изображение 16x16 → 32x32).
- [x] **Шаг 11.4 `src/dsp/cavacore.rs` + `src/ui/widgets/spectrum.rs`** (rewrite spectrum) — Cavacore: дробная линейная интерполяция между соседними FFT-бинами для узких полос (`hi - lo <= 1` → `exact_bin`, lerp `spectrum[b0]/[b0+1]`) — убрало «пары-близнецы» с пустыми провалами; `eq = (norm_fft * freq_tilt) / bin_count.sqrt()`, `freq_tilt = (f_hi / 100.0).powf(0.55)` (RMS + подъём СЧ/ВЧ). Spectrum: `fit_bars = div_ceil(w/2).min(bars.len())` + `sample_slice` (плавное ресемплирование bars и peak_holds) — весь частотный диапазон умещается в любое окно; accessors `bars()`/`peak_holds()`/`num_bars()`. 8 тестов (+`fits_too_many_bars_truncates`).
- [x] **Шаг 11.5 `src/ui/views/search.rs` + `src/ui/views/library.rs`** (rewrite library) — `SearchRow + pub added: String` (конструкции в app.rs `added: t.formatted_date_add()`); колонка `ADDED` в Library (ширина 12, при width >= 68): стрелка `ADDED ▲/▼` при `Default`-сортировке (по `date_add` asc/desc), ячейка `track.added` или `—`; тест `row_has(&terminal, 5, "ADDED ▲")` + `"2025-11-04"`.
- [x] **Шаг 11.6 `src/ui/views/now_playing.rs` + `src/ui/views/flow_lyrics.rs`** — увеличенные обложки: NowPlaying `clamp(4, 18)` → `clamp(4, 26)` (104x52 квадрантных субпикселя), FlowLyrics `.min(10)` → `.min(14)` (56x28).
- [x] **Шаг 11.7 `src/ui/app.rs`** (rewrite, 2561 строка) — `playback_seq: Arc<AtomicU64>`: `req_id = fetch_add(1) + 1` в `start_track_playback`, устаревшие `TrackStarted`/`TrackEnded { req_id }` отбрасываются, async-задачи выходят при `seq != req_id`, `self.audio_output = None` перед новым потоком; переиспользование сессии: `BgEvent::LoggedIn { client }` → `self.client = Arc::new(client)`, все spawn — `(*self.client).clone()` + `login_arl` только при `!is_authenticated()`; при ошибке `get_stream_url` — свежий `get_track` + повтор; `BgEvent::FlowLoadFailed` сбрасывает `loading_more_flow`, `.take(15)` убран (flow 1:1 с `flow_tracks`, выбор по `track_id`); player row: `02:14 [←] ━━━━●─── [→] 03:02 [⏮ p] [⏸ Space] [⏭ n] FLAC Vol [-/+]: 100%` (компакт: `00:00/03:02 [⏮ p] ▶ [⏭ n]`), нижняя строка хоткеев `q quit | 1-5 views | [/] search | [y] lyrics | [o/r] sort | [i] track info | [s] sidebar | [v] spectrum`; спектр `div_ceil(width/2).clamp(8, 160)` + `cavacore.process(&[])` ресемплинг; `worker_threads(4)`. Тесты обновлены: `00:00 [←]`, `[⏮ p]`, `Vol [-/+]:`.
- [x] Фиксы doc: хвост app.rs (2 строки `cargo test`/`cargo clippy` после модуля тестов) обрезан; clippy `needless_borrows`/`manual_clamp` в этот раз не проявились.
- [x] Гейт: `cargo check --all-targets` + `cargo test` **105/105** (без изменения числа тестов: все тесты doc — in-place обновления существующих) + `cargo clippy -- -D warnings` exit 0 + `cargo clippy --all-targets -- -D warnings` exit 0, 0 test-build warnings.

## Status
v2.2 Phase 11 (релиз) применена — все 4 diagnosed-проблемы закрыты: (1) фриз при быстром двойном n/Enter в Flow (гонка FD + нет счётчика поколений + рассинхрон flow-индексов); (2) EQ не масштабируется при ресайзе + «провалы» между барами; (3) отсутствовала колонка ADDED в Library; (4) player-строка без подсказок хоткеев + обложки 264x264. cargo test 105 passed; cargo clippy clean (обе цели), 0 warnings в test-сборке. TODO.md: все шаги `[x]` вплоть до фазы 11.

## v2.3 Phase 12 — Релиз v2.3: Cavacore octave rework, TrueColor обложки, Track Menu, Flow Modes [x]
Разработчик: antigravity CLI (`agy`), коммиты `83f8dab` (+903/−197, 8 файлов) и `e23352d` (clippy-фиксы); docs-sync `4cda77b` + `cc5fa31`. Шаги 12.1–12.5 зафиксированы в `TODO.md` (Фаза 12) и `CHANGELOG.md`.
- [x] **Шаг 12.1 `src/dsp/cavacore.rs`** (rewrite, +141/−…) — октавная шкала полос **20 Гц–20 кГц** (15 полос = ⅔ октавы/шаг, 30 = ⅓), `mag = 0.65 * rms + 0.35 * peak` вместо Σ|c|, `freq_tilt = (f_center / 300)^0.25` (clamp 0.55–2.3, `f_center = √(f_lo·f_hi)`), `eq = norm_fft * freq_tilt` (делением на `bin_count.sqrt()` из v2.2 больше не делится), `set_num_bars(num_bars)` — динамический ресайз без пересоздания FFT-буферов и окон (ресайзятся только `mem`/`prev`). Тест `dynamic_resize_maintains_audio_state`.
- [x] **Шаг 12.2 `src/ui/widgets/cover_art.rs`** (rewrite, −197 строк quad-пути) — quad subpixel 2×2 (`QUADRANT_GLYPHS`/`best_quadrant_cell`/`resized_quadrant`) удалён, вместо него `resized_pixels(w, h)`: Lanczos3 на даунскейл, CatmullRom на апскейл, Nearest при точном совпадении; рендер — полублок `▀`, fg = верхний субпиксель, bg = нижний (настоящие 24-бит цвета). `src/ui/theme.rs` +`BG_ELEVATED: u32 = 0x252842`. `src/ui/widgets/spectrum.rs` — render 1:1, `sample_slice` из render-пути убран (полосы теперь 1:1 с шириной окна).
- [x] **Шаг 12.3 `src/ui/app.rs`** (+667) — **Track Menu** `m`/`M` для активного трека на всех вкладках: ❤️/💔 favorite (динамический), ➕ в плейлист через модал `CHOOSE PLAYLIST`, 📻 Song Radio (`radio.getSongRadio` → `BgEvent::TrackRadioLoaded` → очередь + play), ℹ️ Track & Stream Info, Esc; тост-уведомления в статусной строке (3 с, градиент). Тесты `track_context_menu_opens_navigates_and_toggles_favorite`, `playlist_picker_modal_and_add_to_playlist`.
- [x] **Шаг 12.4 `src/api/client.rs` (+98) + `src/ui/app.rs` + `src/ui/views/flow_lyrics.rs`** — **Flow Modes**: хоткеи `f` (вне Search; на Search — фокус ввода) и `g` (глобально), My Flow + 7 настроений (chill/motivation/party/focus/romance/melancholy/workout) + 10 жанров (rock/pop/rap/electronic/metal/jazz/classical/reggae/indie/soundtracks); `get_mood_flow` / `get_genre_flow` поверх `radio.getUserRadio` с fallback на поиск / public chart; `current_flow_mode_idx` запоминается (досегружка `spawn_fetch_more_flow` читает тот же режим), лейбл — `flow_mode_label`.
- [x] **Шаг 12.5 `src/api/client.rs` + `src/ui/app.rs`** (`e23352d`) — clippy `collapsible_if` (13 шт.) свёрнут в let-chains Rust 2024 (`if let Ok(x) = … && !x.is_empty()`).
- [x] Гейт: `cargo test` **110/110** (+5) + `cargo clippy --all-targets -- -D warnings` exit 0.

## Status
v2.3 Phase 12 (релиз) применена — спектр в полном слышимом диапазоне с октавной шкалой и динамическим числом полос, обложки TrueColor без quad-блобов, меню трека с favorite/radio/playlist, Flow с реальными режимами по настроениям и жанрам. cargo test 110 passed; clippy clean.

## v2.4 Phase 13 — Релиз v2.4: sextant-обложки, Track Mix, жанровые/настроенийные Flow, бесконечный поиск [x]
Разработчик: antigravity CLI (`agy`), коммит `f3d0379` (+735/−99, 7 файлов); docs-sync `1ad172b`. Шаги 13.1–13.5 зафиксированы в `TODO.md` (Фаза 13) и `CHANGELOG.md`.
- [x] **Шаг 13.1 `src/ui/widgets/cover_art.rs`** (+265) — `CoverRenderMode::Sextant` (default): сетка **2×3 = 6 субпикселей** на знакоместо (в 3 раза детальнее `▀`), `resized_pixels_sextant` (2w × 3h) + `resized_pixels_half_block` для совместимости; пер-ячейка кластеризация — пара пикселей с максимальным цветовым расстоянием задаёт fg (светлее) / bg (темнее), каждый субпиксель → ближайший кластер, 6-битная маска → `SEXTANT_CHARS: [char; 64]` (U+1FB00–U+1FB3B, маски 21/42 → `▌`/`▐`, 0 → space, 63 → `█`), почти монохромная ячейка (`max_dist <= 25`) → `█`; режим переключается `with_render_mode` / `set_render_mode` (`HalfBlock` остаётся опцией). Высоты: Now Playing 26 → **40** строк, Flow 14 → **24** (квадрат 1:1 сохранён). +1 тест.
- [x] **Шаг 13.2 `src/api/client.rs` + `src/ui/app.rs`** — **Track Mix** (`m` → 📻): официальный `song.getSearchTrackMix` (SNG_ID + `start_with_input_track`) c fallback-цепочкой `/track/{id}` → artist → `/artist/{id}/radio` → `/artist/{id}/top?limit=40` → public chart; `track_id == "0"` (гостевой/Flow-контекст) резолвится через `App::find_cached_track_id(title, artist)`.
- [x] **Шаг 13.3 `src/api/client.rs`** — настоящие Flow: `get_genre_flow` — `/chart/{genre_id}/tracks?limit=50` → `/genre/{id}/radios` → `/radio/{id}/tracks?limit=50` → public chart; `get_mood_flow` — кураторские плейлисты `/search/playlist?q=…` → `/playlist/{id}/tracks?limit=50` → поиск треков → public chart.
- [x] **Шаг 13.4 `src/api/client.rs` + `src/ui/views/search.rs` + `src/ui/app.rs`** — бесконечный поиск: `search_paged` (`deezer.pageSearch`, start/nb) и `search_public_paged` (index/limit), 30/страницу, автодозагрузка при `selected + 5 >= len` и по `PageDown` (±10), дедупликация по `track_id`; `sanitize_query` (дефисы/тиры/`_` → пробел, схлопывание whitespace); `search_local_tracks` — мгновенные совпадения в `library_tracks` и кэше плейлистов (❤) до ответа remote. +3 теста (`sanitize_query`, локальный поиск с дефисом, пагинация).
- [x] Гейт релиза: `cargo test` **114/114** (+4) + `cargo clippy --all-targets -- -D warnings` exit 0 + `cargo build --release`; повторная проверка гейта 2026-11-18 (после docs-sync) — build clean, 114/114, clippy exit 0.

## v2.6 Phase 15 — Спектр: три шкалы высоты и настраиваемая высота панели [x]
Разработчик: сессия deezer-tui (дебаг по симптому «после v2.5 полосы завышены и выглядят бледнее, чем в cava»). Диагноз подтверждён замером на реальном MP3 (Trivium — «Silence in the Snow», 15 полос, 60 FPS): Legacy сред 0.761, σ 0.114, полос <0.2 — 0.00, >0.85 — 0.22; причина — форма, а не уровень (окно 52 дБ от 0 dBFS при реальном разбросе полос 20–25 дБ + Monstercat 1.35, подтягивающий соседей до 74 %/55 %/41 %).
- [x] **Шаг 15.1 `src/dsp/cavacore.rs`** — `SpectrumScale` (`Legacy`/`TrackPeak`/`FramePeak`) + `FromStr` (алиасы `dbfs`, `slow`, `cava`), `REL_WINDOW 30.0`, `slow_peak` (EMA `TRACK_PEAK_ATTACK 0.05`/`TRACK_PEAK_RELEASE 0.0005`), `REL_SILENCE_PEAK 1e-4`, `REL_BAND_GATE 0.01`, `REL_SPREAD_BASE 2.0` (поле `spread_base`, веса пересобираются в `set_num_bars`/`set_scale_mode`), `REL_INTEGRAL 0.5`; в относительных шкалах по-полосный AGC, `sens` и `autosens` выключены; `with_scale_mode`/`set_scale_mode`/`scale_mode()`, сброс `mem`/`prev`/`fall_step`/`band_ref`/`slow_peak`/`sensitivity` в `reset()`.
- [x] **Шаг 15.2 `src/config.rs` + `src/ui/views/settings.rs` + `src/ui/app.rs`** — `spectrum_scale` (default `track_peak`) и `spectrum_rows: Option<u16>` (`None` = AUTO), env `DEEZER_TUI_SPECTRUM_SCALE`/`DEEZER_TUI_SPECTRUM_ROWS` (`0` = AUTO), clamp строк 2…12 (`SPECTRUM_ROWS_MIN`/`MAX`), чистые `scale_from_setting`/`rows_from_setting`; строки Settings «Spectrum Height Scale» и «Spectrum Panel Rows» с `◄►`-циклами; `App::spectrum_rows_for` (авто 4–6 по высоте окна, ручная высота минус строка плеера); `App::persist_config` + `App::with_loaded_config` (боевой путь в `main.rs`) — тесты больше не пишут `~/.config/deezer-tui/config.toml`.
- [x] **Шаг 15.3 тесты** — +10: `relative_modes_zero_on_silence`, `switching_scale_mode_resets_smoothing`, `track_peak_keeps_track_loudness_as_reference`, `track_peak_uses_more_of_the_height_range_than_legacy`, `scale_and_rows_resolution`, `renders_spectrum_scale_and_panel_rows`, `cycles_spectrum_scale_and_panel_rows`, `spectrum_panel_height_follows_auto_and_manual_setting`, `settings_spectrum_rows_are_applied_to_layout`, `settings_spectrum_scale_cycles_into_config_and_cavacore`.
- [x] Гейт: `cargo build` без warning'ов + `cargo test` **128/128** (+10) + `cargo clippy --all-targets -- -D warnings` exit 0.

## v2.5 Phase 14 — Спектр: динамический диапазон вместо «прыгает только бас» [x]
Разработчик: сессия deezer-tui (дебаг по симптому «правая треть спектра плоская»). Симптом воспроизведён численно (15 полос, микс бас 60 Гц + пэд 1 кГц + шляпки 9 кГц): `bass 0.51 / mid 0.10 / high 0.014`.
- [x] **Шаг 14.1 `src/dsp/cavacore.rs`** — энергия полосы `Σ|X_k| + PEAK_BLEND(0.35)·max|X_k|` вместо `0.65·rms + 0.35·peak` (RMS-среднее по ~460 бинам размазывало ВЧ-содержимое); `freq_tilt = (f_center/120)^0.18` clamp 0.85–2.2 вместо `(f_center/300)^0.25` clamp 0.55–2.3; dB/линейная шкала применяется после усиления.
- [x] **Шаг 14.2 `src/dsp/cavacore.rs`** — по-полосный AGC: поле `band_ref: Vec<f32>` (EMA attack 0.06 / release 0.008, resize/reset поддержаны), `gain = (ref_mean/band_ref).clamp(0.35,4.5)^0.7`; относительный порог тишины `REL_SILENCE_GATE = 0.004`; dB-окно `DB_DYNAMIC_RANGE` 60 → 52 дБ, `LIN_COMPRESSION = 0.45`, `DB_SILENCE_FLOOR = 1e-4`; `autosens` по сырого пика `peak_eq` с мёртвой зоной 0.4–0.85, rates 0.99/1.005, clamp 0.25–8.0 (было: 0.985 вниз против 1.001 вверх, ~35 с на возврат); `MONSTERCAT_BASE` 1.5 → 1.35; `INTEGRAL` 0.77 → 0.62; поле `peak_track` убрано.
- [x] **Шаг 14.3 `src/config.rs` + тесты** — `db_scale` по умолчанию `true` (`#[serde(default = "default_db_scale")]`); +4 регрессии в `src/dsp/cavacore.rs`.
- [x] Гейт: `cargo build` без warning'ов + `cargo test` **118/118** (+4) + `cargo clippy --all-targets -- -D warnings` exit 0.



## v2.7 Phase 16 — Спектр: соседний фильтр выключен, окна 26/32 дБ, удержание пика кадра [x]
Источник: жалоба пользователя на v2.6 — «Frame peak дёргается, как наркоман», «на автовысоте упёрся в
потолок», «на всех трёх вариантах соседние от доминирующей частоты подтягиваются вверх → неразличимо или
плато, упёртое вверх».
- [x] **Шаг 16.1 `src/dsp/cavacore.rs`** — соседний фильтр Monstercat выключен по умолчанию во всех шкалах:
      `SPREAD_OFF` + веса `vec![1.0; num_bars]` + пропуск цикла распространения, `SPREAD_MIN_BASE 1.05`
      (база 1.0 вырождается в «глобальный максимум везде»), `SPREAD_MAX 4.0`, `rebuild_spread_weights`,
      API `set_spread_base`/`spread_base`/`with_spread_base`; константы `REL_SPREAD_BASE`/`REL_INTEGRAL` убраны.
      Окна: `REL_WINDOW` 30 → 26 дБ, `DB_DYNAMIC_RANGE` 52 → 32 дБ через поле `db_window`;
      `integral`/`gravity` — поля по шкалам (0.62/0.70/0.72, 0.025/0.05); метки `0 dBFS · 32 dB`, `… · 26 dB`.
- [x] **Шаг 16.2 `src/dsp/cavacore.rs`** — `frame_ref` для `FramePeak`: подъём опоры не ограничен (доминирующая
      полоса остаётся в потолке, манера cava), спуск `FRAME_PEAK_RELEASE 0.12` за кадр (~0.1 с удержания);
      `reset()` и `set_scale_mode()` обнуляют `frame_ref`; нормировка идёт через `rel_window`/`db_window`,
      сглаживание — через `gravity`/`integral`.
- [x] **Шаг 16.3 `src/config.rs` + `src/ui/views/settings.rs` + `src/ui/app.rs`** — `config.spectrum_spread`
      (`#[serde(default)]`, по умолчанию `0.0`), `effective_spectrum_spread()`, чистая `spread_from_setting()`
      (env `DEEZER_TUI_SPECTRUM_SPREAD`: `off`/`OFF`/`0` ⇒ выключен, испорченное значение оставляет конфиг),
      строка Settings «Spectrum Neighbor Spread» (`SPECTRUM_SPREAD_CHOICES [0.0, 3.0, 2.0, 1.35]`, подпись
      `◄ OFF · cava ►` / `◄ 3.00 ►`), `App::cycle_spectrum_spread` → `config` + `cavacore.set_spread_base` +
      `save_config()`; `adjust_setting` arm `5`, строка строк панели ушла на `6` (строки 3,5,7,9,11,13,15 при 120×30).
- [x] **Замер на реальных MP3** (зонд в тестовом модуле, удалён перед коммитом; Trivium — «Silence in the Snow»,
      15 полос, 40–65 с, 60 FPS, метрики `сред/σ/Δ/%<0.2/%>0.85/плато/bleed`): `FramePeak` плато 0.82–0.83 →
      0.06–0.07, Δ 0.031 → 0.024; `TrackPeak` плато 0.12–0.15 → 0.05–0.06, Δ 0.029–0.032 → 0.022–0.026;
      `Legacy` плато 1.00 → 0.51–0.73, %>0.85 0.26 → 0.06–0.07. `bleed` при выключенном фильтре 0.88–0.90
      против 0.91–0.95 — вывод: на плотном спектре фильтр почти бесполезен, плато делало узкое окно.
- [x] Гейт: `cargo build` без warning'ов + `cargo test` **131/131** (128→131: spread off/on, clamp базы,
      удержание пика кадра) + `cargo clippy --all-targets -- -D warnings` exit 0. Зонд удалён
      (`grep -rn "ВРЕМЕННО\|probe_" src/` пусто).

## Phase 17 — Альфа-версия 0.2.7: README на английском, install.sh, сохранение конфига [x]
- [x] `Cargo.toml`: `0.1.0` → `0.2.7` (альфа). Публичные релизы — semver `0.x.y`; `v2.x` остаются
      внутренними номерами фаз (`v2.7` = фаза 16 = релиз `0.2.7`).
- [x] `README.md` переписан заново на английский (~230 строк): disclaimer про неофициальный Deezer
      API, таблица требований, три способа установки, пошаговое получение `arl`-куки, полная таблица
      `config.toml` с дефолтами + env-переопределения, секция «Spectrum», полная таблица клавиш,
      «Development», «Troubleshooting». Русская секция убрана, License-секции нет.
- [x] `install.sh` (новый): установка с нуля — зависимости по пакетному менеджеру
      (apt/dnf/pacman/zypper/brew), rustup при Rust < 1.88, `git clone --depth 1` или tarball,
      `cargo build --release`, бинарь в `~/.local/bin`; флаги `--ref/--pipewire/--no-deps/--dir/--prefix/--dry-run`.
      Проверено `bash -n` и `--dry-run`.
- [x] Исправлен баг сохранения: `App::with_loaded_config` ставил `persist_config: false`, поэтому
      токен и настройки не писались в `config.toml`. Новый тест
      `loaded_config_is_persisted_and_default_config_is_not`; doc-комментарии `src/config.rs`
      про окна 52/30 дБ исправлены на 32/26 дБ.
- [x] Гейт: `cargo build` без warning'ов + `cargo test` **132/132** + `cargo clippy --all-targets -- -D warnings` exit 0.

## v2.8 Phase 18 — Спектр: шкала Absolute с dB-окном и пресет отклика [x]
- [x] `SpectrumScale::Absolute` (`src/dsp/cavacore.rs`): формула cava для каждой полосы — сумма
      `hypot(re, im)` по бинам полосы, деление на число бинов (как `cut_off^0.85 / log2(FFTsize) /
      (upper−lower+1)` в `cavacore.c`), затем `20·log10(sum)` внутри окна `abs_window` и умножение на
      авточувствительность. Никакой пер-полосной AGC и пик-нормализации — в отличие от относительных шкал.
- [x] `raw_bars` больше не клампится единицей до сглаживания: с клампом `mem > 1` становилось
      невозможно, `overshoot` не срабатывал и `sensitivity` раздувался до `AUTOSENS_MAX`
      (картина «стена справа», `сред 0.823`).
- [x] `spectrum_abs_db_window` (`Option<f32>`, `#[serde(default)]`) + `effective_spectrum_abs_db_window()`
      + env `DEEZER_TUI_SPECTRUM_ABS_DB` (границы 24–90, дефолт 70); строка Settings «Spectrum Peak
      Contrast (dB Window)» с `◄ 70 dB ►` и шагами 30/40/50/60/70/90. Подпись шкалы —
      «Absolute · cava-style dB» (70 дБ в подписи врало бы, окно теперь регулируемое).
- [x] Алиас `"cava"` в `SpectrumScale::FromStr`/`as_str()` ведёт в `Absolute` (раньше — в `frame_peak`).
- [x] `SpectrumResponse::{Cava,Snappy}` + `spectrum_fast_response` (`Option<bool>`) +
      env `DEEZER_TUI_SPECTRUM_FAST_RESPONSE` (`1`/`true`/`yes`/`on`); строка Settings «Spectrum Response»
      (дефолт — Cava). Snappy: `integral 0.55`, `gravity 0.0040`, `sens_up 1.0035` против cava
      `0.77 / 0.0021 / 1.0011`.
- [x] Замер отклика (синтетика, тон 120 Гц, окно 40 дБ, 60 fps): порог 0.51 достигается за 7 кадров
      (≈133 мс) у Cava и за 4 кадра (≈83 мс) у Snappy; падение до нуля ≈363 мс → ≈263 мс; удвоение
      `sens` после смены трека ≈10.5 с → ≈3.3 с. Окно FFT не менялось: бас по-прежнему усредняет
      4096 отсчётов (≈93 мс), поэтому Snappy не «врутает» низкую часть.
- [x] Замер движения на реальном FLAC (Slumberjack — «Pain», 212 с, участок 80–110 с, RMS −13.2 dBFS,
      60 полос): Absolute 70 дБ `сред 0.480 / σ 0.236 / Δ 0.008`, 40 дБ `0.227 / 0.192 / 0.009`,
      30 дБ `0.119 / 0.138 / 0.007`, TrackPeak (боевой конфиг) `0.284 / 0.168 / 0.019`.
      Выбранный пользователем вид: Absolute + 40 дБ + spread OFF + строки AUTO.
- [x] Точка возврата: коммит `948f2ae` с аннотированным тегом `spectrum-absolute-40db` — тот самый код.
      Дефолты не двигались: `Legacy` остаётся `#[default]` enum'а, `default_spectrum_scale()` — `TrackPeak`,
      отклик по умолчанию — `Cava`.
- [x] Гейт: `cargo build` без warning'ов + `cargo test` **135/135** +
      `cargo clippy --all-targets -- -D warnings` exit 0.

## v2.8 Phase 19 — Flow: пагинация mood/genre-потоков [x]
- [x] Диагностика: догрузчик повторял первую страницу (`/chart/{genre}/tracks`,
      `/playlist/{id}/tracks` без `index`) → дедуп отбрасывал всё → режимы Mood/Genre
      замирали после ~50 треков; mood искался хаком `q="Sad Songs Melancholy"` с выбором
      первого плейлиста (любой user-плейлист); ответы задач прежнего режима затирали
      новый поток; `execute_select_flow_mode` без `login_arl` («My Flow» при старте
      молча падал на публичный чарт).
- [x] `src/api/client.rs`: `FlowPage { tracks, playlist_id, has_more }`;
      `public_tracks_page(path, index)` (`?limit=50&index=N`);
      `get_genre_flow(genre_id, index)` — чарт жанра вглубь, при пустом и `index==0`
      первая радиостанция `/genre/{id}/radios`, затем глобальный чарт;
      `get_mood_flow(mood, cached, exclude, index)` — кэш плейлиста → `search/playlist`
      с `pick_editorial_playlist` (владелец «editor»/«deezer», иначе max `nb_tracks`) →
      фолбэки на трековый поиск и глобальный чарт; `mood_query` — стабильные слова
      (в т. ч. `melancholy→Sad`).
- [x] `src/ui/app.rs`: курсор `flow_page`, кэш `flow_mood_playlist` + ротация через
      `flow_mood_exclude`, счётчик поколений `flow_generation` (аналог `playback_seq`);
      `accept_flow_page(gen, page)` — устаревшие ответы отбрасываются, `!has_more`
      сбрасывает курсор и исключает ушедший плейлист; ген снимается в
      `execute_select_flow_mode`, `TrackRadioLoaded`, Enter во вкладках Search/Library.
      Toast'ы: «Flow: could not load more tracks» вместо тихой остановки.
- [x] Все Flow-строки на английском: `FLOW_MODES` (18 EN-лейблов), модалка
      « FLOW MODE [Enter: start, Esc: cancel] », toast'ы старта/ошибки/микса.
- [x] Тесты: `pick_editorial_playlist_prefers_editor_then_busiest_and_skips_exclude`,
      `mood_query_maps_aliases_and_stable_ids` (client); `flow_mode_labels_have_no_cyrillic`,
      `flow_mode_switch_resets_pagination_and_generation`,
      `stale_flow_page_is_dropped_and_drained_source_rotates` (app).
- [x] Живая проверка (tmux `capture-pane -p`, stderr в обход): модалка EN; Mood Chill
      стартует и догружается 50 → 95; переключение на Genre Pop сбрасывает очередь до
      свежих 50 и догружает 50 → 100 (глубина чарта). Без ошибок в toast'ах.
- [x] Гейт: `cargo build` без warning'ов + `cargo test` **140/140** +
      `cargo clippy --all-targets -- -D warnings` exit 0.

## Status
v2.8 Phase 19 (не релиз): Flow-режимы «Mood»/«Genre» починены — индексная пагинация
публичного API (`FlowPage`), mood через редакционные плейлисты Deezer с ротацией
(`flow_mood_exclude`), счётчик поколений `flow_generation` против утечки чужих треков,
EN-лейблы и toast'ы. Живо: Mood 50 → 95, Genre 50 → 100. cargo test **140 passed**, clippy clean.
v2.8 Phase 18 (не релиз): шкала `Absolute` с регулируемым dB-окном (контраст) и пресет отклика
`Cava`/`Snappy`; вид пользователя (Absolute + 40 дБ) зафиксирован тегом `spectrum-absolute-40db`
на коммите `948f2ae`, дефолты кода не изменены. Замер отклика: подъём 7 → 4 кадра (133 → 83 мс),
падение 363 → 263 мс, адаптация авточувствительности ≈10.5 с → ≈3.3 с.

Предыстория: релиз `0.2.7` (альфа) — README на английском, `install.sh`, semver-версия и исправленное сохранение `config.toml`, поверх v2.7 Phase 16 (соседний фильтр выключен по умолчанию, окна 26/32 дБ, удержание опорного пика кадра). Замер фазы 16: плато `FramePeak` 0.82–0.83 → 0.06–0.07, дёрганье (сред |Δ|) 0.031 → 0.024, `Legacy` плато 1.00 → 0.51–0.73.

Предыстория: v2.6 Phase 15 (три шкалы высоты спектра + высота панели) применена — после v2.5. Замер на реальном MP3: Legacy `сред 0.761 / σ 0.114 / <0.2 0.00 / >0.85 0.22`, TrackPeak `0.489 / 0.232 / 0.12 / 0.07`, FramePeak `0.647 / 0.252 / 0.06 / 0.26` — тёмные полосы и пики вернулись, тихие места больше не поднимаются в потолок на шкале трека. Шкала и высота панели переключаются в Settings и пишутся в `config.toml`. cargo test **128 passed**, clippy clean.

Предыстория: v2.5 Phase 14 (спектр) применена — после релиза v2.4. Спектр показывает средины и верхи рядом с громким басом (`bass 0.52 / mid 0.35 / high 0.34` на стационарном миксе, подскок шляпок +0.1), чистый бас не засвечивает полосу 3–20 кГц, не-басовый микс заметен во всех трёх третях, авточувствительность восстанавливается за секунды. cargo test **118 passed**, clippy clean.

Предыстория: v2.4 Phase 13 (релиз) применена — HEAD `1ad172b` == `origin/main`. Обложки в sextant-режиме (6 субпикселей/ячейку), Track Mix по реальному треку с fallback-цепочкой, жанровые и настроенийные Flow через chart/radios/кураторские плейлисты, пагинированный поиск с мгновенным локальным совпадением. cargo test **114 passed**, clippy clean (обе цели), релизный бинарник собран. TODO.md и PLAN.md: все шаги `[x]` вплоть до фазы 13 (учётный долг v2.3/v2.4 закрыт 2026-11-18).

