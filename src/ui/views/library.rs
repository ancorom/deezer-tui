//! Экран 03 (Library & Overlays): двухпанельный фокус (`LibraryFocus::Playlists` и
//! `LibraryFocus::Tracks`), сортировка треков (`Added`, `Title`, `Artist`, `Album`)
//! с отображением колонки даты добавления `ADDED`, дерево плейлистов и `CHOOSE PLAYLIST`.

#![allow(dead_code)]

use ratatui::prelude::*;

use crate::ui::i18n::Language;
use crate::ui::theme;
use crate::ui::views::search::{MiniPlayer, SearchRow};
use crate::ui::widgets::Modal;

/// Активная панель фокуса на экране Library (переключается по `Tab` или `←`/`→`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryFocus {
    Playlists,
    #[default]
    Tracks,
}

/// Поле сортировки треков в плейлисте (переключается по клавише `o`, направление — по `r`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySortBy {
    #[default]
    Default,
    Title,
    Artist,
    Album,
}

impl LibrarySortBy {
    pub fn next(self) -> Self {
        match self {
            Self::Default => Self::Title,
            Self::Title => Self::Artist,
            Self::Artist => Self::Album,
            Self::Album => Self::Default,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Added",
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Album",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlaylistEntry {
    pub id: String,
    pub title: String,
    pub num_tracks: u64,
    pub tracks: Vec<SearchRow>,
}

#[derive(Debug)]
pub struct Library {
    pub playlists: Vec<PlaylistEntry>,
    pub selected_playlist: usize,
    pub selected_track: usize,
    pub modal_selected: usize,
    pub focus: LibraryFocus,
    pub sort_by: LibrarySortBy,
    pub sort_asc: bool,
    pub loading: bool,
    pub show_choose_modal: bool,
    pub player: MiniPlayer,
    pub language: Language,
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

impl Library {
    pub fn new() -> Self {
        Self {
            playlists: vec![
                PlaylistEntry {
                    id: "1".into(),
                    title: String::from("My Mix"),
                    num_tracks: 2,
                    tracks: vec![
                        SearchRow {
                            track_id: "1".into(),
                            artist: "Queen".into(),
                            album: "A Day in the Life".into(),
                            track: "Bohemian Rhapsody".into(),
                            time: "5:55".into(),
                            added: "2025-11-04".into(),
                            favorite: true,
                        },
                        SearchRow {
                            track_id: "2".into(),
                            artist: "Metallica".into(),
                            album: "Master of Puppets".into(),
                            track: String::from("Master of Puppets"),
                            time: "8:05".into(),
                            added: "2025-10-19".into(),
                            favorite: false,
                        },
                    ],
                },
                PlaylistEntry {
                    id: "2".into(),
                    title: String::from("Favorites"),
                    num_tracks: 12,
                    tracks: vec![],
                },
                PlaylistEntry {
                    id: "3".into(),
                    title: String::from("Chill"),
                    num_tracks: 5,
                    tracks: vec![],
                },
            ],
            selected_playlist: 0,
            selected_track: 0,
            modal_selected: 0,
            focus: LibraryFocus::Tracks,
            sort_by: LibrarySortBy::Default,
            sort_asc: true,
            loading: false,
            show_choose_modal: false,
            player: MiniPlayer::default(),
            language: Language::En,
        }
    }

    /// Переключает фокус между списком плейлистов и таблицей треков.
    pub fn toggle_focus(&mut self) {
        self.focus = match self.focus {
            LibraryFocus::Playlists => LibraryFocus::Tracks,
            LibraryFocus::Tracks => LibraryFocus::Playlists,
        };
    }

    /// Переключает критерий сортировки по кругу (`Added` -> `Title` -> `Artist` -> `Album`).
    pub fn cycle_sort_by(&mut self) {
        self.sort_by = self.sort_by.next();
        self.selected_track = 0;
    }

    /// Инвертирует направление сортировки (`Asc` <-> `Desc`).
    pub fn toggle_sort_direction(&mut self) {
        self.sort_asc = !self.sort_asc;
        self.selected_track = 0;
    }
}

impl Widget for &Library {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let w = area.width;
        let h = area.height;
        if w < 3 || h < 3 {
            return;
        }

        self.draw_title(buf, area, area.y);

        // Leave 1 bottom row for compact Library action/sort hints when height allows.
        let show_hint_bar = h >= 6;
        let body_start = area.y + 1;
        let body_end = if show_hint_bar {
            area.bottom().saturating_sub(1)
        } else {
            area.bottom()
        };

        if body_start < body_end {
            if w >= 68 {
                let left_w = (w / 4).clamp(22, 28);
                let left_area = Rect::new(area.x, body_start, left_w, body_end - body_start);
                let sep_x = area.x + left_w;
                let dim_style = Style::default().fg(theme::color_from_hex(theme::TEXT_SECONDARY));
                for ry in body_start..body_end {
                    buf.set_string(sep_x, ry, "│", dim_style);
                }
                let right_x = sep_x + 1;
                let right_w = w.saturating_sub(left_w + 1);
                let right_area = Rect::new(right_x, body_start, right_w, body_end - body_start);

                self.draw_playlist_pane(buf, left_area);
                if right_w > 0 {
                    self.draw_track_table(
                        buf,
                        right_area,
                        right_area.y,
                        right_area.bottom(),
                        right_area.width,
                    );
                }
            } else {
                let max_tree = if h >= 18 { 4 } else { 3 };
                let tree_rows = self.playlists.len().clamp(1, max_tree) as u16;
                let tree_end = (body_start + tree_rows).min(body_end);
                self.draw_playlist_tree(buf, area, body_start, tree_end);
                if tree_end < body_end {
                    self.draw_track_table(buf, area, tree_end, body_end, w);
                }
            }
        }

        if show_hint_bar {
            self.draw_hints_bar(buf, area, area.bottom() - 1);
        }

        if self.show_choose_modal {
            self.draw_choose_modal(buf, area, w, h);
        }
    }
}

impl Library {
    fn truncate(text: &str, max_width: usize) -> String {
        text.chars().take(max_width).collect()
    }

    fn draw_choose_modal(&self, buf: &mut Buffer, area: Rect, w: u16, h: u16) {
        let modal_w = 48.min(w).max(3);
        let modal_h = (self.playlists.len() as u16 + 3).clamp(6, h.saturating_sub(2).max(3));
        let modal_x = area.x + (w.saturating_sub(modal_w)) / 2;
        let modal_y = area.y + (h.saturating_sub(modal_h)) / 2;
        let modal_area = Rect::new(modal_x, modal_y, modal_w, modal_h);
        let titles: Vec<String> = self
            .playlists
            .iter()
            .enumerate()
            .map(|(i, p)| {
                format!(
                    "{}. {} ({})",
                    i + 1,
                    p.title,
                    p.tracks.len().max(p.num_tracks as usize)
                )
            })
            .collect();
        let selected = self.modal_selected.min(titles.len().saturating_sub(1));
        (&Modal::new(self.language.choose_playlist_title(), titles, selected))
            .render(modal_area, buf);
    }

    fn draw_title(&self, buf: &mut Buffer, area: Rect, y: u16) {
        let style = Style::default()
            .fg(theme::color_from_hex(theme::GRAD_END))
            .bold();
        let focus_str = match self.focus {
            LibraryFocus::Playlists => self.language.focus_playlists(),
            LibraryFocus::Tracks => self.language.focus_tracks(),
        };
        let dir_arrow = if self.sort_asc { "▲" } else { "▼" };
        let sort_name = self.language.sort_label(self.sort_by.label());
        let lib_word = self.language.library_header();
        let full = match self.language {
            Language::En => format!(
                "{lib_word} • [Focus: {focus_str} | Tab/←/→] • [Sort [o/r]: {sort_name} {dir_arrow}]"
            ),
            Language::Ru => format!(
                "{lib_word} • [Фокус: {focus_str} | Tab/←/→] • [Сорт. [o/r]: {sort_name} {dir_arrow}]"
            ),
        };
        let title = if area.width >= 48 {
            full.as_str()
        } else {
            lib_word
        };
        buf.set_string(area.x, y, Self::truncate(title, area.width as usize), style);
    }

    fn draw_playlist_pane(&self, buf: &mut Buffer, area: Rect) {
        if area.width < 3 || area.height == 0 {
            return;
        }
        let header_style = Style::default()
            .fg(if self.focus == LibraryFocus::Playlists {
                theme::color_from_hex(theme::GRAD_START)
            } else {
                theme::color_from_hex(theme::TEXT_SECONDARY)
            })
            .bold();
        let total = self.playlists.len();
        let cur = if total == 0 {
            0
        } else {
            self.selected_playlist.min(total - 1) + 1
        };
        let hdr = format!("{} ({cur}/{total})", self.language.playlists_header());
        buf.set_string(
            area.x,
            area.y,
            Self::truncate(&hdr, area.width.saturating_sub(1) as usize),
            header_style,
        );
        if area.height > 1 {
            self.draw_playlist_tree(buf, area, area.y + 1, area.bottom());
        }
    }

    fn draw_playlist_tree(&self, buf: &mut Buffer, area: Rect, row_start: u16, row_end: u16) {
        if row_start >= row_end {
            return;
        }
        if self.loading && self.playlists.is_empty() && row_start < area.bottom() {
            buf.set_string(
                area.x,
                row_start,
                self.language.loading_playlists(),
                Style::default().fg(theme::color_from_hex(theme::TEXT_SECONDARY)),
            );
            return;
        }
        let max_rows = row_end.saturating_sub(row_start) as usize;
        if max_rows == 0 || self.playlists.is_empty() {
            return;
        }
        let scroll_offset = if self.selected_playlist >= max_rows {
            self.selected_playlist + 1 - max_rows
        } else {
            0
        };

        let avail_w = area.width.saturating_sub(1) as usize;
        for row_idx in 0..max_rows {
            let i = scroll_offset + row_idx;
            let y = row_start + row_idx as u16;
            if y >= row_end || y >= area.bottom() || i >= self.playlists.len() {
                break;
            }
            let entry = &self.playlists[i];
            let selected = i == self.selected_playlist;
            let marker = if selected {
                if self.focus == LibraryFocus::Playlists {
                    "▶"
                } else {
                    "•"
                }
            } else {
                " "
            };
            let count = entry.tracks.len().max(entry.num_tracks as usize);
            let label = format!("{marker} {} ({count})", entry.title);
            let style = if selected && self.focus == LibraryFocus::Playlists {
                Style::default()
                    .fg(theme::color_from_hex(theme::GRAD_START))
                    .bold()
            } else if selected {
                Style::default()
                    .fg(theme::color_from_hex(theme::GRAD_END))
                    .bold()
            } else {
                Style::default().fg(theme::color_from_hex(theme::TEXT_PRIMARY))
            };
            buf.set_string(area.x, y, Self::truncate(&label, avail_w), style);
        }
    }

    fn draw_hints_bar(&self, buf: &mut Buffer, area: Rect, y: u16) {
        if y >= area.bottom() {
            return;
        }
        let style = Style::default().fg(theme::color_from_hex(theme::TEXT_SECONDARY));
        buf.set_string(
            area.x,
            y,
            Self::truncate(self.language.library_hints(), area.width as usize),
            style,
        );
    }

    fn draw_track_table(
        &self,
        buf: &mut Buffer,
        area: Rect,
        row_start: u16,
        row_end: u16,
        width: u16,
    ) {
        if row_start >= row_end {
            return;
        }
        let show_added = width >= 68;
        let hash_w = 5u16;
        let added_w = if show_added { 12u16 } else { 0u16 };
        let time_w = 6u16;
        let heart_w = 2u16;
        let rest = width.saturating_sub(hash_w + added_w + time_w + heart_w);
        let track_w = rest * 2 / 5;
        let artist_w = rest / 4;
        let album_w = rest.saturating_sub(track_w + artist_w);
        let x0 = area.x;
        let x_track = x0 + hash_w;
        let x_artist = x_track + track_w;
        let x_album = x_artist + artist_w;
        let x_added = x_album + album_w;
        let x_time = x_added + added_w;
        let x_heart = x_time + time_w;

        let arrow = if self.sort_asc { "▲" } else { "▼" };
        let h_hash = if !show_added && self.sort_by == LibrarySortBy::Default {
            format!("#{arrow}")
        } else {
            String::from("#")
        };
        let h_track = if self.sort_by == LibrarySortBy::Title {
            format!("{} {arrow}", self.language.col_track())
        } else {
            String::from(self.language.col_track())
        };
        let h_artist = if self.sort_by == LibrarySortBy::Artist {
            format!("{} {arrow}", self.language.col_artist())
        } else {
            String::from(self.language.col_artist())
        };
        let h_album = if self.sort_by == LibrarySortBy::Album {
            format!("{} {arrow}", self.language.col_album())
        } else {
            String::from(self.language.col_album())
        };
        let h_added = if self.sort_by == LibrarySortBy::Default {
            format!("{} {arrow}", self.language.col_added())
        } else {
            String::from(self.language.col_added())
        };

        {
            let y = row_start;
            if y < row_end && y < area.bottom() {
                self.draw_header_cell(buf, area, x0, y, &h_hash, hash_w.saturating_sub(1) as usize);
                self.draw_header_cell(
                    buf,
                    area,
                    x_track,
                    y,
                    &h_track,
                    track_w.saturating_sub(1) as usize,
                );
                self.draw_header_cell(
                    buf,
                    area,
                    x_artist,
                    y,
                    &h_artist,
                    artist_w.saturating_sub(1) as usize,
                );
                self.draw_header_cell(
                    buf,
                    area,
                    x_album,
                    y,
                    &h_album,
                    album_w.saturating_sub(1) as usize,
                );
                if show_added {
                    self.draw_header_cell(
                        buf,
                        area,
                        x_added,
                        y,
                        &h_added,
                        added_w.saturating_sub(1) as usize,
                    );
                }
                self.draw_header_cell(
                    buf,
                    area,
                    x_time,
                    y,
                    self.language.col_time(),
                    time_w.saturating_sub(1) as usize,
                );
                self.draw_header_cell(buf, area, x_heart, y, "♥", heart_w as usize);
            }
        }

        if let Some(entry) = self.playlists.get(self.selected_playlist) {
            let max_rows = row_end.saturating_sub(row_start + 1) as usize;
            if max_rows == 0 || entry.tracks.is_empty() {
                return;
            }
            let scroll_offset = if self.selected_track >= max_rows {
                self.selected_track + 1 - max_rows
            } else {
                0
            };

            for row_idx in 0..max_rows {
                let i = scroll_offset + row_idx;
                let y = row_start + 1 + row_idx as u16;
                if y >= row_end || y >= area.bottom() || i >= entry.tracks.len() {
                    break;
                }
                let track = &entry.tracks[i];
                let sel = self.selected_track == i;
                let num = format!("{:<4}", i + 1);
                self.draw_row_cell(
                    buf,
                    area,
                    Position { x: x0, y },
                    &num,
                    hash_w.saturating_sub(1) as usize,
                    sel,
                );
                self.draw_row_cell(
                    buf,
                    area,
                    Position { x: x_track, y },
                    &track.track,
                    track_w.saturating_sub(1) as usize,
                    sel,
                );
                self.draw_row_cell(
                    buf,
                    area,
                    Position { x: x_artist, y },
                    &track.artist,
                    artist_w.saturating_sub(1) as usize,
                    sel,
                );
                self.draw_row_cell(
                    buf,
                    area,
                    Position { x: x_album, y },
                    &track.album,
                    album_w.saturating_sub(1) as usize,
                    sel,
                );
                if show_added {
                    let added_str = if track.added.is_empty() {
                        "—"
                    } else {
                        track.added.as_str()
                    };
                    self.draw_row_cell(
                        buf,
                        area,
                        Position { x: x_added, y },
                        added_str,
                        added_w.saturating_sub(1) as usize,
                        sel,
                    );
                }
                self.draw_row_cell(
                    buf,
                    area,
                    Position { x: x_time, y },
                    &track.time,
                    time_w.saturating_sub(1) as usize,
                    sel,
                );
                if track.favorite && x_heart < area.right() && y < area.bottom() {
                    let style = if sel {
                        Style::default()
                            .fg(theme::color_from_hex(theme::GRAD_START))
                            .bold()
                    } else {
                        Style::default().fg(theme::color_from_hex(theme::TEXT_PRIMARY))
                    };
                    buf.set_string(x_heart, y, "♥", style);
                }
            }
        }
    }

    fn draw_header_cell(
        &self,
        buf: &mut Buffer,
        area: Rect,
        x: u16,
        y: u16,
        header: &str,
        max_width: usize,
    ) {
        if x >= area.right() || y >= area.bottom() {
            return;
        }
        let style = Style::default()
            .fg(theme::color_from_hex(theme::TEXT_SECONDARY))
            .bold();
        buf.set_string(x, y, Self::truncate(header, max_width), style);
    }

    fn draw_row_cell(
        &self,
        buf: &mut Buffer,
        area: Rect,
        pos: Position,
        text: &str,
        max_width: usize,
        selected: bool,
    ) {
        if pos.x >= area.right() || pos.y >= area.bottom() {
            return;
        }
        let style = if selected && self.focus == LibraryFocus::Tracks {
            Style::default()
                .fg(theme::color_from_hex(theme::GRAD_START))
                .bold()
        } else if selected {
            Style::default()
                .fg(theme::color_from_hex(theme::GRAD_END))
                .bold()
        } else {
            Style::default().fg(theme::color_from_hex(theme::TEXT_PRIMARY))
        };
        buf.set_string(pos.x, pos.y, Self::truncate(text, max_width), style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn make_library() -> Library {
        Library::new()
    }

    fn render(screen: &Library, width: u16, height: u16) -> Terminal<TestBackend> {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| {
                frame.render_widget(screen, frame.area());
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

    #[test]
    fn renders_in_normal_size() {
        let screen = make_library();
        let terminal = render(&screen, 120, 40);
        assert!(row_has(&terminal, 0, "LIBRARY"));
        assert!(row_has(&terminal, 1, "PLAYLISTS"));
        assert!(row_has(&terminal, 2, "My Mix"));
        assert!(row_has(&terminal, 3, "Favorites"));
        assert!(row_has(&terminal, 4, "Chill"));
        assert!(row_has(&terminal, 1, "TRACK"));
        assert!(row_has(&terminal, 1, "ADDED ▲"));
        assert!(row_has(&terminal, 2, "Bohemian Rhapsody"));
        assert!(row_has(&terminal, 2, "2025-11-04"));
        assert!(row_has(&terminal, 39, "[a] Add to playlist"));
        assert!(row_has(&terminal, 39, "[o/r] Sort"));
    }

    #[test]
    fn toggle_focus_and_sort_work() {
        let mut screen = make_library();
        assert_eq!(screen.focus, LibraryFocus::Tracks);
        screen.toggle_focus();
        assert_eq!(screen.focus, LibraryFocus::Playlists);
        screen.cycle_sort_by();
        assert_eq!(screen.sort_by, LibrarySortBy::Title);
        screen.toggle_sort_direction();
        assert!(!screen.sort_asc);

        let terminal = render(&screen, 120, 40);
        assert!(row_has(&terminal, 0, "Focus: Playlists"));
        assert!(row_has(&terminal, 0, "Title ▼"));
    }

    #[test]
    fn choose_modal_renders_over_background_screen() {
        let mut screen = make_library();
        screen.show_choose_modal = true;
        let terminal = render(&screen, 120, 40);
        assert!(row_has(&terminal, 0, "LIBRARY"));
        assert!((10..30).any(|y| row_has(&terminal, y, "CHOOSE PLAYLIST")));
        assert!((10..30).any(|y| row_has(&terminal, y, "My Mix")));
    }

    #[test]
    fn renders_in_narrow_size() {
        let screen = make_library();
        let terminal = render(&screen, 40, 12);
        assert!(row_has(&terminal, 0, "LIBRARY"));
        assert!(row_has(&terminal, 1, "My Mix"));
        assert!(row_has(&terminal, 11, "[a] Add"));
    }

    #[test]
    fn tiny_area_does_not_panic() {
        let screen = make_library();
        let terminal = render(&screen, 15, 8);
        assert!(row_has(&terminal, 0, "LIBRARY"));
    }
}
