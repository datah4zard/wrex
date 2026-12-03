use ratatui::{
    buffer::Buffer,
    layout::{Constraint::Fill, Layout, Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span},
    widgets::{Block, BorderType, Padding, Paragraph, Tabs, Widget, Wrap},
};

use crate::app::App;
use crate::app::Workspace;

fn byte_to_color(byte: u8) -> Color {
    match byte {
        0x00 => Color::DarkGray,
        0xFF => Color::White,
        b => {
            let c = b as char;
            if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() {
                Color::LightBlue
            } else if c.is_ascii_control() {
                Color::LightRed
            } else if c.is_ascii_whitespace() {
                Color::LightGreen
            } else {
                Color::LightYellow
            }
        }
    }
}

fn byte_to_hex(byte: u8) -> String {
    format!("{:02X}", byte)
}

fn byte_to_char(byte: u8) -> String {
    let c = byte as char;
    if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() {
        c.to_string()
    } else if c.is_ascii_whitespace() && !c.is_ascii_control() {
        String::from(" ")
    } else {
        String::from(".")
    }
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
        let layout = Layout::horizontal([Fill(33), Fill(12)]);
        let [hex_area, ascii_area] = layout.areas(area);
        render_hex(self, hex_area, buf);
        render_ascii(self, ascii_area, buf);
    }
}

fn render_hex(ws: &mut Workspace, area: Rect, buf: &mut Buffer) {
    let block = Block::bordered()
        .padding(Padding::horizontal(1))
        .border_type(BorderType::Rounded);

    let available = block.inner(area);
    block.render(area, buf);
    let mut available_width = available.width as usize;
    if available_width == 0 {
        return;
    }

    let file_size = ws.contents.len();

    // number of hex characters needed to represent the file size
    // with padding and spacing included
    // TODO calc once and cache
    let num_hex_chars = format!("{:X}", file_size).len();
    available_width = available_width.saturating_sub(num_hex_chars + 2); // account for ": " after hex
    if available_width == 0 {
        return;
    }

    ws.bytes_per_line = (available_width + 1) / 3;
    if ws.bytes_per_line == 0 {
        return;
    }

    let lines = ws.contents.chunks(ws.bytes_per_line).collect::<Vec<_>>();
    let text = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let addr = format!(
                "{:0width$X}: ",
                i * ws.bytes_per_line,
                width = num_hex_chars
            );

            let addr_span = Span::styled(addr, Style::default().fg(Color::Yellow));
            let mut spans = vec![addr_span];

            for (j, &b) in line.iter().enumerate() {
                if j > 0 {
                    spans.push(Span::raw(" "));
                }

                let rep = byte_to_hex(b);
                let color = byte_to_color(b);
                let span = if ws.cursor == i * ws.bytes_per_line + j {
                    Span::styled(rep, Style::default().bg(color).fg(Color::Black).bold())
                } else {
                    Span::styled(rep, Style::default().fg(color))
                };

                spans.push(span);
            }

            Line::from(spans)
        })
        .collect::<Vec<_>>();

    let paragraph = Paragraph::new(text)
        .wrap(Wrap { trim: true })
        .bg(Color::Black);

    paragraph.render(available, buf);
}

fn render_ascii(ws: &mut Workspace, area: Rect, buf: &mut Buffer) {
    let block = Block::bordered()
        .padding(Padding::horizontal(1))
        .border_type(BorderType::Rounded)
        .title_alignment(ratatui::layout::Alignment::Left)
        .title_bottom(format!(" 0x{:X} ", ws.cursor));

    let available = block.inner(area);
    block.render(area, buf);

    let available_width = available.width as usize;
    if ws.bytes_per_line > available_width {
        return;
    }

    let lines = ws.contents.chunks(ws.bytes_per_line).collect::<Vec<_>>();
    let text = lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let mut spans = vec![];
            for (j, &b) in line.iter().enumerate() {
                let rep = byte_to_char(b);
                let color = byte_to_color(b);
                let span = if ws.cursor == i * ws.bytes_per_line + j {
                    Span::styled(rep, Style::default().bg(color).fg(Color::Black).bold())
                } else {
                    Span::styled(rep, Style::default().fg(color))
                };

                spans.push(span)
            }

            Line::from(spans)
        })
        .collect::<Vec<_>>();

    let paragraph = Paragraph::new(text)
        .wrap(Wrap { trim: true })
        .bg(Color::Black);

    paragraph.render(available, buf);
}
