use std::io;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    DefaultTerminal, Frame,
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::Stylize,
    symbols::border,
    text::Line,
    widgets::{Block, List, ListItem, ListState, Paragraph, StatefulWidget, Widget},
};

use fastembed::{EmbeddingModel, InitOptions, TextEmbedding};
use rusqlite::{Connection, Result, ffi::sqlite3_auto_extension};
use sqlite_vec::sqlite3_vec_init;
use zerocopy::IntoBytes;

const DB_NAME: &str = "clinls.db";

struct SearchParams {
    k: i64,
    rrf_k: f64,
    weight_fts: f64,
    weight_vec: f64,
}

impl Default for SearchParams {
    fn default() -> Self {
        Self {
            k: 20,
            rrf_k: 30.0,
            weight_fts: 0.3,
            weight_vec: 2.0,
        }
    }
}

fn main() -> io::Result<()> {
    ratatui::run(|terminal| App::default().run(terminal))
}

#[derive(Debug, Default)]
pub struct App {
    input: String,
    results: Vec<String>,
    list_state: ListState,
    exit: bool,
    error: Option<String>,
}

impl App {
    pub fn run(&mut self, terminal: &mut DefaultTerminal) -> io::Result<()> {
        while !self.exit {
            terminal.draw(|frame| self.draw(frame))?;
            self.handle_events()?;
        }
        Ok(())
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        let buf = frame.buffer_mut();

        let layout = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Min(0)])
            .split(area);

        let input_block = Block::bordered()
            .title(Line::from(" Find That Command ".bold()).centered())
            .border_set(border::THICK);

        let mut input_lines = vec![Line::from(vec![
            "Search: ".into(),
            self.input.as_str().yellow(),
        ])];
        if let Some(err) = &self.error {
            input_lines.push(Line::from(err.as_str()).red());
        }

        Paragraph::new(input_lines)
            .block(input_block)
            .render(layout[0], buf);

        let instructions = Line::from(vec![
            " Search ".into(),
            "<Enter>".blue().bold(),
            " Copy ".into(),
            "<Tab>".blue().bold(),
            " Navigate ".into(),
            "<↑↓>".blue().bold(),
            " Clear ".into(),
            "<C-u>".blue().bold(),
            " Quit ".into(),
            "<Esc> ".blue().bold(),
        ]);

        let results_block = Block::bordered()
            .title(Line::from(" Results ").centered())
            .title_bottom(instructions.centered())
            .border_set(border::THICK);

        let items: Vec<ListItem> = self
            .results
            .iter()
            .map(|cmd| ListItem::new(cmd.as_str()))
            .collect();

        let list = List::new(items)
            .block(results_block)
            .highlight_symbol(">> ")
            .highlight_style(ratatui::style::Style::default().yellow().bold());

        StatefulWidget::render(list, layout[1], buf, &mut self.list_state);
    }

    fn handle_events(&mut self) -> io::Result<()> {
        match event::read()? {
            Event::Key(key_event) if key_event.kind == KeyEventKind::Press => {
                self.handle_key_event(key_event)
            }
            _ => {}
        };
        Ok(())
    }

    fn handle_key_event(&mut self, key_event: KeyEvent) {
        match key_event.code {
            KeyCode::Up => self.list_state.select_previous(),
            KeyCode::Down => self.list_state.select_next(),
            KeyCode::Esc => self.exit = true,
            KeyCode::Char('u') if key_event.modifiers == KeyModifiers::CONTROL => {
                self.input.clear();
            }
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Tab => {
                if let Some(selected) = self.list_state.selected() {
                    if let Some(cmd) = self.results.get(selected) {
                        let mut clipboard =
                            arboard::Clipboard::new().expect("could not open clipboard");
                        clipboard.set_text(cmd.clone()).expect("could not copy");
                    }
                }
            }
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Enter => self.query(),
            _ => {}
        }
    }

    fn query(&mut self) {
        match self.do_query() {
            Ok(results) => {
                self.results = results;
                self.list_state = ListState::default();
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    fn do_query(&mut self) -> Result<Vec<String>, Box<dyn std::error::Error>> {
        unsafe {
            sqlite3_auto_extension(Some(std::mem::transmute(sqlite3_vec_init as *const ())));
        }

        let db_dir = dirs::home_dir()
            .expect("could not find home dir")
            .join(DB_NAME);

        let db = Connection::open(db_dir)?;

        let cache_dir = dirs::home_dir()
            .expect("could not find home dir")
            .join(".cache/fastembed");

        let mut model = TextEmbedding::try_new(
            InitOptions::new(EmbeddingModel::AllMiniLML6V2).with_cache_dir(cache_dir),
        )
        .expect("could not load model");

        let embedding = model
            .embed(vec![self.input.clone()], None)
            .expect("Could not embed");
        let bytes = embedding[0].as_bytes();

        let params = SearchParams::default();

        let mut stmt = db.prepare(
            "WITH vec_matches AS (
                SELECT
                    rowid,
                    row_number() OVER (ORDER BY distance) AS rank_number,
                    distance
                FROM vec_commands_history
                WHERE embedding MATCH :embedding
                AND k = :k
            ),
            fts_matches AS (
                SELECT
                    rowid,
                    row_number() OVER (ORDER BY rank) AS rank_number,
                    rank AS score
                FROM fts_commands_history
                WHERE command MATCH :query
                LIMIT :k
            ),
            final AS (
                SELECT
                    h.command,
                    (
                        coalesce(1.0 / (:rrf_k + fts_matches.rank_number), 0.0) * :weight_fts +
                        coalesce(1.0 / (:rrf_k + vec_matches.rank_number), 0.0) * :weight_vec
                    ) AS combined_rank
                FROM fts_matches
                FULL OUTER JOIN vec_matches ON vec_matches.rowid = fts_matches.rowid
                JOIN commands_history h ON h.rowid = coalesce(fts_matches.rowid, vec_matches.rowid)
                ORDER BY combined_rank DESC
            )
            SELECT * FROM final",
        )?;

        let rows = stmt.query_map(
            rusqlite::named_params! {
                ":embedding": bytes,
                ":k": params.k,
                ":query": self.input.as_str(),
                ":rrf_k": params.rrf_k,
                ":weight_fts": params.weight_fts,
                ":weight_vec": params.weight_vec,
            },
            |row| row.get::<_, String>(0),
        )?;

        Ok(rows.filter_map(|r| r.ok()).collect())
    }
}

impl Widget for &mut App {
    fn render(self, _area: Rect, _buf: &mut Buffer) {}
}
