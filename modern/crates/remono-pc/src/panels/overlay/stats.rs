//! The medium panel and the whole one: how fast the game runs in large figures and as a graph of the last frames, then names on the left and numbers on
//! the right, lines between the parts, meters, and bars split into what they are made of, the largest first, each part named on a line of its own below.
use super::super::page::Colour;
use super::draw::{Face, Ground, Sheet, border, layout_scale, s, text_px, theme};

pub(super) const GRAPHS: usize = 4;
/// Samples across a graph, the newest on the right.
pub(super) const HISTORY: usize = 240;
const GRAPH_LOOKS: [(&str, Colour); GRAPHS] = [("FPS/60", theme::CYAN), ("CPU", theme::PINK), ("RAM", theme::AMBER), ("VRAM", theme::MINT)];
/// The ground of a bar beyond its mark.
const OVER_BG: Colour = [74, 20, 40];
const WIDTH: u32 = 264;
/// The graph of the last frames is at least so many milliseconds high.
const FRAMES_HIGH: f32 = 40.0;
/// Frames across it.
const FRAMES: usize = 200;
/// The short name of the small parts together.
pub(super) const OTHER: &str = "OTH";

/// A part of a bar: its short name and its whole one, how much it is, and its colour.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Piece {
    pub(super) short: &'static str,
    pub(super) name: &'static str,
    pub(super) amount: u64,
    pub(super) colour: Colour,
}

/// The largest first; those below `least` together at the end.
pub(super) fn largest_first(all: &[Piece], least: u64) -> Vec<Piece> {
    let (mut out, small): (Vec<_>, Vec<_>) = all.iter().cloned().partition(|p| p.amount >= least);
    out.sort_by_key(|p| std::cmp::Reverse(p.amount));
    let amount = small.iter().map(|p| p.amount).sum();
    if amount > 0 {
        out.push(Piece { short: OTHER, name: "", amount, colour: theme::MUTED });
    }
    out
}

/// Where the parts of a bar lie: a texel each at least, and none beyond the end.
fn spans(pieces: &[Piece], whole: u64, from: u32, to: u32) -> Vec<(u32, u32)> {
    let (across, whole, mut at) = (u64::from(to.saturating_sub(from)), whole.max(1), from);
    let mut span = |p: &Piece| {
        let end = (at + ((p.amount * across + whole / 2) / whole).max(1) as u32).min(to);
        (at < end).then(|| (std::mem::replace(&mut at, end), end))
    };
    pieces.iter().map_while(&mut span).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Row {
    /// Authentic reMono header row: `reMono` wordmark left + GPU vendor pill & version badge right.
    Brand { vendor: Option<&'static str>, badge: String },
    /// A name and its number; `small`: what matters less.
    Metric { label: &'static str, value: String, colour: Colour, bold: bool, small: bool },
    /// How many frames a second there are, in large figures, and at most two lines beside it.
    Head { rate: String, beside: Vec<(String, Colour)> },
    /// How long the last frames took (milliseconds, the oldest first), and how long one usually takes.
    Frames { times: Vec<f32>, usual: f32 },
    /// A name and its number over a bar that is filled so far (0 to 1); `warn`: it is too much.
    Meter { label: &'static str, value: String, part: f32, warn: bool },
    Line(String),
    Divider,
    /// Parts side by side over `whole`, with a line at `mark`; `over`: what lies beyond that is too much.
    Bar { pieces: Vec<Piece>, whole: u64, mark: u64, over: bool },
}

pub(super) fn metric(label: &'static str, value: String, colour: Colour) -> Row {
    Row::Metric { label, value, colour, bold: false, small: false }
}

pub(super) fn strong(label: &'static str, value: String, colour: Colour) -> Row {
    Row::Metric { label, value, colour, bold: true, small: false }
}

pub(super) fn small(label: &'static str, value: String, colour: Colour) -> Row {
    Row::Metric { label, value, colour, bold: false, small: true }
}

/// All that is on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Stats {
    pub(super) rows: Vec<Row>,
    /// The samples of each graph, the oldest first, 0 to 1.
    pub(super) graphs: Option<[Vec<f32>; GRAPHS]>,
    pub(super) below: Vec<Row>,
}

/// Its measures at a scale, in texels.
struct Measures {
    pct: u32,
    pad: u32,
    top: u32,
    bottom: u32,
    step: u32,
    small_step: u32,
    /// The room of a line between two parts, and how far down in it the line is.
    divider: u32,
    divider_at: u32,
    graph: u32,
    gap: u32,
    head: u32,
    frames: u32,
    meter: u32,
}

impl Measures {
    fn of(pct: u32) -> Measures {
        let of = |base| s(base, layout_scale(pct));
        Measures { pct, pad: of(12), top: of(3) + of(6), bottom: of(9), step: of(16), small_step: of(14), divider: of(9), divider_at: of(4), graph: of(13), gap: of(4), head: of(41), frames: of(32), meter: of(26) }
    }

    fn step(&self, row: &Row) -> u32 {
        match row {
            Row::Brand { .. } => self.step + self.gap,
            Row::Metric { small: false, .. } => self.step,
            Row::Metric { .. } | Row::Line(_) => self.small_step,
            Row::Divider => self.divider,
            Row::Bar { .. } => self.graph + self.gap,
            Row::Head { .. } => self.head,
            Row::Frames { .. } => self.frames + self.gap,
            Row::Meter { .. } => self.meter,
        }
    }
}

/// Its size at a scale.
fn size(of: &Stats, pct: u32) -> [u32; 2] {
    let m = Measures::of(pct);
    let rows = |rows: &[Row]| rows.iter().map(|r| m.step(r)).sum::<u32>();
    let more = of.graphs.is_some() || !of.below.is_empty();
    let line = if more && !of.rows.is_empty() { m.divider } else { 0 };
    let graphs = if of.graphs.is_some() { GRAPHS as u32 * (m.graph + m.gap) - if of.below.is_empty() { m.gap } else { 0 } } else { 0 };
    [s(WIDTH, layout_scale(pct)), m.top + rows(&of.rows) + line + graphs + rows(&of.below) + m.bottom]
}

/// The scale and what of the panel there is room for: one that is too large (`usual`, `wanted`: percent) is made smaller until it fits, down to four
/// fifths of the usual one. After that what is lowest goes first: the rows below the graphs, the graphs, the rows.
pub(super) fn fit(of: &mut Stats, usual: u32, wanted: u32, room: [u32; 2]) -> u32 {
    let fits = |of: &Stats, pct| size(of, pct).iter().zip(room).all(|(&n, room)| n <= room);
    let (mut pct, least) = (wanted, usual * 4 / 5);
    while pct > least && !fits(of, pct) {
        pct = (pct - (pct / 20).max(1)).max(least);
    }
    while size(of, pct)[1] > room[1] {
        if of.below.pop().is_some() || of.graphs.take().is_some() {
            continue;
        }
        if of.rows.pop().is_none() {
            break;
        }
        while of.rows.last() == Some(&Row::Divider) {
            of.rows.pop();
        }
    }
    pct
}

/// It as texels.
pub(super) fn paint(of: &Stats, pct: u32, ground: &Ground) -> Result<([u32; 2], Vec<u32>), String> {
    let m = Measures::of(pct);
    let mut c = Sheet::new(size(of, pct), ground, pct)?;
    let mut y = m.top;
    for row in &of.rows {
        draw(&mut c, row, y, &m);
        y += m.step(row);
    }
    if (of.graphs.is_some() || !of.below.is_empty()) && !of.rows.is_empty() {
        draw(&mut c, &Row::Divider, y, &m);
        y += m.divider;
    }
    let (face, x1) = (Face(text_px(11, pct), false), c.size[0] - m.pad);
    let names = GRAPH_LOOKS.iter().map(|(name, _)| c.width(name, face)).max().unwrap_or(0).max(0) as u32;
    let x0 = (m.pad + names + 2 * m.gap).min(x1 - 1);
    for (samples, (name, colour)) in of.graphs.iter().flatten().zip(GRAPH_LOOKS) {
        c.text([m.pad as i32, (y + m.graph / 2) as i32], name, face, theme::LABEL, false);
        c.fill([x0, y], [x1, y + m.graph], theme::GRAPH_BG);
        for dx in 0..x1 - x0 {
            // (All of the history across it, however wide it is.)
            let back = (x1 - x0 - 1 - dx) as usize * HISTORY / (x1 - x0) as usize;
            let Some(&value) = samples.len().checked_sub(1 + back).and_then(|k| samples.get(k)) else { continue };
            let high = (value.clamp(0.0, 1.0) * m.graph as f32).round() as u32;
            c.fill([x0 + dx, y + m.graph - high], [x0 + dx + 1, y + m.graph], colour);
        }
        y += m.graph + m.gap;
    }
    for row in &of.below {
        draw(&mut c, row, y, &m);
        y += m.step(row);
    }
    Ok((c.size, c.texels()))
}

/// The colour of a frame in the graph: as usual, longer, or one that is felt.
fn of_frame(time: f32, usual: f32) -> Colour {
    match time / usual.max(0.001) {
        n if n >= 2.0 => theme::CORAL,
        n if n >= 1.4 => theme::AMBER,
        _ => theme::CYAN,
    }
}

fn draw(c: &mut Sheet, row: &Row, y: u32, m: &Measures) {
    let (line, x0, x1) = (border(m.pct), m.pad, c.size[0] - m.pad);
    let (left, right) = (x0 as i32, x1 as i32);
    let of = |base| s(base, layout_scale(m.pct));
    let named = |c: &mut Sheet, mid: i32, label: &str, plain: Face, quiet: bool, value: &str, face: Face, colour: Colour| {
        let label = c.fitted(label, plain, (right - left) * 2 / 3).to_owned();
        let wide = c.text([left, mid], &label, plain, if quiet { theme::MUTED } else { theme::LABEL }, false);
        let value = c.fitted(value, face, right - left - wide - of(6) as i32).to_owned();
        c.text([right, mid], &value, face, colour, true);
    };
    match row {
        Row::Brand { vendor, badge } => {
            let mid = (y + m.step(row) / 2) as i32;
            let brand_face = Face(text_px(13, m.pct), true);
            let w_re = c.text([left, mid], "re", brand_face, theme::TEXT, false);
            c.text([left + w_re, mid], "Mono", brand_face, theme::CYAN, false);
            let pill_face = Face(text_px(10, m.pct), true);
            let mut rx = right;
            if !badge.is_empty() {
                let bw = c.width(badge, pill_face).max(0) + of(10) as i32;
                let (bx0, bx1) = ((rx - bw).max(left) as f32, rx as f32);
                let (by0, by1) = ((y + of(1)) as f32, (y + m.step(row) - of(3)) as f32);
                c.pill([bx0, by0], [bx1, by1], [14, 48, 72], [14, 48, 72]);
                c.text([rx - of(5) as i32, mid], badge, pill_face, theme::CYAN, true);
                rx -= bw + of(5) as i32;
            }
            if let Some(v) = vendor {
                let (bg, fg) = match *v {
                    "NVIDIA" => ([16, 62, 34], [74, 222, 128]),
                    "AMD" => ([74, 22, 28], [248, 113, 113]),
                    "INTEL" => ([16, 46, 82], [96, 165, 250]),
                    _ => ([30, 41, 59], theme::LABEL),
                };
                let vw = c.width(v, pill_face).max(0) + of(10) as i32;
                let (vx0, vx1) = ((rx - vw).max(left) as f32, rx as f32);
                let (vy0, vy1) = ((y + of(1)) as f32, (y + m.step(row) - of(3)) as f32);
                c.pill([vx0, vy0], [vx1, vy1], bg, bg);
                c.text([rx - of(5) as i32, mid], v, pill_face, fg, true);
            }
        }
        Row::Metric { label, value, colour, bold, small } => {
            let px = text_px(if *small { 11 } else { 13 }, m.pct);
            named(c, (y + m.step(row) / 2) as i32, label, Face(px, false), *small, value, Face(px, *bold), *colour);
        }
        Row::Head { rate, beside } => {
            let mid = (y + m.head / 2) as i32;
            let wide = c.text([left, mid], rate, Face(text_px(36, m.pct), true), theme::CYAN, false);
            c.text([left + wide + of(6) as i32, mid + of(7) as i32], "FPS", Face(text_px(14, m.pct), false), theme::LABEL, false);
            let apart = of(17) as i32;
            for (i, (text, colour)) in beside.iter().take(2).enumerate() {
                let at = if beside.len() < 2 { mid } else { mid - apart / 2 + i as i32 * apart };
                c.text([right, at], text, Face(text_px(14, m.pct), true), *colour, true);
            }
        }
        Row::Frames { times, usual } => {
            let low = y + m.frames;
            c.fill([x0, y], [x1, low], theme::GRAPH_BG);
            let (across, high) = ((x1 - x0) as usize, FRAMES_HIGH.max(2.2 * usual));
            for dx in 0..across.min(across * times.len() / FRAMES) {
                let Some(&time) = times.len().checked_sub(1 + dx * FRAMES / across).and_then(|k| times.get(k)) else { continue };
                let up = ((time / high).clamp(0.0, 1.0) * m.frames as f32).round().max(1.0) as u32;
                let x = x1 - 1 - dx as u32;
                c.fill([x, low - up], [x + 1, low], of_frame(time, *usual));
            }
        }
        Row::Meter { label, value, part, warn } => {
            let px = text_px(13, m.pct);
            let colour = if *warn { theme::CORAL } else { theme::TEXT };
            named(c, (y + of(8)) as i32, label, Face(px, false), false, value, Face(px, true), colour);
            let (top, low) = ((y + of(17)) as f32, (y + of(21)) as f32);
            let (from, to) = (x0 as f32, x1 as f32);
            c.pill([from, top], [to, low], theme::GRAPH_BG, theme::GRAPH_BG);
            let end = from + (to - from) * part.clamp(0.0, 1.0);
            if end - from >= low - top {
                let (a, b) = if *warn { (theme::AMBER, theme::CORAL) } else { (theme::PINK, theme::CYAN) };
                c.pill([from, top], [end, low], a, b);
            }
        }
        Row::Line(text) => {
            let face = Face(text_px(11, m.pct), false);
            let text = c.fitted(text, face, right - left).to_owned();
            c.text([left, (y + m.small_step / 2) as i32], &text, face, theme::MUTED, false);
        }
        Row::Divider => c.divide([x0, x1], y + m.divider_at, line),
        Row::Bar { pieces, whole, mark, over } => {
            let whole = (*whole).max(1);
            let low = y + m.graph;
            let at_mark = x0 + (mark.min(&whole) * u64::from(x1 - x0) / whole) as u32;
            c.fill([x0, y], [x1, low], theme::GRAPH_BG);
            if *over {
                c.fill([at_mark, y], [x1, low], OVER_BG);
            }
            let face = Face(text_px(10, m.pct), true);
            for (piece, (at, end)) in pieces.iter().zip(spans(pieces, whole, x0, x1)) {
                // (A line of the ground between two of them.)
                let end = if end - at > 2 { end - line } else { end };
                c.fill([at, y], [end, low], piece.colour);
                if c.width(piece.short, face) + 6 <= (end.saturating_sub(at)) as i32 {
                    c.plain([at as i32 + 3, (y + m.graph / 2) as i32], piece.short, face, theme::BG, false);
                }
            }
            if *mark > 0 && (*over || *mark < whole) {
                c.fill([at_mark, y], [(at_mark + line).min(x1), low], theme::TEXT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::look::Look;
    use super::*;

    fn piece(short: &'static str, amount: u64) -> Piece {
        Piece { short, name: short, amount, colour: theme::CYAN }
    }

    #[test]
    fn a_bar_has_its_largest_part_first_and_the_small_ones_together() {
        let out = largest_first(&[piece("A", 600), piece("B", 9000), piece("C", 100), piece("D", 200)], 500);
        assert_eq!(out.iter().map(|p| (p.short, p.amount)).collect::<Vec<_>>(), [("B", 9000), ("A", 600), (OTHER, 300)]);
        let parts = [piece("A", 30), piece("B", 20)];
        assert_eq!(spans(&parts, 100, 10, 110), [(10, 40), (40, 60)]);
        assert_eq!(spans(&parts, 40, 0, 40).last(), Some(&(30, 40)), "none goes beyond the end");
    }

    #[test]
    fn what_there_is_no_room_for_goes_from_below() {
        let row = || metric("FPS", "60".into(), theme::TEXT);
        let all = Stats { rows: vec![row(); 10], graphs: Some(Default::default()), below: vec![Row::Line("a part".into()); 5] };
        // As large as is wanted if there is room; else smaller, but not smaller than usual.
        let mut of = all.clone();
        assert_eq!((fit(&mut of, 100, 200, [2000, 2000]), &of), (200, &all));
        let pct = fit(&mut of, 100, 200, [2000, size(&all, 150)[1]]);
        assert!((130..=150).contains(&pct) && of == all, "{pct}");
        // A little smaller than usual rather than without a part of it.
        let pct = fit(&mut of, 100, 200, [2000, size(&all, 90)[1]]);
        assert!((85..=90).contains(&pct) && of == all, "{pct}");
        assert_eq!(fit(&mut of, 100, 200, [2000, size(&all, 80)[1] - 1]), 80);
        assert_eq!((of.rows.len(), of.graphs.is_some(), of.below.len()), (10, true, 4));
        let mut long = Stats { rows: vec![row(), Row::Divider, row()], ..all };
        fit(&mut long, 100, 100, [2000, 40]);
        assert_eq!((long.rows.len(), long.graphs.is_some(), long.below.len()), (1, false, 0), "and no line is the last");
    }

    /// What has a colour of the ground is seen through as that is: nothing that is drawn may have one.
    #[test]
    fn one_does_not_see_through_a_graph() {
        for size in [[412, 60], [700, 60]] {
            let mut c = Sheet::new(size, &Look::default().ground(), 117).unwrap();
            c.fill([0, 20], [size[0], 40], theme::GRAPH_BG);
            assert!(c.texels()[(20 * size[0]) as usize..(40 * size[0]) as usize].iter().all(|t| t >> 24 == 255));
        }
    }

    #[test]
    fn a_box_is_as_large_as_is_said_and_covers_what_is_under_it() {
        let bar = Row::Bar { pieces: vec![piece("A", 20), piece("B", 13)], whole: 50, mark: 33, over: true };
        let head = Row::Head { rate: "30".into(), beside: vec![("33.3 ms".into(), theme::TEXT)] };
        let times = [33.0, 34.0, 50.0, 90.0].repeat(50);
        let rows = vec![head, Row::Frames { times, usual: 33.3 }, Row::Meter { label: "GPU", value: "97%".into(), part: 0.97, warn: false }, metric("DLSS", "on".into(), theme::CYAN)];
        let of = Stats { rows, graphs: Some([const { Vec::new() }; GRAPHS]), below: vec![bar] };
        let ground = |covers| Ground { covers, ..Look::default().ground() };
        let (at, texels) = paint(&of, 117, &ground(1.0)).unwrap();
        assert_eq!((at, texels.len()), (size(&of, 117), (at[0] * at[1]) as usize));
        // All of it covers but what is outside of the round corners.
        assert_eq!([0, at[0] as usize - 1, texels.len() - 1].map(|i| texels[i]), [0; 3]);
        assert!(texels.iter().filter(|&&t| t >> 24 < 255).count() < 100);
        let part = |t: u32| [t >> 16 & 255, t >> 8 & 255, t & 255];
        let (from, to) = (part(texels[10]), part(texels[at[0] as usize - 11]));
        assert!(from[0] < 40 && from[1] > 150 && from[2] > 220 && to[0] < 80 && to[1] > 175 && to[2] > 235, "{from:?} {to:?}");
        for colour in [theme::CYAN, theme::AMBER, theme::CORAL] {
            assert!(texels.iter().filter(|&&t| part(t) == colour.map(u32::from)).count() > 100, "{colour:?}");
        }
        // Its ground alone lets something through.
        let (_, half) = paint(&of, 117, &ground(0.5)).unwrap();
        assert!(half.iter().filter(|&&t| t >> 24 == 128).count() > texels.len() / 3);
    }
}
