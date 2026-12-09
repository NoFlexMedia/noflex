// SPDX-License-Identifier: AGPL-3.0-only
//
// The chat request a description becomes, and the plan read back from the
// model's answer. Models wander from instructions, so the answer is read
// leniently: unknown keys are ignored, names outside the offered lists are
// dropped, and a missing sound falls back to the description itself.

use serde::Deserialize;

/// The operator's settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The API's base URL, without a trailing slash.
    pub endpoint: String,
    pub model: String,
}

/// Read the plugin's settings.
///
/// # Errors
/// A setting missing or empty, or TOML that doesn't parse.
pub fn parse_config(raw: &str) -> Result<Config, String> {
    #[derive(Deserialize)]
    struct Stanza {
        endpoint: Option<String>,
        model: Option<String>,
    }
    let parsed: Stanza = toml::from_str(raw).map_err(|e| format!("invalid TOML: {e}"))?;
    let set = |value: Option<String>, name: &str| {
        value
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("missing or empty `{name}`"))
    };
    Ok(Config {
        endpoint: set(parsed.endpoint, "endpoint")?
            .trim_end_matches('/')
            .to_string(),
        model: set(parsed.model, "model")?,
    })
}

/// What a request offers the model to choose among.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Vocabulary {
    pub genres: Vec<String>,
    pub moods: Vec<String>,
    pub styles: Vec<String>,
}

/// The plan, as the model gave it and cleaned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub sound: String,
    pub year_from: Option<i32>,
    pub year_to: Option<i32>,
    pub genres: Vec<String>,
    pub moods: Vec<String>,
    pub styles: Vec<String>,
    pub artists: Vec<String>,
    pub exclude_artists: Vec<String>,
    pub title: String,
}

const INSTRUCTIONS: &str = "You turn a listener's request for music into a JSON plan for a \
music player that finds songs by how they sound. Answer with one JSON object and nothing else, \
with these keys:\n\
- \"sound\": a short description of how the music should sound, in plain words about \
instruments, tempo, energy and mood (for example \"warm acoustic guitar and soft vocals, slow \
and intimate\"), never naming artists or songs.\n\
- \"yearFrom\" and \"yearTo\": the earliest and latest release years the request asks for, or \
null.\n\
- \"genres\", \"moods\", \"styles\": names copied exactly from the lists below that the request \
asks for, or empty lists. Never invent names.\n\
- \"artists\": artists the listener wants music like, as they named them.\n\
- \"excludeArtists\": artists the listener wants left out.\n\
- \"title\": a title of at most five words for the playlist, in the listener's language.";

/// The chat completion request body for `prompt`.
#[must_use]
pub fn request_body(config: &Config, prompt: &str, vocabulary: &Vocabulary) -> String {
    let list = |name: &str, items: &[String]| {
        if items.is_empty() {
            format!("{name}: (none)")
        } else {
            format!("{name}: {}", items.join(", "))
        }
    };
    let context = [
        list("Genres", &vocabulary.genres),
        list("Moods", &vocabulary.moods),
        list("Styles", &vocabulary.styles),
    ]
    .join("\n");
    serde_json::json!({
        "model": config.model,
        "temperature": 0.2,
        "response_format": { "type": "json_object" },
        "messages": [
            { "role": "system", "content": format!("{INSTRUCTIONS}\n\n{context}") },
            { "role": "user", "content": prompt },
        ],
    })
    .to_string()
}

/// The plan in a chat completion response.
///
/// # Errors
/// The response isn't a chat completion, or its message holds no JSON
/// object.
pub fn parse_response(body: &[u8], prompt: &str, vocabulary: &Vocabulary) -> Result<Plan, String> {
    #[derive(Deserialize)]
    struct Completion {
        choices: Vec<Choice>,
    }
    #[derive(Deserialize)]
    struct Choice {
        message: Message,
    }
    #[derive(Deserialize)]
    struct Message {
        content: Option<String>,
    }
    #[derive(Deserialize, Default)]
    #[serde(default, rename_all = "camelCase")]
    struct Answer {
        sound: Option<String>,
        year_from: Option<i32>,
        year_to: Option<i32>,
        genres: Vec<String>,
        moods: Vec<String>,
        styles: Vec<String>,
        artists: Vec<String>,
        exclude_artists: Vec<String>,
        title: Option<String>,
    }

    let completion: Completion =
        serde_json::from_slice(body).map_err(|e| format!("not a chat completion: {e}"))?;
    let content = completion
        .choices
        .into_iter()
        .next()
        .and_then(|c| c.message.content)
        .ok_or("the answer was empty")?;
    // Some models wrap JSON in a code fence despite being asked not to.
    let json = content
        .find('{')
        .zip(content.rfind('}'))
        .map(|(start, end)| &content[start..=end])
        .ok_or("the answer held no JSON object")?;
    let answer: Answer =
        serde_json::from_str(json).map_err(|e| format!("the answer's JSON doesn't parse: {e}"))?;

    // Only names the library has count; matched without regard to case, and
    // given back as the library spells them.
    let known = |names: Vec<String>, offered: &[String]| -> Vec<String> {
        names
            .iter()
            .filter_map(|name| {
                offered
                    .iter()
                    .find(|o| o.eq_ignore_ascii_case(name.trim()))
                    .cloned()
            })
            .collect()
    };
    let cleaned = |names: Vec<String>| -> Vec<String> {
        names
            .into_iter()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .take(10)
            .collect()
    };
    let year = |y: Option<i32>| y.filter(|y| (1000..=2999).contains(y));
    let (mut year_from, mut year_to) = (year(answer.year_from), year(answer.year_to));
    if let (Some(from), Some(to)) = (year_from, year_to)
        && from > to
    {
        (year_from, year_to) = (Some(to), Some(from));
    }
    Ok(Plan {
        sound: answer
            .sound
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| prompt.to_string()),
        year_from,
        year_to,
        genres: known(answer.genres, &vocabulary.genres),
        moods: known(answer.moods, &vocabulary.moods),
        styles: known(answer.styles, &vocabulary.styles),
        artists: cleaned(answer.artists),
        exclude_artists: cleaned(answer.exclude_artists),
        title: answer
            .title
            .map(|t| t.trim().chars().take(60).collect())
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vocabulary() -> Vocabulary {
        Vocabulary {
            genres: vec!["Jazz".into(), "Trip Hop".into()],
            moods: vec!["Melancholic".into()],
            styles: vec![],
        }
    }

    fn completion(content: &str) -> Vec<u8> {
        serde_json::json!({ "choices": [{ "message": { "role": "assistant", "content": content } }] })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn settings_need_an_endpoint_and_a_model() {
        let config = parse_config("endpoint = \"http://ollama:11434/v1/\"\nmodel = \"llama3.1\"")
            .unwrap();
        assert_eq!(config.endpoint, "http://ollama:11434/v1");
        assert!(parse_config("model = \"x\"").is_err());
    }

    #[test]
    fn the_request_offers_the_library_s_names() {
        let config = parse_config("endpoint = \"http://x\"\nmodel = \"m\"").unwrap();
        let body: serde_json::Value =
            serde_json::from_str(&request_body(&config, "rainy jazz", &vocabulary())).unwrap();
        let system = body["messages"][0]["content"].as_str().unwrap();
        assert!(system.contains("Genres: Jazz, Trip Hop"));
        assert!(system.contains("Styles: (none)"));
        assert_eq!(body["messages"][1]["content"], "rainy jazz");
        assert_eq!(body["response_format"]["type"], "json_object");
    }

    #[test]
    fn an_answer_keeps_only_known_names_and_sane_years() {
        let answer = completion(
            "```json\n{\"sound\": \"slow brushed drums\", \"yearFrom\": 1999, \"yearTo\": 1990, \
             \"genres\": [\"jazz\", \"Polka\"], \"moods\": [\"Melancholic\"], \
             \"artists\": [\" Portishead \", \"\"], \"excludeArtists\": [\"Kenny G\"], \
             \"title\": \"Rainy nineties\"}\n```",
        );
        let plan = parse_response(&answer, "rainy 90s jazz", &vocabulary()).unwrap();
        assert_eq!(plan.sound, "slow brushed drums");
        assert_eq!((plan.year_from, plan.year_to), (Some(1990), Some(1999)));
        assert_eq!(plan.genres, ["Jazz"]);
        assert_eq!(plan.moods, ["Melancholic"]);
        assert_eq!(plan.artists, ["Portishead"]);
        assert_eq!(plan.exclude_artists, ["Kenny G"]);
        assert_eq!(plan.title, "Rainy nineties");
    }

    #[test]
    fn a_thin_answer_falls_back_to_the_description() {
        let plan = parse_response(&completion("{}"), "upbeat", &vocabulary()).unwrap();
        assert_eq!(plan.sound, "upbeat");
        assert!(parse_response(&completion("no json here"), "x", &vocabulary()).is_err());
        assert!(parse_response(b"{}", "x", &vocabulary()).is_err());
    }
}
