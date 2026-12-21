use std::{collections::HashMap, iter};

use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Margin, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, BorderType, Borders, Padding, Paragraph, Tabs, Widget},
};

use crate::app::Workspace;
use crate::app::{App, View};

fn byte_to_color(byte: u8) -> Color {
    match byte {
        0x00 => Color::DarkGray,
        0xFF => Color::Gray,
        b => {
            let c = b as char;
            if c.is_ascii_alphanumeric() || c.is_ascii_punctuation() {
                Color::Blue
            } else if c.is_ascii_control() {
                Color::Red
            } else if c.is_ascii_whitespace() {
                Color::Cyan
            } else {
                Color::Green
            }
        }
    }
}

#[allow(dead_code)]
trait Shade {
    fn darken(&self) -> Color;
    fn lighten(&self) -> Color;
}

impl Shade for Color {
    fn darken(&self) -> Color {
        match self {
            Color::DarkGray => Color::Black,
            Color::White => Color::Gray,
            Color::Gray => Color::DarkGray,
            //
            Color::LightRed => Color::Red,
            Color::LightGreen => Color::Green,
            Color::LightYellow => Color::Yellow,
            Color::LightBlue => Color::Blue,
            Color::LightMagenta => Color::Magenta,
            Color::LightCyan => Color::Cyan,
            //
            _ => *self,
        }
    }

    fn lighten(&self) -> Color {
        match self {
            Color::Black => Color::DarkGray,
            Color::Gray => Color::White,
            Color::DarkGray => Color::Gray,
            //
            Color::Red => Color::LightRed,
            Color::Green => Color::LightGreen,
            Color::Yellow => Color::LightYellow,
            Color::Blue => Color::LightBlue,
            Color::Magenta => Color::LightMagenta,
            Color::Cyan => Color::LightCyan,
            //
            _ => *self,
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
        .block(Block::default().borders(Borders::NONE))
        .highlight_style(Style::default().bg(Color::Yellow).fg(Color::Black).bold());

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
        if let Some(available_width) = render_hex(self, area, buf)
            && available_width > 0
        {
            let ascii_area = Rect {
                x: area.width - available_width,
                width: available_width,
                ..area
            };

            if let Some(available_width) = render_ascii(self, ascii_area, buf)
                && available_width > 0
            {
                let minimap_area = Rect {
                    x: area.width - available_width,
                    width: available_width,
                    ..area
                };
                render_minimap(self, minimap_area, buf);
            }
        }
    }
}

fn render_hex(ws: &mut Workspace, mut area: Rect, buf: &mut Buffer) -> Option<u16> {
    let block = Block::bordered()
        .padding(Padding::horizontal(1))
        .border_type(BorderType::Rounded)
        .title_bottom(
            Line::from(format!(
                " {} v{} ",
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION")
            ))
            .left_aligned(),
        )
        .title_bottom(Line::from(format!(" 0x{:X} ", ws.cursor)).right_aligned())
        .title_bottom(Line::from(format!(" {} loaded page(s) ", ws.num_loaded_pages())).centered());

    let available = block.inner(area);
    let mut available_width = available.width as usize;
    if available_width == 0 {
        return None;
    }

    let file_size = ws.file_len();

    // number of hex characters needed to represent the file size
    // with padding and spacing included
    // TODO calc once and cache
    let num_hex_chars = format!("{:X}", file_size).len();
    available_width = available_width.saturating_sub(num_hex_chars + 2); // account for ": " after hex
    if available_width == 0 {
        return None;
    }

    let max_bytes_per_line = (available_width + 1) / 3;
    let bytes_per_line = 1 << max_bytes_per_line.ilog2() as usize;
    if bytes_per_line == 0 {
        return None;
    }

    available_width = available_width.saturating_sub(bytes_per_line * 3 - 1);
    area.width -= available_width as u16;
    let pg_area = block.inner(area);
    block.render(area, buf);

    let view_offset = ws.view_offset();
    let view = View {
        width: bytes_per_line,
        height: available.height as usize,
        offset: view_offset,
    };

    ws.view = Some(view);

    let cursor = ws.cursor;
    let visible_bytes = ws.visible_bytes();
    let visible_edits = ws.visible_edits();
    let text = Text::from_iter(visible_bytes.chunks(bytes_per_line).enumerate().map(
        |(i, line)| {
            let addr = view_offset + i * bytes_per_line;
            let addr_str = format!("{:0X}: ", addr,);

            let num_leading_zeros = num_hex_chars - addr_str.len() + 2; // account for ": "
            let leading_zeros_span = Span::styled(
                "0".repeat(num_leading_zeros),
                Style::default().fg(Color::DarkGray),
            );

            let addr_span = Span::styled(addr_str, Style::default().fg(Color::Yellow));
            let byte_spans = line.iter().enumerate().flat_map(|(j, &b)| {
                let byte_offset = view_offset + i * bytes_per_line + j;
                let edited_byte = visible_edits.get(&byte_offset).copied();

                let rep = byte_to_hex(edited_byte.unwrap_or(b));
                let color = if edited_byte.is_some() {
                    Color::LightMagenta
                } else {
                    byte_to_color(b)
                };

                let span = if cursor == byte_offset {
                    Span::styled(rep, Style::default().bg(color).fg(Color::Black).bold())
                } else if edited_byte.is_some() {
                    Span::styled(rep, Style::default().fg(color).bold())
                } else {
                    Span::styled(rep, Style::default().fg(color))
                };

                (j > 0)
                    .then(|| Span::raw(" "))
                    .into_iter()
                    .chain(iter::once(span))
            });

            Line::from_iter(
                iter::once(leading_zeros_span)
                    .chain(iter::once(addr_span))
                    .chain(byte_spans),
            )
        },
    ));

    let paragraph = Paragraph::new(text).bg(Color::Black);
    paragraph.render(pg_area, buf);

    Some(available_width as u16)
}

fn render_ascii(ws: &mut Workspace, mut area: Rect, buf: &mut Buffer) -> Option<u16> {
    let block = Block::bordered()
        .padding(Padding::horizontal(1))
        .border_type(BorderType::Rounded);

    let available = block.inner(area);
    let mut available_width = available.width as usize;
    available_width = available_width.saturating_sub(ws.bytes_per_line());
    if available_width == 0 {
        return None;
    }

    area.width -= available_width as u16;
    let pg_area = block.inner(area);
    block.render(area, buf);

    let bytes_per_line = ws.bytes_per_line();
    let cursor = ws.cursor;
    let view_offset = ws.view_offset();
    let visible_bytes = ws.visible_bytes();
    let visible_edits = ws.visible_edits();
    let text = Text::from_iter(visible_bytes.chunks(bytes_per_line).enumerate().map(
        |(i, line)| {
            Line::from_iter(line.iter().enumerate().map(|(j, &b)| {
                let byte_offset = view_offset + i * bytes_per_line + j;
                let edited_byte = visible_edits.get(&byte_offset).copied();

                let rep = byte_to_char(edited_byte.unwrap_or(b));
                let color = if edited_byte.is_some() {
                    Color::LightMagenta
                } else {
                    byte_to_color(b)
                };

                if cursor == byte_offset {
                    Span::styled(rep, Style::default().bg(color).fg(Color::Black).bold())
                } else if edited_byte.is_some() {
                    Span::styled(rep, Style::default().fg(color).bold())
                } else {
                    Span::styled(rep, Style::default().fg(color))
                }
            }))
        },
    ));

    let paragraph = Paragraph::new(text).bg(Color::Black);
    paragraph.render(pg_area, buf);

    Some(available_width as u16)
}

fn render_minimap(ws: &mut Workspace, area: Rect, buf: &mut Buffer) {
    let block = Block::bordered()
        .padding(Padding::horizontal(1))
        .border_type(BorderType::Rounded)
        .title_alignment(Alignment::Left);

    let available = block.inner(area);
    let available_width = available.width as usize;
    if available_width == 0 {
        return;
    }

    let spots_per_line = available_width;
    let bytes_per_line = ws.bytes_per_line();
    if bytes_per_line == 0 {
        return;
    }

    let cursor = ws.cursor;
    let view_offset = ws.view_offset();
    let visible_bytes = ws.visible_bytes();
    let visible_edits = ws.visible_edits();

    // each spot covers a proportional (possibly fractional) slice of the line
    let text = Text::from_iter(visible_bytes.chunks(bytes_per_line).enumerate().map(
        |(line_number, line)| {
            Line::from_iter((0..spots_per_line).map_while(|s| {
                let start = s * bytes_per_line / spots_per_line;
                let end = ((s + 1) * bytes_per_line / spots_per_line).max(start + 1);
                let chunk = line.get(start..end.min(line.len()))?;
                if chunk.is_empty() {
                    return None;
                }

                let byte_start = view_offset + line_number * bytes_per_line + start;
                let byte_end = view_offset + line_number * bytes_per_line + end;
                let chunk_dirty = (byte_start..byte_end).any(|b| visible_edits.contains_key(&b));

                let mut chunk_color = if chunk_dirty {
                    Color::LightMagenta
                } else {
                    let colors = chunk.iter().fold(HashMap::new(), |mut acc, &b| {
                        let c = byte_to_color(b);
                        *acc.entry(c).or_insert(0) += 1;
                        acc
                    });

                    chunk
                        .iter()
                        .map(|&b| byte_to_color(b))
                        .max_by_key(|c| colors[c])
                        .unwrap()
                };

                if cursor >= byte_start && cursor < byte_end {
                    chunk_color = chunk_color.lighten();
                }

                Some(Span::styled(" ", Style::default().bg(chunk_color)))
            }))
        },
    ));

    let pg_area = block.inner(area);
    block.render(area, buf);

    let paragraph = Paragraph::new(text).bg(Color::Black);
    paragraph.render(pg_area, buf);
}
