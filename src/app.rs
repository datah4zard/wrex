use std::path::PathBuf;

use crate::event::{AppEvent, Event, EventHandler};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::DefaultTerminal;
use tokio::fs::File;

/// Workspace.
#[derive(Debug)]
pub struct Workspace {
    /// Number of bytes per line.
    pub bytes_per_line: usize,
    /// Path of the edited file.
    pub filename: PathBuf,
    /// Opened file.
    pub file: File,
    /// Opened file contents.
    pub contents: Vec<u8>,
    /// Cursor position within the workspace.
    pub cursor: usize,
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
        let contents = tokio::fs::read(&filename).await?;
        let workspace = Workspace {
            filename,
            file,
            contents,
            cursor: 0,
            bytes_per_line: 0,
        };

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
                Event::Tick => self.tick(),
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
                            workspace.cursor = workspace.cursor.saturating_add(1);
                            if workspace.cursor >= workspace.contents.len() {
                                workspace.cursor = workspace.contents.len().saturating_sub(1);
                            }
                        }
                    }
                    AppEvent::PreviousByte => {
                        if let Some(active) = self.active_workspace {
                            let cursor = &mut self.workspaces[active].cursor;
                            *cursor = cursor.saturating_sub(1);
                        }
                    }
                    AppEvent::NextRow => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            workspace.cursor =
                                workspace.cursor.saturating_add(workspace.bytes_per_line);
                            if workspace.cursor >= workspace.contents.len() {
                                workspace.cursor = workspace.contents.len().saturating_sub(1);
                            }
                        }
                    }
                    AppEvent::PreviousRow => {
                        if let Some(active) = self.active_workspace {
                            let workspace = &mut self.workspaces[active];
                            workspace.cursor =
                                workspace.cursor.saturating_sub(workspace.bytes_per_line);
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
            KeyCode::Right => self.events.send(AppEvent::NextByte),
            KeyCode::Left => self.events.send(AppEvent::PreviousByte),
            KeyCode::Down => self.events.send(AppEvent::NextRow),
            KeyCode::Up => self.events.send(AppEvent::PreviousRow),
            _ => {}
        }
        Ok(())
    }

    /// Handles the tick event of the terminal.
    ///
    /// The tick event is where you can update the state of your application with any logic that
    /// needs to be updated at a fixed frame rate. E.g. polling a server, updating an animation.
    pub fn tick(&self) {}

    /// Set running to false to quit the application.
    pub fn quit(&mut self) {
        self.running = false;
    }
}
