use std::{
    collections::{BTreeMap, VecDeque},
    fs::{File, Metadata, OpenOptions},
    io::{Read as _, Seek as _, SeekFrom},
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::event::{AppEvent, Event, EventHandler};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use positioned_io::WriteAt;
use ratatui::DefaultTerminal;

const PAGE_SIZE: usize = 4096;

/// Page.
#[derive(Debug)]
struct Page {
    /// Content buffer.
    data: [u8; PAGE_SIZE],
    /// Edits applied to the page (offset within the page -> slice of edited bytes).
    edits: BTreeMap<usize, u8>,
}

impl Page {
    fn dirty(&self) -> bool {
        !self.edits.is_empty()
    }

    fn save_edits(&mut self) {
        // TODO write to file
        for (&offset, &byte) in &self.edits {
            self.data[offset] = byte;
        }
        self.edits.clear();
    }

    fn contents_with_edits(&self) -> [u8; PAGE_SIZE] {
        let mut result = self.data;
        for (&offset, &byte) in &self.edits {
            result[offset] = byte;
        }
        result
    }
}

/// View.
#[derive(Debug)]
pub struct View {
    /// Number of bytes per line.
    pub width: usize,
    /// Number of lines visible in the view.
    pub height: usize,
    /// Offset of the view in the file.
    pub offset: usize,
}

impl View {
    /// Returns the number of visible bytes in the view.
    pub fn num_visible_bytes(&self) -> usize {
        self.width * self.height
    }

    fn start(&self) -> usize {
        self.offset
    }

    fn end(&self) -> usize {
        self.offset + self.num_visible_bytes()
    }
}

/// Action.
#[derive(Debug, Clone)]
pub enum Action {
    ChangeByte(usize, u8, u8),
}

/// Workspace.
#[derive(Debug)]
pub struct Workspace {
    /// Path of the edited file.
    pub filename: PathBuf,
    /// Metadata of the edited file at open.
    pub metadata: Metadata,
    /// Opened file.
    pub file: File,
    /// Loaded pages.
    pages: BTreeMap<usize, Page>,
    /// Cursor position within the file.
    pub cursor: usize,
    /// View of the file.
    pub view: Option<View>,
    /// Action history.
    pub actions: Vec<Action>,
    /// Time of last edit.
    last_edit: Option<Instant>,
}

impl Workspace {
    pub fn file_len(&self) -> usize {
        self.metadata.len() as usize
    }

    pub fn num_loaded_pages(&self) -> usize {
        self.pages.len()
    }

    fn load_page(&mut self, page_idx: usize) -> &Page {
        let file_len = self.file_len();
        let file = &mut self.file;
        self.pages.entry(page_idx).or_insert_with(|| {
            let page_offset = page_idx * PAGE_SIZE;
            file.seek(SeekFrom::Start(page_offset as u64)).unwrap();

            let mut data = [0; PAGE_SIZE];
            if page_offset + PAGE_SIZE > file_len {
                file.read_exact(&mut data[..file_len - page_offset])
                    .unwrap();
            } else {
                file.read_exact(&mut data).unwrap();
            }

            Page {
                data,
                edits: BTreeMap::new(),
            }
        })
    }

    fn navigate_to(&mut self, offset: usize) {
        let file_len = self.file_len();
        if let Some(view) = &mut self.view {
            while offset < view.start() {
                view.offset = view.offset.saturating_sub(view.width);
            }

            while offset >= view.end() {
                view.offset += view.width;
                if view.offset >= file_len {
                    view.offset = file_len.saturating_sub(1);
                }
            }

            // Evict any pages that are not visible in the current view
            let view_start = self.view_offset();
            let view_end = self.view_offset() + self.view_size();
            self.pages.retain(|&pg_idx, pg| {
                pg.dirty() || {
                    let pg_start = pg_idx * PAGE_SIZE;
                    let pg_end = (pg_idx + 1) * PAGE_SIZE;
                    view_start < pg_end && pg_start < view_end
                }
            });
        }

        self.cursor = offset;
        self.last_edit = None;
    }

    fn contents(&mut self) -> (usize, usize, VecDeque<u8>) {
        let first_visible_byte = self.view_offset();
        let mut last_visible_byte = self.view_offset() + self.view_size() - 1;
        if last_visible_byte >= self.file_len() {
            last_visible_byte = self.file_len().saturating_sub(1);
        }

        let first_page_idx = first_visible_byte / PAGE_SIZE;
        let last_page_idx = last_visible_byte / PAGE_SIZE;

        let mut bytes = VecDeque::with_capacity((last_page_idx - first_page_idx + 1) * PAGE_SIZE);
        for page_idx in first_page_idx..=last_page_idx {
            let page = match self.pages.get(&page_idx) {
                Some(pg) => pg,
                None => self.load_page(page_idx),
            };

            bytes.extend(page.data.iter());
            if page_idx == last_page_idx {
                let last_page_bytes = last_visible_byte % PAGE_SIZE + 1;
                bytes.truncate(bytes.len() - (PAGE_SIZE - last_page_bytes));
            }
        }

        (first_page_idx, last_page_idx, bytes)
    }

    pub fn visible_bytes(&mut self) -> Vec<u8> {
        let (first_page_idx, _, mut contents) = self.contents();
        let page_offset = first_page_idx * PAGE_SIZE;
        let skip = (self.view_offset() - page_offset).min(contents.len());
        contents.drain(..skip);

        if page_offset + contents.len() > self.file_len() {
            contents.truncate(self.file_len() - page_offset);
        } else {
            contents.truncate(self.view_size());
        }

        Vec::from(contents)
    }

    pub fn visible_edits(&mut self) -> BTreeMap<usize, u8> {
        let (first_page_idx, last_page_idx, _) = self.contents();
        let mut edits = BTreeMap::new();
        for page_idx in first_page_idx..=last_page_idx {
            if let Some(page) = self.pages.get(&page_idx) {
                for (&offset, byte) in &page.edits {
                    edits.insert(page_idx * PAGE_SIZE + offset, *byte);
                }
            }
        }

        edits
    }

    pub fn bytes_per_line(&self) -> usize {
        self.view.as_ref().map_or(0, |v| v.width)
    }

    pub fn view_offset(&self) -> usize {
        self.view.as_ref().map_or(0, |v| v.offset)
    }

    pub fn view_size(&self) -> usize {
        self.view.as_ref().map_or(0, |v| v.width * v.height)
    }
}

/// Application.
#[derive(Debug)]
pub struct App {
    /// Currently active workspace index.
    pub active_workspace: Option<usize>,
    /// List of workspaces.
    pub workspaces: Vec<Workspace>,
    /// Is the application running?
    pub running: bool,
    /// Event handler.
    pub events: EventHandler,
}

impl Default for App {
    fn default() -> Self {
        Self {
            running: true,
            active_workspace: None,
            workspaces: Vec::new(),
            events: EventHandler::new(),
        }
    }
}

impl App {
    /// Constructs a new instance of [`App`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Opens a file, adding it as a new workspace.
    pub fn open_file(&mut self, filename: PathBuf, focus: bool) -> color_eyre::Result<()> {
        let file = OpenOptions::new().read(true).write(true).open(&filename)?;
        let metadata = std::fs::metadata(&filename)?;
        let mut workspace = Workspace {
            filename,
            metadata,
            file,
            cursor: 0,
            pages: BTreeMap::new(),
            view: None,
            actions: Vec::new(),
            last_edit: None,
        };

        workspace.navigate_to(0);
        self.workspaces.push(workspace);
        if focus || self.active_workspace.is_none() {
            self.active_workspace = Some(self.workspaces.len() - 1);
        }

        Ok(())
    }

    fn next_byte(&mut self) {
        if let Some(active) = self.active_workspace {
            let workspace = &mut self.workspaces[active];
            let mut target = workspace.cursor.saturating_add(1);
            if target >= workspace.file_len() {
                target = workspace.file_len().saturating_sub(1);
            }
            workspace.navigate_to(target);
        }
    }

    /// Run the application's main loop.
    pub async fn run(mut self, mut terminal: DefaultTerminal) -> color_eyre::Result<()> {
        while self.running {
            terminal.draw(|frame| frame.render_widget(&mut self, frame.area()))?;
            match self.events.next().await? {
                Event::Crossterm(event) => match event {
                    crossterm::event::Event::Key(key_event)
                        if key_event.kind == crossterm::event::KeyEventKind::Press =>
                    {
                        self.handle_key_events(key_event)?
                    }
                    _ => {}
                },
                Event::App(app_event) => match app_event {
                    AppEvent::Quit => self.quit(),
                    AppEvent::NextWorkspace => {
                        if let Some(active) = self.active_workspace {
                            self.active_workspace = Some((active + 1) % self.workspaces.len());
                        }
                    }
                    AppEvent::PreviousWorkspace => {
                        if let Some(active) = self.active_workspace {
                            self.active_workspace =
                                Some((active + self.workspaces.len() - 1) % self.workspaces.len());
                        }
                    }
                    AppEvent::NextByte => self.next_byte(),
                    AppEvent::PreviousByte => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let target = workspace.cursor.saturating_sub(1);
                            workspace.navigate_to(target);
                        }
                    }
                    AppEvent::NextRow => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let mut target =
                                workspace.cursor.saturating_add(workspace.bytes_per_line());
                            if target >= workspace.file_len() {
                                target = workspace.file_len().saturating_sub(1);
                            }
                            workspace.navigate_to(target);
                        }
                    }
                    AppEvent::PreviousRow => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let target =
                                workspace.cursor.saturating_sub(workspace.bytes_per_line());
                            workspace.navigate_to(target);
                        }
                    }
                    AppEvent::ShiftForward => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let file_len = workspace.file_len();
                            if let Some(view) = &mut workspace.view {
                                let initial_offset = view.offset;
                                view.offset += 1;
                                if view.offset >= file_len {
                                    view.offset = file_len.saturating_sub(1);
                                }

                                let diff = view.offset - initial_offset;
                                workspace.navigate_to(workspace.cursor.saturating_add(diff));
                            }
                        }
                    }
                    AppEvent::ShiftBackward => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            if let Some(view) = &mut workspace.view {
                                let initial_offset = view.offset;
                                view.offset = view.offset.saturating_sub(1);

                                let diff = initial_offset - view.offset;
                                workspace.navigate_to(workspace.cursor.saturating_sub(diff));
                            }
                        }
                    }
                    AppEvent::ShiftDown => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            if let Some(view) = &mut workspace.view {
                                let initial_offset = view.offset;
                                view.offset = view.offset.saturating_add(view.width);

                                let diff = view.offset - initial_offset;
                                workspace.navigate_to(workspace.cursor.saturating_add(diff));
                            }
                        }
                    }
                    AppEvent::ShiftUp => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            if let Some(view) = &mut workspace.view {
                                let initial_offset = view.offset;
                                view.offset = view.offset.saturating_sub(view.width);

                                let diff = initial_offset - view.offset;
                                workspace.navigate_to(workspace.cursor.saturating_sub(diff));
                            }
                        }
                    }
                    AppEvent::NextPage => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            if let Some(view) = &mut workspace.view {
                                let initial_offset = view.offset;
                                let new_offset =
                                    view.offset.saturating_add(view.num_visible_bytes());
                                let diff = new_offset - initial_offset;
                                let mut new_cursor = workspace.cursor.saturating_add(diff);
                                if new_cursor > workspace.file_len() {
                                    new_cursor = workspace.file_len();
                                }

                                workspace.navigate_to(new_cursor);
                                workspace.view.as_mut().unwrap().offset = new_offset;
                            }
                        }
                    }
                    AppEvent::PreviousPage => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            if let Some(view) = &mut workspace.view {
                                let initial_offset = view.offset;
                                let new_offset =
                                    view.offset.saturating_sub(view.num_visible_bytes());
                                let diff = initial_offset - new_offset;
                                let new_cursor = workspace.cursor.saturating_sub(diff);
                                workspace.navigate_to(new_cursor);
                                workspace.view.as_mut().unwrap().offset = new_offset;
                            }
                        }
                    }
                    AppEvent::Write(n) => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let cursor = workspace.cursor;
                            let cursor_page_idx = cursor / PAGE_SIZE;
                            let Some(pg) = workspace.pages.get_mut(&cursor_page_idx) else {
                                panic!("Page not found")
                            };

                            let offset_within_page = cursor % PAGE_SIZE;
                            let current_byte = pg.contents_with_edits()[offset_within_page];

                            let time_now = Instant::now();
                            let low_byte_edit = match workspace.last_edit {
                                None => false,
                                Some(last_edit_time) => {
                                    time_now.duration_since(last_edit_time) < Duration::from_secs(2)
                                }
                            };

                            let new_byte = if low_byte_edit {
                                (current_byte & 0xF0) | (n & 0x0F)
                            } else {
                                (current_byte & 0x0F) | (n << 4)
                            };

                            pg.edits.insert(offset_within_page, new_byte);
                            let action = Action::ChangeByte(cursor, current_byte, new_byte);
                            workspace.actions.push(action);
                            workspace.last_edit = Some(time_now);
                            if low_byte_edit {
                                self.next_byte();
                            }
                        }
                    }
                    AppEvent::Undo => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            if let Some(action) = workspace.actions.pop() {
                                match action {
                                    Action::ChangeByte(cursor, old_byte, _) => {
                                        let cursor_page_idx = cursor / PAGE_SIZE;
                                        if let Some(pg) = workspace.pages.get_mut(&cursor_page_idx)
                                        {
                                            let offset_within_page = cursor % PAGE_SIZE;
                                            if pg.data[offset_within_page] == old_byte {
                                                // no longer an edit
                                                pg.edits.remove(&offset_within_page);
                                            } else {
                                                pg.edits.insert(offset_within_page, old_byte);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    AppEvent::SaveEdits => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let file = &mut workspace.file;
                            for (pg_idx, pg) in workspace.pages.iter_mut() {
                                let write_offset = *pg_idx * PAGE_SIZE;
                                if let Err(e) =
                                    file.write_at(write_offset as u64, &pg.contents_with_edits())
                                {
                                    todo!("error handling {}", e);
                                } else {
                                    pg.save_edits();
                                }
                            }
                            workspace.actions.clear();
                        }
                    }
                },
            }
        }
        Ok(())
    }

    /// Handles the key events and updates the state of [`App`].
    pub fn handle_key_events(&mut self, key_event: KeyEvent) -> color_eyre::Result<()> {
        match key_event.code {
            KeyCode::Esc | KeyCode::Char('q') => self.events.send(AppEvent::Quit),
            KeyCode::Char('c' | 'C') if key_event.modifiers == KeyModifiers::CONTROL => {
                self.events.send(AppEvent::Quit)
            }
            KeyCode::Tab => self.events.send(AppEvent::NextWorkspace),
            KeyCode::BackTab => self.events.send(AppEvent::PreviousWorkspace),
            KeyCode::Right if key_event.modifiers == KeyModifiers::SHIFT => {
                self.events.send(AppEvent::ShiftForward)
            }
            KeyCode::Left if key_event.modifiers == KeyModifiers::SHIFT => {
                self.events.send(AppEvent::ShiftBackward)
            }
            KeyCode::Down if key_event.modifiers == KeyModifiers::SHIFT => {
                self.events.send(AppEvent::ShiftDown)
            }
            KeyCode::Up if key_event.modifiers == KeyModifiers::SHIFT => {
                self.events.send(AppEvent::ShiftUp)
            }
            KeyCode::Char('u' | 'U') => self.events.send(AppEvent::Undo),
            KeyCode::Char('w' | 'W') => self.events.send(AppEvent::SaveEdits),
            KeyCode::Char(x) if x.is_ascii_hexdigit() => {
                let nibble = x.to_digit(16).unwrap() as u8;
                self.events.send(AppEvent::Write(nibble));
            }
            KeyCode::Right => self.events.send(AppEvent::NextByte),
            KeyCode::Left => self.events.send(AppEvent::PreviousByte),
            KeyCode::Down => self.events.send(AppEvent::NextRow),
            KeyCode::Up => self.events.send(AppEvent::PreviousRow),
            KeyCode::PageDown => self.events.send(AppEvent::NextPage),
            KeyCode::PageUp => self.events.send(AppEvent::PreviousPage),
            _ => {}
        }
        Ok(())
    }

    /// Set running to false to quit the application.
    pub fn quit(&mut self) {
        self.running = false;
    }
}
