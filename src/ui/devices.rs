use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    symbols,
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Padding, Paragraph, Row, Table, TableState, Wrap},
};

use crate::actions::DeviceOpKind;
use crate::actions::{DeviceOpRequest, OpStatus};
use crate::app::memory_health::ZswapActivity;
use crate::app::{AppState, BootStatus, ConfirmOffDelete, Overflow, find_overflow};
use crate::platform::fstab::{self, SYSTEM_FSTAB, SYSTEM_FSTAB_BACKUP};
use crate::platform::{
    BootOrigin, CompressedSwap, SwapDevice, SwapKind, ZswapDebugStats, ZswapStatus,
};
use crate::ui::statusbar::Hint;
use crate::ui::{design, health};

pub fn render(frame: &mut Frame, area: Rect, state: &AppState) {
    let layout = build_layout(area, !state.capabilities.can_swap_on, state.devices.len());
    render_table(frame, layout[0], state);
    if let Some(device) = state.devices.get(state.selected_device) {
        let lines = detail_lines(device, state);
        if let Some(details_area) = details_area(layout[1], lines.len()) {
            render_details(frame, details_area, device, lines);
        }
    }
    if !state.capabilities.can_swap_on {
        let warning = Paragraph::new(Span::styled(
            "  Managed by dynamic_pager — control unavailable",
            design::warning(),
        ));
        frame.render_widget(warning, layout[2]);
    }
}

pub fn hints() -> &'static [Hint] {
    &[("j/k", "navigate"), ("a/d", "on/off"), ("i", "explain")]
}

const MAX_LISTED_PATHS: usize = 2;
/// Header row, two borders.
const TABLE_CHROME_HEIGHT: u16 = 3;
/// Below this the details cannot show even a warning and one line, so they stay hidden.
const DETAILS_MIN_HEIGHT: u16 = 3;

fn build_layout(area: Rect, show_warning: bool, device_count: usize) -> std::rc::Rc<[Rect]> {
    let table_height = u16::try_from(device_count)
        .unwrap_or(u16::MAX)
        .saturating_add(TABLE_CHROME_HEIGHT);
    Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Max(table_height), // [0] device list, as tall as its rows
            Constraint::Min(0),            // [1] room for the details
            Constraint::Length(u16::from(show_warning)), // [2] platform warning
        ])
        .split(area)
}

/// The details start on the table's bottom border row, which they replace with their own top
/// edge, and are as tall as their lines.
fn details_area(room: Rect, line_count: usize) -> Option<Rect> {
    if room.height < DETAILS_MIN_HEIGHT {
        return None;
    }
    let wanted = u16::try_from(line_count)
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    Some(Rect {
        y: room.y.saturating_sub(1),
        height: wanted.min(room.height + 1),
        ..room
    })
}

fn header_row(columns: Columns) -> Row<'static> {
    let mut titles = vec!["Path", "Type", "Total", "Used", "%"];
    if columns.compression {
        titles.extend(["In RAM", "Ratio", "Algo"]);
    }
    titles.extend(["Pri", "Status"]);
    if columns.boot {
        titles.push("Boot");
    }
    Row::new(
        titles
            .into_iter()
            .map(|title| Cell::from(title).style(design::column_header())),
    )
}

fn compression_cells(device: &SwapDevice) -> [String; 3] {
    let Some(compressed) = &device.compressed else {
        return [NOT_AVAILABLE; 3].map(str::to_string);
    };
    [
        design::format_bytes(compressed.ram_used),
        compressed
            .ratio()
            .map_or_else(|| NOT_AVAILABLE.to_string(), format_ratio),
        compressed
            .algorithm
            .clone()
            .unwrap_or_else(|| NOT_AVAILABLE.to_string()),
    ]
}

const NOT_AVAILABLE: &str = "-";

fn format_ratio(ratio: f64) -> String {
    format!("{ratio:.1}x")
}

/// The optional columns the block is wide enough for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Columns {
    compression: bool,
    boot: bool,
}

impl Columns {
    /// The zram columns come first, the boot column only when it fits on top of them.
    fn fitting(width: u16, has_compressed_device: bool) -> Self {
        let compression = has_compressed_device
            && width
                >= min_table_width(&column_widths(Self {
                    compression: true,
                    boot: false,
                }));
        let boot = width
            >= min_table_width(&column_widths(Self {
                compression,
                boot: true,
            }));
        Self { compression, boot }
    }
}

fn render_table(frame: &mut Frame, area: Rect, state: &AppState) {
    let columns = Columns::fitting(
        area.width,
        state
            .devices
            .iter()
            .any(|device| device.compressed.is_some()),
    );
    let rows: Vec<Row> = state
        .devices
        .iter()
        .enumerate()
        .map(|(index, device)| {
            let status_cell = status_cell(device, state);
            let percent = if device.total > 0 {
                device.used as f64 / device.total as f64 * 100.0
            } else {
                0.0
            };

            let mut cells = vec![
                Cell::from(device.path.to_string_lossy().to_string()),
                Cell::from(device.kind.to_string()),
                Cell::from(design::format_bytes(device.total)),
                Cell::from(design::format_bytes(device.used)),
                Cell::from(format!("{percent:.0}%")),
            ];
            if columns.compression {
                cells.extend(compression_cells(device).map(Cell::from));
            }
            cells.push(Cell::from(format!("{}", device.priority)));
            cells.push(status_cell);
            if columns.boot {
                cells.push(boot_cell(device, state));
            }
            let row = Row::new(cells);

            if index == state.selected_device {
                row.style(design::selected_row())
            } else {
                row
            }
        })
        .collect();

    let table = Table::new(rows, column_widths(columns))
        .header(header_row(columns))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(design::dim())
                .title(Span::styled(" Swap Devices ", design::strong())),
        )
        .row_highlight_style(design::table_highlight());

    let mut table_state = TableState::default().with_selected(Some(state.selected_device));
    frame.render_stateful_widget(table, area, &mut table_state);
}

fn status_cell<'a>(device: &crate::platform::SwapDevice, state: &AppState) -> Cell<'a> {
    if let Some(running) = state
        .device_op
        .as_ref()
        .filter(|running| running.operation.path == device.path)
    {
        return match &running.operation.status {
            OpStatus::Running => {
                let elapsed = running.started.elapsed().as_secs();
                Cell::from(format!("⏳ {elapsed}s")).style(design::warning())
            }
            OpStatus::Done => Cell::from("✓ OK").style(design::success()),
            OpStatus::Error(_) => Cell::from("✗ ERROR").style(design::danger()),
        };
    }
    if device.active {
        Cell::from("ACTIVE").style(design::success())
    } else {
        Cell::from("INACTIVE").style(design::dim())
    }
}

fn boot_cell<'a>(device: &SwapDevice, state: &AppState) -> Cell<'a> {
    match state.boot_status(device) {
        BootStatus::From(BootOrigin::Fstab { .. }) => {
            Cell::from(FSTAB_LABEL).style(design::success())
        }
        BootStatus::From(BootOrigin::ZramGenerator) => Cell::from(ZRAM_GENERATOR_LABEL),
        BootStatus::From(BootOrigin::SystemdUnit { .. }) => Cell::from(SYSTEMD_LABEL),
        BootStatus::Lost => Cell::from(LOST_LABEL).style(design::danger()),
        BootStatus::Untraced => Cell::from(UNTRACED_LABEL).style(design::warning()),
        BootStatus::Unknown | BootStatus::NotListed => {
            Cell::from(NOT_AVAILABLE).style(design::dim())
        }
    }
}

const FSTAB_LABEL: &str = "fstab ✓";
const ZRAM_GENERATOR_LABEL: &str = "zram-gen";
const SYSTEMD_LABEL: &str = "systemd";
const LOST_LABEL: &str = "✗ lost";
const UNTRACED_LABEL: &str = "?";

fn column_widths(columns: Columns) -> Vec<Constraint> {
    let mut widths = vec![
        Constraint::Min(20),   // Path
        Constraint::Length(9), // Type
        Constraint::Length(9), // Total
        Constraint::Length(9), // Used
        Constraint::Length(5), // %
    ];
    if columns.compression {
        widths.extend([
            Constraint::Length(9), // In RAM
            Constraint::Length(6), // Ratio
            Constraint::Length(8), // Algo
        ]);
    }
    widths.extend([
        Constraint::Length(5),  // Pri
        Constraint::Length(10), // Status
    ]);
    if columns.boot {
        widths.push(Constraint::Length(9)); // Boot
    }
    widths
}

/// Block width at which every column gets its width and the path its minimum: the column
/// widths, the one-cell gaps between them and the two borders.
fn min_table_width(widths: &[Constraint]) -> u16 {
    let columns: u16 = widths
        .iter()
        .map(|width| match width {
            Constraint::Length(cells) | Constraint::Min(cells) => *cells,
            _ => 0,
        })
        .sum();
    let gaps = u16::try_from(widths.len().saturating_sub(1)).unwrap_or(u16::MAX);
    columns + gaps + 2
}

fn render_details(frame: &mut Frame, area: Rect, device: &SwapDevice, lines: Vec<Line<'static>>) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_set(symbols::border::Set {
            top_left: symbols::line::NORMAL.vertical_right,
            top_right: symbols::line::NORMAL.vertical_left,
            ..symbols::border::PLAIN
        })
        .border_style(design::dim())
        .padding(Padding::horizontal(1))
        .title(Span::styled(
            format!(" {} ", device.path.display()),
            design::strong(),
        ));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

/// One line per fact about the selected device, so a new source of facts only appends lines.
fn detail_lines(device: &SwapDevice, state: &AppState) -> Vec<Line<'static>> {
    let overflow = find_overflow(&state.devices);
    let boot_status = state.boot_status(device);
    let mut lines = lost_lines(boot_status, state.is_root);
    lines.extend(overflow_lines(device, overflow));
    lines.extend(match &device.compressed {
        Some(compressed) => compressed_lines(compressed),
        None => plain_lines(device),
    });
    lines.extend(boot_origin_lines(boot_status));
    lines.extend(zswap_lines(
        state.zswap.as_ref(),
        state.health.zswap.as_ref(),
    ));
    lines
}

fn lost_lines(boot_status: BootStatus<'_>, is_root: bool) -> Vec<Line<'static>> {
    if boot_status != BootStatus::Lost {
        return vec![];
    }
    let how = if is_root {
        "Press b to add it."
    } else {
        "Run swaptop as root and press b to add it."
    };
    vec![
        Line::from(Span::styled(
            format!("▲ Not in {SYSTEM_FSTAB}: this swap will be off after the next reboot."),
            design::warning(),
        )),
        Line::from(how),
    ]
}

fn boot_origin_lines(boot_status: BootStatus<'_>) -> Vec<Line<'static>> {
    if boot_status == BootStatus::Untraced {
        return vec![Line::from(Span::styled(
            format!(
                "Not in {SYSTEM_FSTAB} or the zram-generator configuration: swaptop cannot tell how this zram starts at boot."
            ),
            design::dim(),
        ))];
    }
    let BootStatus::From(origin) = boot_status else {
        return vec![];
    };
    let text = match origin {
        BootOrigin::Fstab { line } => format!("In {SYSTEM_FSTAB}: {line}"),
        BootOrigin::ZramGenerator => "Created at boot by zram-generator.".to_string(),
        BootOrigin::SystemdUnit { unit } => format!("Started at boot by {unit}."),
    };
    vec![Line::from(Span::styled(text, design::dim()))]
}

fn overflow_lines(device: &SwapDevice, overflow: Option<Overflow<'_>>) -> Vec<Line<'static>> {
    let Some(overflow) = overflow else {
        return vec![];
    };
    if overflow.is_full(device) {
        let destinations = path_list(&overflow.next);
        let slower = if overflow.next.iter().any(|next| next.kind != SwapKind::Zram) {
            " (disk, slower)"
        } else {
            ""
        };
        vec![Line::from(Span::styled(
            format!("▲ Full. New swap goes to {destinations}{slower}."),
            design::warning(),
        ))]
    } else if overflow.takes_overflow(device) {
        let sources = path_list(&overflow.full);
        vec![Line::from(Span::styled(
            format!("Takes the overflow from {sources}."),
            design::body(),
        ))]
    } else {
        vec![]
    }
}

/// The first paths and a count of the rest, so the qualifier after the list always fits.
fn path_list(devices: &[&SwapDevice]) -> String {
    let mut names: Vec<String> = devices
        .iter()
        .take(MAX_LISTED_PATHS)
        .map(|device| device.path.display().to_string())
        .collect();
    if devices.len() > MAX_LISTED_PATHS {
        names.push(format!("{} more", devices.len() - MAX_LISTED_PATHS));
    }
    names.join(", ")
}

fn compressed_lines(compressed: &CompressedSwap) -> Vec<Line<'static>> {
    let ratio = compressed.ratio().map(format_ratio);
    let ratio_note = match (ratio, &compressed.algorithm) {
        (Some(ratio), Some(algorithm)) => format!(" ({ratio} with {algorithm})"),
        (Some(ratio), None) => format!(" ({ratio})"),
        (None, Some(algorithm)) => format!(" ({algorithm})"),
        (None, None) => String::new(),
    };
    let mut lines = vec![Line::from(format!(
        "Holds {} of pages in {} of RAM{ratio_note}, saving {}.",
        design::format_bytes(compressed.original),
        design::format_bytes(compressed.ram_used),
        design::format_bytes(compressed.saved()),
    ))];
    let limits: Vec<String> = [
        compressed
            .disksize
            .map(|size| format!("Max size {} (disksize).", design::format_bytes(size))),
        compressed
            .incompressible
            .map(|bytes| format!("Incompressible pages: {}.", design::format_bytes(bytes))),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !limits.is_empty() {
        lines.push(Line::from(limits.join(" ")));
    }
    lines
}

fn plain_lines(device: &SwapDevice) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(format!(
        "{} · {} · priority {}",
        device.kind,
        design::format_bytes(device.total),
        device.priority
    ))];
    lines.push(if device.active {
        Line::from(format!(
            "Using {} of {}, {} free.",
            design::format_bytes(device.used),
            design::format_bytes(device.total),
            design::format_bytes(device.total.saturating_sub(device.used)),
        ))
    } else {
        Line::from(Span::styled(
            "Inactive: the kernel is not using it.",
            design::dim(),
        ))
    });
    lines
}

/// With zswap off, one line of settings. With it on, a short block: settings, pool, traffic
/// and, as root, what the pool refused. Each line fits the details of an 80-column screen.
fn zswap_lines(
    zswap: Option<&ZswapStatus>,
    activity: Option<&ZswapActivity>,
) -> Vec<Line<'static>> {
    let Some(zswap) = zswap else {
        return vec![];
    };
    let mut parts = vec![format!(
        "zswap: {}",
        if zswap.enabled { "on" } else { "off" }
    )];
    parts.extend(zswap.compressor.clone());
    if zswap.enabled {
        parts.extend(
            zswap
                .shrinker_enabled
                .map(|on| format!("shrinker {}", if on { "on" } else { "off" })),
        );
        parts.extend(
            zswap
                .accept_threshold_percent
                .map(|percent| format!("accept back at {percent}%")),
        );
    } else {
        parts.extend(
            zswap
                .max_pool_percent
                .map(|percent| format!("max pool {percent}% RAM")),
        );
    }
    let mut lines = vec![
        Line::from(""),
        Line::from(Span::styled(parts.join(" · "), design::dim())),
    ];
    if zswap.enabled {
        lines.extend(
            [
                pool_text(zswap),
                holds_text(zswap),
                activity.map(traffic_text),
                zswap.debugfs.and_then(rejection_text),
            ]
            .into_iter()
            .flatten()
            .map(|text| Line::from(Span::styled(format!("  {text}"), design::dim()))),
        );
    }
    lines
}

fn pool_text(zswap: &ZswapStatus) -> Option<String> {
    let pool = design::format_bytes(zswap.pool?);
    Some(match (zswap.pool_limit, zswap.pool_used_percent()) {
        (Some(limit), Some(percent)) => format!(
            "Pool {pool} of {} max ({percent:.1}%).",
            design::format_bytes(limit)
        ),
        _ => format!("Pool {pool}."),
    })
}

fn holds_text(zswap: &ZswapStatus) -> Option<String> {
    let stored = design::format_bytes(zswap.stored?);
    let ratio = zswap
        .ratio()
        .map_or(String::new(), |ratio| format!(" ({})", format_ratio(ratio)));
    let saving = zswap.saved().map_or(String::new(), |saved| {
        format!(", saving {}", design::format_bytes(saved))
    });
    Some(format!("Holds {stored} of pages{ratio}{saving}."))
}

fn traffic_text(activity: &ZswapActivity) -> String {
    let rates = activity.average;
    let written = rates.writeback.map_or(String::new(), |rate| {
        format!(", {}/s written to disk", health::format_rate(rate))
    });
    format!(
        "Last 10s: {}/s stored, {}/s read from pool{written}.",
        health::format_rate(rates.store),
        health::format_rate(rates.load),
    )
}

fn rejection_text(debugfs: ZswapDebugStats) -> Option<String> {
    let parts: Vec<String> = [
        debugfs
            .pool_limit_hit
            .map(|hits| format!("pool limit hit {hits} times")),
        debugfs
            .rejected_pages()
            .map(|pages| format!("{pages} pages rejected")),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| format!("Since boot: {}.", parts.join(", ")))
}

const CONFIRM_WIDTH_PERCENT: u16 = 60;
const CONFIRM_MIN_WIDTH: u16 = 40;
const CONFIRM_HEIGHT: u16 = 7;
const OFF_DELETE_MIN_WIDTH: u16 = 48;
const OFF_DELETE_HEIGHT: u16 = 9;
const OFF_DELETE_WITH_FSTAB_HEIGHT: u16 = 12;
const OFF_DELETE_WITH_FSTAB_MIN_WIDTH: u16 = 62;

pub fn render_confirm(frame: &mut Frame, area: Rect, pending: &DeviceOpRequest, state: &AppState) {
    if matches!(
        pending.kind,
        DeviceOpKind::AddToFstab | DeviceOpKind::RemoveFromFstab
    ) {
        render_boot_entry_confirm(frame, area, pending, state);
        return;
    }
    let modal_rect = design::centered_rect(
        area,
        design::ModalSize::WidthShare {
            percent: CONFIRM_WIDTH_PERCENT,
            min_width: CONFIRM_MIN_WIDTH,
            height: CONFIRM_HEIGHT,
        },
    );

    let device_op_label = pending.kind.confirmation_label();

    let device_path = pending.path.to_string_lossy();

    let text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {device_op_label} {device_path}?"),
            design::strong(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            design::key_span("c"),
            design::description_span(" confirm    "),
            design::key_span("Esc"),
            design::description_span(" cancel"),
        ]),
        Line::from(""),
    ];

    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).block(
            Block::default()
                .title(Span::styled(" Confirm ", design::warning_strong()))
                .borders(Borders::ALL)
                .border_style(design::warning()),
        ),
        modal_rect,
    );
}

const BOOT_ENTRY_WIDTH_PERCENT: u16 = 80;
const BOOT_ENTRY_MIN_WIDTH: u16 = 48;
const BOOT_ENTRY_HEIGHT: u16 = 11;

/// The change to `/etc/fstab` as a one line diff: what is added, or the line that goes.
fn boot_entry_diff(pending: &DeviceOpRequest, state: &AppState) -> Line<'static> {
    if pending.kind == DeviceOpKind::AddToFstab {
        return match fstab::swap_line(&pending.path, pending.priority) {
            Ok(line) => Line::from(Span::styled(format!("  + {line}"), design::success())),
            Err(refusal) => Line::from(Span::styled(format!("  {refusal}"), design::danger())),
        };
    }
    let line = state
        .devices
        .iter()
        .find(|device| device.path == pending.path)
        .and_then(|device| state.fstab_line_of(device))
        .unwrap_or("(line not found)");
    Line::from(Span::styled(format!("  - {line}"), design::danger()))
}

fn render_boot_entry_confirm(
    frame: &mut Frame,
    area: Rect,
    pending: &DeviceOpRequest,
    state: &AppState,
) {
    let modal_rect = design::centered_rect(
        area,
        design::ModalSize::WidthShare {
            percent: BOOT_ENTRY_WIDTH_PERCENT,
            min_width: BOOT_ENTRY_MIN_WIDTH,
            height: BOOT_ENTRY_HEIGHT,
        },
    );
    let path = pending.path.display();
    let (title, question) = if pending.kind == DeviceOpKind::AddToFstab {
        (" Persist on boot ", format!("  Persist {path} on boot"))
    } else {
        (" Forget on boot ", format!("  Remove {path} from boot"))
    };
    let text = vec![
        Line::from(""),
        Line::from(Span::styled(question, design::strong())),
        Line::from(Span::styled(format!("  {SYSTEM_FSTAB}"), design::dim())),
        boot_entry_diff(pending, state),
        Line::from(""),
        Line::from(Span::styled(
            format!("  A backup is saved as {SYSTEM_FSTAB_BACKUP}"),
            design::dim(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            design::key_span("c"),
            design::description_span(" confirm    "),
            design::key_span("Esc"),
            design::description_span(" cancel"),
        ]),
    ];
    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: false }).block(
            Block::default()
                .title(Span::styled(title, design::warning_strong()))
                .borders(Borders::ALL)
                .border_style(design::warning()),
        ),
        modal_rect,
    );
}

pub fn render_off_delete_confirm(frame: &mut Frame, area: Rect, modal: &ConfirmOffDelete) {
    let modal_rect = design::centered_rect(
        area,
        design::ModalSize::WidthShare {
            percent: CONFIRM_WIDTH_PERCENT,
            min_width: if modal.fstab_line.is_some() {
                OFF_DELETE_WITH_FSTAB_MIN_WIDTH
            } else {
                OFF_DELETE_MIN_WIDTH
            },
            height: if modal.fstab_line.is_some() {
                OFF_DELETE_WITH_FSTAB_HEIGHT
            } else {
                OFF_DELETE_HEIGHT
            },
        },
    );

    let (title_style, border_style) = if modal.delete_file {
        (design::danger_strong(), design::danger())
    } else {
        (design::warning_strong(), design::warning())
    };

    let checkbox = if modal.delete_file { "[x]" } else { "[ ]" };
    let checkbox_style = if modal.delete_file {
        design::danger_strong()
    } else {
        design::body()
    };

    let mut text = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("  {}", modal.path.display()),
            design::strong(),
        )),
        Line::from(Span::styled(
            "  This will deactivate the swap area.",
            design::dim(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{checkbox} also delete file (cannot be undone)"),
                checkbox_style,
            ),
        ]),
    ];
    if let Some(fstab_line) = &modal.fstab_line {
        text.extend(off_delete_fstab_lines(modal, fstab_line));
    }
    text.push(Line::from(""));
    let mut hints = vec![Span::raw("  "), design::key_span("Space")];
    hints.push(design::description_span(" toggle    "));
    if modal.fstab_line.is_some() {
        hints.push(design::key_span("f"));
        hints.push(design::description_span(" fstab    "));
    }
    hints.extend([
        design::key_span("c"),
        design::description_span(" confirm    "),
        design::key_span("Esc"),
        design::description_span(" cancel"),
    ]);
    text.push(Line::from(hints));

    frame.render_widget(Clear, modal_rect);
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: false }).block(
            Block::default()
                .title(Span::styled(" Deactivate Swap File ", title_style))
                .borders(Borders::ALL)
                .border_style(border_style),
        ),
        modal_rect,
    );
}

/// The offer to take the file's `/etc/fstab` line along: it only applies when the file goes,
/// and a line left behind for a missing file fails the next boot.
fn off_delete_fstab_lines(modal: &ConfirmOffDelete, fstab_line: &str) -> Vec<Line<'static>> {
    let applies = modal.delete_file;
    let checkbox = if applies && modal.remove_fstab_line {
        "[x]"
    } else {
        "[ ]"
    };
    let style = if applies {
        design::body()
    } else {
        design::dim()
    };
    vec![
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                format!("{checkbox} also remove its {SYSTEM_FSTAB} line"),
                style,
            ),
        ]),
        Line::from(Span::styled(
            format!("      - {fstab_line}"),
            if applies && modal.remove_fstab_line {
                design::danger()
            } else {
                design::dim()
            },
        )),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::memory_health::ZswapRates;
    use ratatui::layout::Rect;
    use rstest::rstest;

    fn columns(compression: bool, boot: bool) -> Columns {
        Columns { compression, boot }
    }

    #[test]
    fn the_table_is_as_tall_as_its_rows_and_the_rest_is_left_for_the_details() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, false, 2);
        assert_eq!(layout[0], Rect::new(0, 0, 120, 5));
        assert_eq!(layout[1], Rect::new(0, 5, 120, 35));
        assert_eq!(layout[2].height, 0);
    }

    #[test]
    fn a_long_device_list_takes_the_whole_area() {
        let area = Rect::new(0, 0, 120, 10);
        let layout = build_layout(area, false, 30);
        assert_eq!(layout[0], area);
        assert_eq!(layout[1].height, 0);
    }

    #[test]
    fn the_warning_takes_one_line_at_the_bottom() {
        let area = Rect::new(0, 0, 120, 40);
        let layout = build_layout(area, true, 2);
        assert_eq!(layout[1].height, 34);
        assert_eq!(layout[2].height, 1);
        assert_eq!(layout[2].y, area.height - 1);
    }

    #[test]
    fn layout_stable_on_minimal_terminal() {
        let layout = build_layout(Rect::new(0, 0, 40, 1), true, 2);
        assert_eq!(layout[0].height, 0);
        assert_eq!(layout[2].height, 1);
    }

    #[test]
    fn the_compression_columns_need_the_path_minimum_plus_every_column_and_gap() {
        assert_eq!(min_table_width(&column_widths(columns(false, false))), 75);
        assert_eq!(min_table_width(&column_widths(columns(true, false))), 101);
    }

    #[rstest]
    #[case::hidden_below_the_minimum(2, None)]
    #[case::fits_its_lines(35, Some(Rect::new(0, 4, 120, 6)))]
    #[case::cut_to_the_room(3, Some(Rect::new(0, 4, 120, 4)))]
    fn the_details_replace_the_table_bottom_border_and_fit_their_lines(
        #[case] room_height: u16,
        #[case] expected: Option<Rect>,
    ) {
        let room = Rect::new(0, 5, 120, room_height);

        assert_eq!(details_area(room, 4), expected);
    }

    #[test]
    fn a_long_list_of_destinations_is_cut_to_two_paths_and_a_count() {
        let devices: Vec<SwapDevice> = ["/a", "/b", "/c", "/d"]
            .into_iter()
            .map(|path| SwapDevice {
                path: path.into(),
                total: 1,
                used: 0,
                priority: 0,
                kind: SwapKind::File,
                active: true,
                compressed: None,
            })
            .collect();
        let listed: Vec<&SwapDevice> = devices.iter().collect();

        assert_eq!(path_list(&listed), "/a, /b, 2 more");
        assert_eq!(path_list(&listed[..2]), "/a, /b");
    }

    fn zswap(enabled: bool) -> ZswapStatus {
        ZswapStatus {
            enabled,
            compressor: Some("zstd".into()),
            max_pool_percent: Some(20),
            pool: Some(43 * 1024 * 1024),
            stored: Some(168 * 1024 * 1024),
            shrinker_enabled: Some(true),
            accept_threshold_percent: Some(90),
            pool_limit: Some(6 * 1024 * 1024 * 1024),
            ..ZswapStatus::default()
        }
    }

    fn text_of(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(Line::to_string).collect()
    }

    #[test]
    fn zswap_on_shows_settings_pool_use_and_traffic() {
        let rates = ZswapRates {
            store: 1200.0,
            load: 40.0,
            writeback: Some(0.0),
        };
        let activity = ZswapActivity {
            latest: rates,
            average: rates,
        };

        assert_eq!(
            text_of(&zswap_lines(Some(&zswap(true)), Some(&activity))),
            [
                "",
                "zswap: on · zstd · shrinker on · accept back at 90%",
                "  Pool 43 MiB of 6 GiB max (0.7%).",
                "  Holds 168 MiB of pages (3.9x), saving 125 MiB.",
                "  Last 10s: 1.2k/s stored, 40/s read from pool, 0/s written to disk.",
            ]
        );
    }

    #[test]
    fn zswap_debugfs_adds_the_limit_hits_and_rejections() {
        let status = ZswapStatus {
            debugfs: Some(ZswapDebugStats {
                pool_limit_hit: Some(3),
                reject_compress_poor: Some(2),
                reject_alloc_fail: Some(1),
                ..ZswapDebugStats::default()
            }),
            ..zswap(true)
        };

        assert_eq!(
            text_of(&zswap_lines(Some(&status), None)).last().unwrap(),
            "  Since boot: pool limit hit 3 times, 3 pages rejected."
        );
    }

    #[test]
    fn zswap_off_keeps_one_line_of_settings() {
        assert_eq!(
            text_of(&zswap_lines(Some(&zswap(false)), None)),
            ["", "zswap: off · zstd · max pool 20% RAM"]
        );
    }

    #[test]
    fn a_missing_zswap_module_adds_no_line() {
        assert!(zswap_lines(None, None).is_empty());
    }

    #[test]
    fn compressed_lines_report_the_ram_cost_and_the_limits() {
        let compressed = CompressedSwap {
            original: 6 * 1024 * 1024 * 1024,
            ram_used: 2 * 1024 * 1024 * 1024,
            disksize: Some(6 * 1024 * 1024 * 1024),
            algorithm: Some("zstd".into()),
            incompressible: Some(142 * 1024 * 1024),
        };

        assert_eq!(
            text_of(&compressed_lines(&compressed)),
            [
                "Holds 6 GiB of pages in 2 GiB of RAM (3.0x with zstd), saving 4 GiB.",
                "Max size 6 GiB (disksize). Incompressible pages: 142 MiB."
            ]
        );
    }

    #[test]
    fn compressed_lines_skip_what_sysfs_did_not_give() {
        let compressed = CompressedSwap {
            original: 100,
            ram_used: 0,
            disksize: None,
            algorithm: None,
            incompressible: None,
        };

        assert_eq!(
            text_of(&compressed_lines(&compressed)),
            ["Holds 100 B of pages in 0 B of RAM, saving 100 B."]
        );
    }
}
