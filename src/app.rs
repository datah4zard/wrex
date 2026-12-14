use std::{fs::Metadata, io::SeekFrom, path::PathBuf};

use crate::event::{AppEvent, Event, EventHandler};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::DefaultTerminal;
use tokio::{
    fs::File,
    io::{AsyncReadExt as _, AsyncSeekExt as _},
};

const BUFFER_SIZE: usize = 4096;

/// Buffer.
#[derive(Debug)]
struct Buffer {
    /// Content buffer offset within the file.
    offset: usize,
    /// Content buffer.
    data: [u8; BUFFER_SIZE],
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

/// Workspace.
#[derive(Debug)]
pub struct Workspace {
    /// Path of the edited file.
    pub filename: PathBuf,
    /// Metadata of the edited file at open.
    pub metadata: Metadata,
    /// Opened file.
    pub file: File,
    /// Content buffer.
    buffer: Option<Buffer>,
    /// Cursor position within the file.
    pub cursor: usize,
    /// View of the file.
    pub view: Option<View>,
}

impl Workspace {
    pub fn file_len(&self) -> usize {
        self.metadata.len() as usize
    }

    async fn navigate_to(&mut self, offset: usize) {
        let buffer_offset = offset.saturating_sub(offset % BUFFER_SIZE);
        if self
            .buffer
            .as_ref()
            .is_none_or(|buf| buf.offset != buffer_offset)
        {
            self.file
                .seek(SeekFrom::Start(buffer_offset as u64))
                .await
                .unwrap();

            let len = self.file_len();
            let mut data = [0; BUFFER_SIZE];
            if buffer_offset + BUFFER_SIZE > len {
                self.file
                    .read_exact(&mut data[..len - buffer_offset])
                    .await
                    .unwrap();
            } else {
                self.file.read_exact(&mut data).await.unwrap();
            }

            self.buffer = Some(Buffer {
                offset: buffer_offset,
                data,
            });

            // TEMP: set the view offset to the start of the buffer until we have multi-buffer
            if let Some(view) = &mut self.view {
                view.offset = buffer_offset;
            }
        }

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
        }

        self.cursor = offset;
    }

    pub fn contents(&self) -> (usize, &[u8]) {
        let buffer = self.buffer.as_ref().unwrap();
        let offset = buffer.offset;
        let data = if offset + BUFFER_SIZE > self.file_len() {
            &buffer.data[..self.file_len() - offset]
        } else {
            &buffer.data
        };

        (offset, data)
    }

    pub fn bytes_per_line(&self) -> usize {
        self.view.as_ref().map_or(0, |v| v.width)
    }

    pub fn view_offset(&self) -> usize {
        self.view.as_ref().map_or(0, |v| v.offset)
    }

    /// Returns the bytes of the buffer covered by the view.
    pub fn visible_bytes(&self) -> &[u8] {
        let Some(view) = &self.view else {
            return &[];
        };

        let (buffer_offset, buffer) = self.contents();
        let start = view.offset - buffer_offset;
        let end = (start + view.num_visible_bytes()).min(buffer.len());
        &buffer[start..end]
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
    pub async fn open_file(&mut self, filename: PathBuf, focus: bool) -> color_eyre::Result<()> {
        let file = File::open(&filename).await?;
        let metadata = tokio::fs::metadata(&filename).await?;
        let mut workspace = Workspace {
            filename,
            metadata,
            file,
            cursor: 0,
            buffer: None,
            view: None,
        };

        workspace.navigate_to(0).await;
        self.workspaces.push(workspace);
        if focus || self.active_workspace.is_none() {
            self.active_workspace = Some(self.workspaces.len() - 1);
        }

        Ok(())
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
                    AppEvent::NextByte => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let mut target = workspace.cursor.saturating_add(1);
                            if target >= workspace.file_len() {
                                target = workspace.file_len().saturating_sub(1);
                            }
                            workspace.navigate_to(target).await;
                        }
                    }
                    AppEvent::PreviousByte => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let target = workspace.cursor.saturating_sub(1);
                            workspace.navigate_to(target).await;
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
                            workspace.navigate_to(target).await;
                        }
                    }
                    AppEvent::PreviousRow => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            let target =
                                workspace.cursor.saturating_sub(workspace.bytes_per_line());
                            workspace.navigate_to(target).await;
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
                                workspace
                                    .navigate_to(workspace.cursor.saturating_add(diff))
                                    .await;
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
                                workspace
                                    .navigate_to(workspace.cursor.saturating_sub(diff))
                                    .await;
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
                                workspace
                                    .navigate_to(workspace.cursor.saturating_add(diff))
                                    .await;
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
                                workspace
                                    .navigate_to(workspace.cursor.saturating_sub(diff))
                                    .await;
                            }
                        }
                    }
                    AppEvent::NextPage => todo!(),
                    AppEvent::PreviousPage => todo!(),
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
