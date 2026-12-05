// SPDX-License-Identifier: AGPL-3.0-only
//
// Which of OpenFreeMap's paths the map serves, for how long, and its JSON
// with OpenFreeMap's origin swapped for the `noflex-map:` scheme clients
// fetch through the server. Pure, so it's tested off-target.

/// Where every resource comes from.
pub const ORIGIN: &str = "https://tiles.openfreemap.org/";
/// What clients see in its place: a scheme the web map resolves to the
/// server's map route.
pub const SCHEME: &str = "noflex-map://";
/// The style clients load first.
pub const STYLE: &str = "styles/liberty";
pub const ATTRIBUTION: &str = "OpenFreeMap © OpenMapTiles Data from OpenStreetMap";
pub const USER_AGENT: &str = "NoFlex-Photos-Map/0.0.1 (+https://github.com/godtamit/noflex)";

const DAY: u32 = 24 * 60 * 60;

/// What a served path is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A style or the tile set's description: JSON naming other paths.
    Json,
    /// A versioned vector tile, which never changes.
    VectorTile,
    /// A shaded-relief raster tile.
    RasterTile,
    Font,
    Sprite,
}

impl Kind {
    pub fn content_type(self, path: &str) -> &'static str {
        match self {
            Kind::Json => "application/json",
            Kind::VectorTile | Kind::Font => "application/x-protobuf",
            Kind::RasterTile => "image/png",
            Kind::Sprite if path.ends_with(".png") => "image/png",
            Kind::Sprite => "application/json",
        }
    }

    pub fn max_age(self) -> u32 {
        match self {
            // The tile set's version changes as OpenFreeMap rebuilds it.
            Kind::Json => DAY,
            _ => 30 * DAY,
        }
    }
}

fn number(text: &str, max: u32) -> bool {
    !text.is_empty() && text.len() <= 7 && text.bytes().all(|b| b.is_ascii_digit())
        && text.parse::<u32>().is_ok_and(|n| n <= max)
}

fn tile(parts: &[&str], extension: &str) -> bool {
    let [z, x, y] = parts else { return false };
    let Some(y) = y.strip_suffix(extension) else {
        return false;
    };
    number(z, 22) && number(x, 1 << 22) && number(y, 1 << 22)
}

/// What `path` is, or `None` for anything the map doesn't serve, which
/// keeps the plugin from being a proxy to the rest of the host.
pub fn classify(path: &str) -> Option<Kind> {
    if path.contains("..") || path.contains("//") || path.starts_with('/') {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["styles", name] if matches!(*name, "liberty" | "positron" | "bright") => Some(Kind::Json),
        ["planet"] => Some(Kind::Json),
        ["planet", version, rest @ ..]
            if version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && tile(rest, ".pbf") =>
        {
            Some(Kind::VectorTile)
        }
        ["natural_earth", "ne2sr", rest @ ..] if tile(rest, ".png") => Some(Kind::RasterTile),
        ["fonts", stack, range]
            if !stack.is_empty()
                && stack.len() <= 200
                && stack
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b" %,._-".contains(&b))
                && range.strip_suffix(".pbf").is_some_and(|r| {
                    r.split_once('-')
                        .is_some_and(|(a, b)| number(a, 65_535) && number(b, 65_535))
                }) =>
        {
            Some(Kind::Font)
        }
        ["sprites", "ofm_f384", file]
            if matches!(*file, "ofm.json" | "ofm.png" | "ofm@2x.json" | "ofm@2x.png") =>
        {
            Some(Kind::Sprite)
        }
        _ => None,
    }
}

/// `body` with OpenFreeMap's origin pointed at the server, for JSON.
pub fn rewrite(body: &[u8]) -> Vec<u8> {
    String::from_utf8_lossy(body)
        .replace(ORIGIN, SCHEME)
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serves_only_the_maps_own_paths() {
        assert_eq!(classify("styles/liberty"), Some(Kind::Json));
        assert_eq!(classify("planet"), Some(Kind::Json));
        assert_eq!(
            classify("planet/20261122_124456_pt/14/8185/5448.pbf"),
            Some(Kind::VectorTile)
        );
        assert_eq!(classify("natural_earth/ne2sr/3/4/2.png"), Some(Kind::RasterTile));
        assert_eq!(
            classify("fonts/Noto%20Sans%20Regular/0-255.pbf"),
            Some(Kind::Font)
        );
        assert_eq!(classify("sprites/ofm_f384/ofm@2x.png"), Some(Kind::Sprite));
        for refused in [
            "",
            "styles/../../etc/passwd",
            "/planet",
            "planet//1/2/3.pbf",
            "planet/v/99/1/2.pbf",
            "planet/v/1/2/3.png",
            "fonts/a/b.pbf",
            "sprites/other/ofm.png",
            "anything/else",
        ] {
            assert_eq!(classify(refused), None, "{refused}");
        }
    }

    #[test]
    fn json_points_at_the_server() {
        let body = br#"{"tiles":["https://tiles.openfreemap.org/planet/v/{z}/{x}/{y}.pbf"]}"#;
        assert_eq!(
            String::from_utf8(rewrite(body)).unwrap(),
            r#"{"tiles":["noflex-map://planet/v/{z}/{x}/{y}.pbf"]}"#
        );
        assert_eq!(Kind::Sprite.content_type("ofm.png"), "image/png");
        assert_eq!(Kind::Json.max_age(), 86_400);
    }
}
