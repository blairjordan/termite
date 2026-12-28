//! Colours shared by the character and the pixel renderer.

pub type Rgb = (u8, u8, u8);

pub const ACCENT: Rgb = (255, 196, 84);
pub const EDGE: Rgb = (112, 122, 142);
/// The border round a group.
pub const FRAME: Rgb = (92, 100, 120);
pub const MUTED: Rgb = (150, 158, 175);

const PALETTE: [Rgb; 6] = [
    (110, 170, 250),
    (120, 200, 140),
    (205, 145, 225),
    (100, 210, 210),
    (235, 150, 120),
    (230, 200, 110),
];

/// The colour of a node's border, from its `kind`.
pub fn kind_color(kind: Option<&str>) -> Rgb {
    let Some(kind) = kind else {
        return (140, 152, 176);
    };
    if let Some(at) = priority_series(kind) {
        return series(at);
    }
    let kind = kind.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| kind.contains(word));
    if has(&["db", "database", "table", "entity", "store", "cache"]) {
        PALETTE[1]
    } else if has(&["queue", "topic", "stream", "event", "bus"]) {
        PALETTE[2]
    } else if has(&["user", "actor", "client", "person", "browser"]) {
        PALETTE[3]
    } else if has(&["external", "third", "vendor"]) {
        PALETTE[4]
    } else if has(&["decision", "gate", "condition"]) {
        PALETTE[5]
    } else if has(&["service", "api", "app", "server", "worker", "step", "process"]) {
        PALETTE[0]
    } else {
        let hash = kind.bytes().fold(7usize, |sum, byte| sum * 31 + byte as usize);
        PALETTE[hash % PALETTE.len()]
    }
}

/// Where a kind such as `high priority` stands in the set of colours.
pub fn priority_series(kind: &str) -> Option<usize> {
    Some(match kind.to_lowercase().strip_suffix(" priority")? {
        "very high" => 4,
        "high" => 5,
        "low" => 0,
        "very low" => 3,
        _ => return None,
    })
}

/// One of a set of colours, such as those of the slices of a pie.
pub fn series(at: usize) -> Rgb {
    PALETTE[at % PALETTE.len()]
}

pub fn hex((r, g, b): Rgb) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// `from` moved `amount` (0 to 1) of the way to `to`.
pub fn mix(from: Rgb, to: Rgb, amount: f32) -> Rgb {
    let lerp = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * amount).round() as u8;
    (lerp(from.0, to.0), lerp(from.1, to.1), lerp(from.2, to.2))
}
