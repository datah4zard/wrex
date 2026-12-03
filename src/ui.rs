use ratatui::{
    buffer::Buffer,
    layout::{Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph, Tabs, Widget, Wrap},
};

use crate::app::App;
use crate::app::Workspace;

fn byte_to_hex(byte: u8) -> String {
    format!("{:02X}", byte)
}

impl Widget for &mut App {
    /// Renders the user interface widgets.
    fn render(self, area: Rect, buf: &mut Buffer) {
        for (i, workspace) in self.workspaces.iter_mut().enumerate() {
            if Some(i) == self.active_workspace {
                workspace.render(area, buf);
            }
        }

        let tabs = Tabs::new(
            self.workspaces
                .iter()
                .map(|w| w.filename.to_string_lossy())
                .collect::<Vec<_>>(),
        )
        .select(self.active_workspace)
        .block(Block::default().borders(ratatui::widgets::Borders::NONE))
        .highlight_style(ratatui::style::Style::default().bg(Color::Yellow));

        let tabs_area = Rect {
            height: area.height.min(1),
            ..area.inner(Margin::new(1, 0))
        };
        tabs.render(tabs_area, buf);
    }
}

impl Widget for &mut Workspace {
    /// Renders the workspace.
    fn render(self, area: Rect, buf: &mut Buffer) {
        let mut block = Block::bordered()
            .padding(Padding::horizontal(1))
            .border_type(BorderType::Rounded);

        if let Some(row) = self.cursor.checked_div(self.bytes_per_line) {
            block = block
                .title_alignment(ratatui::layout::Alignment::Right)
                .title_bottom(format!("({}, {})", row, self.cursor % self.bytes_per_line));
        }

        let available = block.inner(area);
        block.render(area, buf);
        let mut available_width = available.width as usize;
        if available_width == 0 {
            return;
        }

        let file_size = self.contents.len();

        // number of hex characters needed to represent the file size
        // with padding and spacing included
        // TODO calc once and cache
        let num_hex_chars = format!("{:X}", file_size).len();
        available_width = available_width.saturating_sub(num_hex_chars + 2); // account for ": " after hex
        if available_width == 0 {
            return;
        }

        self.bytes_per_line = (available_width + 1) / 3;
        if self.bytes_per_line == 0 {
            return;
        }

        let lines = self
            .contents
            .chunks(self.bytes_per_line)
            .collect::<Vec<_>>();

        let text = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let addr = format!(
                    "{:0width$X}: ",
                    i * self.bytes_per_line,
                    width = num_hex_chars
                );
                let addr_span = Span::styled(addr, Style::default().fg(Color::Yellow));
                let mut spans = vec![addr_span];

                for (j, b) in line.iter().enumerate() {
                    if j > 0 {
                        spans.push(Span::raw(" "));
                    }

                    let span = if self.cursor == i * self.bytes_per_line + j {
                        Span::styled(byte_to_hex(*b), Style::default().bg(Color::Blue))
                    } else {
                        Span::from(byte_to_hex(*b))
                    };

                    spans.push(span);
                }

                Line::from(spans)
            })
            .collect::<Vec<_>>();

        let paragraph = Paragraph::new(text)
            .wrap(Wrap { trim: true })
            .fg(Color::Cyan)
            .bg(Color::Black);

        paragraph.render(available, buf);
    }
}
