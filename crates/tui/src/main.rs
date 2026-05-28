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

fn main() -> io::Result<()> {
    ratatui::run(|terminal| App::default().run(terminal))
}

#[derive(Debug, Default)]
pub struct App {
    input: String,
    results: Vec<(i64, f64, String)>,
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
            .map(|(_, _, cmd)| ListItem::new(cmd.as_str()))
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
            KeyCode::Char(c) => self.input.push(c),
            KeyCode::Char('u') if key_event.modifiers == KeyModifiers::CONTROL => {
                self.input.clear();
            }
            KeyCode::Tab => {
                if let Some(selected) = self.list_state.selected() {
                    if let Some((_, _, cmd)) = self.results.get(selected) {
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

    fn do_query(&mut self) -> Result<Vec<(i64, f64, String)>, Box<dyn std::error::Error>> {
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

        let mut stmt = db.prepare(
            "SELECT v.rowid, v.distance, h.command
             FROM vec_commands_history v
             JOIN commands_history h ON h.rowid = v.rowid
             WHERE v.embedding MATCH ?
             AND k = 20
             ORDER BY v.distance ASC
             LIMIT 20",
        )?;

        let rows = stmt.query_map([bytes], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, f64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;

        Ok(rows.filter_map(|r| r.ok()).collect())
    }
}

impl Widget for &mut App {
    fn render(self, _area: Rect, _buf: &mut Buffer) {}
}
