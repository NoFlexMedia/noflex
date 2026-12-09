// SPDX-License-Identifier: AGPL-3.0-only
//
// Artwork for music from open sources keyed by MBIDs: an album's front
// cover from the Cover Art Archive, and an artist's portrait from the
// Wikidata item MusicBrainz links them to, as Wikimedia Commons holds it.

use serde::Deserialize;

/// Where an album's cover listing is: a release group's, or one release's.
#[must_use]
pub fn cover_listing_url(entity: &str, mbid: &str) -> String {
    format!("https://coverartarchive.org/{entity}/{mbid}")
}

/// The URL of a listing's front cover at about 1200 px, else its largest
/// thumbnail, else the original. `None` when the listing has no front.
pub fn front_cover(listing: &[u8]) -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    struct Listing {
        images: Vec<Image>,
    }
    #[derive(Deserialize)]
    struct Image {
        #[serde(default)]
        front: bool,
        image: String,
        #[serde(default)]
        thumbnails: Thumbnails,
    }
    #[derive(Deserialize, Default)]
    struct Thumbnails {
        #[serde(rename = "1200")]
        x1200: Option<String>,
        large: Option<String>,
    }
    let listing: Listing =
        serde_json::from_slice(listing).map_err(|e| format!("cover listing: {e}"))?;
    Ok(listing.images.into_iter().find(|i| i.front).map(|i| {
        let url = i.thumbnails.x1200.or(i.thumbnails.large).unwrap_or(i.image);
        // The archive lists http:// links; its hosts serve the same over TLS.
        url.replacen("http://", "https://", 1)
    }))
}

/// Where MusicBrainz lists an artist's links.
#[must_use]
pub fn artist_links_url(mbid: &str) -> String {
    format!("https://musicbrainz.org/ws/2/artist/{mbid}?inc=url-rels&fmt=json")
}

/// The Wikidata item (`Q…`) an artist's MusicBrainz links name, if any.
pub fn wikidata_item(artist: &[u8]) -> Result<Option<String>, String> {
    #[derive(Deserialize)]
    struct Artist {
        #[serde(default)]
        relations: Vec<Relation>,
    }
    #[derive(Deserialize)]
    struct Relation {
        #[serde(rename = "type")]
        kind: String,
        url: Option<Url>,
    }
    #[derive(Deserialize)]
    struct Url {
        resource: String,
    }
    let artist: Artist = serde_json::from_slice(artist).map_err(|e| format!("artist: {e}"))?;
    Ok(artist
        .relations
        .into_iter()
        .filter(|r| r.kind == "wikidata")
        .filter_map(|r| r.url)
        .find_map(|u| {
            let item = u.resource.rsplit('/').next()?.to_string();
            (item.starts_with('Q') && item[1..].bytes().all(|b| b.is_ascii_digit()))
                .then_some(item)
        }))
}

/// Where Wikidata serves item `q` as JSON.
#[must_use]
pub fn wikidata_url(q: &str) -> String {
    format!("https://www.wikidata.org/wiki/Special:EntityData/{q}.json")
}

/// The Commons file an item's image (P18) names, if it has one.
pub fn commons_file(entity: &[u8], q: &str) -> Result<Option<String>, String> {
    let value: serde_json::Value =
        serde_json::from_slice(entity).map_err(|e| format!("wikidata: {e}"))?;
    Ok(value["entities"][q]["claims"]["P18"]
        .as_array()
        .and_then(|claims| claims.first())
        .and_then(|claim| claim["mainsnak"]["datavalue"]["value"].as_str())
        .map(str::to_string))
}

/// Commons' URL for `file` at `width` pixels across: it redirects to the
/// scaled rendition on its upload host.
#[must_use]
pub fn commons_url(file: &str, width: u32) -> String {
    let name: String = file
        .replace(' ', "_")
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'(' | b')' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("https://commons.wikimedia.org/wiki/Special:FilePath/{name}?width={width}")
}

/// The image type a response's content type or URL says.
#[must_use]
pub fn mime(content_type: Option<&str>, url: &str) -> String {
    if let Some(ct) = content_type.and_then(|c| c.split(';').next()).map(str::trim)
        && ct.starts_with("image/")
    {
        return ct.to_string();
    }
    let lower = url.to_ascii_lowercase();
    if lower.contains(".png") {
        "image/png".into()
    } else if lower.contains(".webp") {
        "image/webp".into()
    } else {
        "image/jpeg".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_front_cover_prefers_a_1200_thumbnail() {
        let listing = br#"{"images":[
            {"front":false,"image":"http://archive.org/back.jpg","thumbnails":{}},
            {"front":true,"image":"http://archive.org/front.jpg",
             "thumbnails":{"1200":"http://archive.org/front-1200.jpg","large":"http://archive.org/front-500.jpg"}}
        ],"release":"x"}"#;
        assert_eq!(
            front_cover(listing).unwrap().as_deref(),
            Some("https://archive.org/front-1200.jpg")
        );
        assert_eq!(front_cover(br#"{"images":[]}"#).unwrap(), None);
    }

    #[test]
    fn an_artist_s_wikidata_item_comes_from_their_links() {
        let artist = br#"{"id":"a","relations":[
            {"type":"official homepage","url":{"resource":"https://band.example"}},
            {"type":"wikidata","url":{"resource":"https://www.wikidata.org/wiki/Q44190"}}
        ]}"#;
        assert_eq!(wikidata_item(artist).unwrap().as_deref(), Some("Q44190"));
        assert_eq!(wikidata_item(br#"{"id":"a"}"#).unwrap(), None);
    }

    #[test]
    fn the_portrait_is_the_item_s_image() {
        let entity = br#"{"entities":{"Q44190":{"claims":{"P18":[
            {"mainsnak":{"datavalue":{"value":"Radiohead in 2016.jpg","type":"string"}}}
        ]}}}}"#;
        let file = commons_file(entity, "Q44190").unwrap().unwrap();
        assert_eq!(
            commons_url(&file, 1000),
            "https://commons.wikimedia.org/wiki/Special:FilePath/Radiohead_in_2016.jpg?width=1000"
        );
        assert_eq!(commons_file(br#"{"entities":{}}"#, "Q1").unwrap(), None);
    }

    #[test]
    fn non_ascii_file_names_are_escaped() {
        assert!(commons_url("Björk.jpg", 800).contains("Bj%C3%B6rk.jpg"));
    }
}
