// SPDX-License-Identifier: AGPL-3.0-only
//
// Every operation the web, TV, and Flutter clients send must fit the
// schema's depth and complexity limits. Clients validate their documents
// against the SDL at codegen, but the limits only bite at request time,
// so a screen that asks for a bit more silently starts failing.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use noflex_core::WorkId;
use noflex_graphql::{SchemaContext, build_schema};

struct Operation {
    origin: String,
    text: String,
}

#[derive(Default)]
struct Client {
    operations: Vec<Operation>,
    fragments: BTreeMap<String, String>,
}

impl Client {
    fn add_source(&mut self, origin: &Path, source: &str) {
        for definition in definitions(source) {
            if let Some(rest) = definition.strip_prefix("fragment") {
                let name = rest.split_whitespace().next().unwrap_or_default();
                self.fragments.insert(name.to_string(), definition);
            } else {
                let name = definition
                    .split(|c: char| c == '(' || c == '{' || c.is_whitespace())
                    .filter(|word| !word.is_empty())
                    .nth(1)
                    .unwrap_or("anonymous");
                self.operations.push(Operation {
                    origin: format!("{} ({name})", origin.display()),
                    text: definition,
                });
            }
        }
    }

    /// The operation alone with the fragments it reaches: complexity is
    /// summed over every operation in a document, so each goes on its own.
    fn document(&self, operation: &Operation) -> String {
        let mut used = BTreeSet::new();
        let mut pending = spreads(&operation.text);
        while let Some(name) = pending.pop() {
            if let Some(fragment) = self.fragments.get(&name)
                && used.insert(name)
            {
                pending.extend(spreads(fragment));
            }
        }
        let mut document = operation.text.clone();
        for name in used {
            document.push('\n');
            document.push_str(&self.fragments[&name]);
        }
        document
    }
}

/// Top-level definitions in a GraphQL document, split on balanced braces.
fn definitions(source: &str) -> Vec<String> {
    let mut definitions = Vec::new();
    let mut chars = source.char_indices().peekable();
    let mut start = None;
    let mut depth = 0usize;
    while let Some((at, c)) = chars.next() {
        match c {
            '#' => {
                while chars.next_if(|&(_, c)| c != '\n').is_some() {}
                continue;
            }
            '"' => {
                let block = source[at..].starts_with("\"\"\"");
                if block {
                    chars.next();
                    chars.next();
                }
                let mut escaped = false;
                while let Some((at, c)) = chars.next() {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' && (!block || source[at..].starts_with("\"\"\"")) {
                        if block {
                            chars.next();
                            chars.next();
                        }
                        break;
                    }
                }
            }
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0
                    && let Some(begin) = start.take()
                {
                    definitions.push(source[begin..=at].to_string());
                }
                continue;
            }
            _ => {}
        }
        if start.is_none() && !c.is_whitespace() && c != ',' {
            start = Some(at);
        }
    }
    definitions
}

/// Names of the named fragments `text` spreads.
fn spreads(text: &str) -> Vec<String> {
    text.match_indices("...")
        .filter_map(|(at, _)| {
            let name: String = text[at + 3..]
                .trim_start()
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_')
                .collect();
            (!name.is_empty() && name != "on").then_some(name)
        })
        .collect()
}

/// Template literals passed to Houdini's `graphql(...)` in a source file.
fn inline_documents(source: &str) -> Vec<&str> {
    source
        .match_indices("graphql(`")
        .filter_map(|(at, tag)| {
            let body = &source[at + tag.len()..];
            body.find('`').map(|end| &body[..end])
        })
        .collect()
}

fn files(dir: &Path, keep: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            files(&path, keep, out);
        } else if keep(&path) {
            out.push(path);
        }
    }
    out.sort();
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| extensions.contains(&e))
}

/// A Houdini client: `.gql` files plus `graphql(...)` in components.
fn houdini_client(repo: &Path, project: &str) -> Client {
    let mut client = Client::default();
    let mut paths = Vec::new();
    files(
        &repo.join(project).join("src"),
        &|p| has_extension(p, &["gql", "graphql", "svelte", "ts", "js"]),
        &mut paths,
    );
    for path in paths {
        let source = std::fs::read_to_string(&path).expect("read client source");
        let origin = path.strip_prefix(repo).unwrap();
        if has_extension(&path, &["gql", "graphql"]) {
            client.add_source(origin, &source);
        } else {
            for document in inline_documents(&source) {
                client.add_source(origin, document);
            }
        }
    }
    client
}

fn flutter_client(repo: &Path) -> Client {
    let mut client = Client::default();
    let mut paths = Vec::new();
    files(
        &repo.join("flutter/lib/graphql/queries"),
        &|p| has_extension(p, &["graphql"]),
        &mut paths,
    );
    for path in paths {
        let source = std::fs::read_to_string(&path).expect("read client source");
        client.add_source(path.strip_prefix(repo).unwrap(), &source);
    }
    client
}

#[tokio::test]
async fn client_operations_fit_request_limits() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let schema = build_schema(SchemaContext::default());
    let clients = [
        houdini_client(&repo, "web"),
        houdini_client(&repo, "sveltetv"),
        flutter_client(&repo),
    ];
    let mut checked = 0;
    let mut failures = Vec::new();
    for client in &clients {
        assert!(!client.operations.is_empty(), "found no client operations");
        for operation in &client.operations {
            let document = client.document(operation);
            if let Err(e) = async_graphql::parser::parse_query(&document) {
                failures.push(format!("{}: does not parse: {e}", operation.origin));
                continue;
            }
            // Unset variables leave paging arguments at their defaults, and
            // the limits are checked before any other validation error.
            // `worksById` costs per id, so it gets the most it accepts.
            let ids = vec![serde_json::json!(WorkId::new().to_string()); 60];
            let request = async_graphql::Request::new(document).variables(
                async_graphql::Variables::from_json(serde_json::json!({ "ids": ids })),
            );
            let response = schema.execute(request).await;
            checked += 1;
            failures.extend(
                response
                    .errors
                    .iter()
                    .filter(|e| e.message.contains("too complex") || e.message.contains("too deep"))
                    .map(|e| format!("{}: {}", operation.origin, e.message)),
            );
        }
    }
    assert!(checked > 300, "only {checked} client operations found");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
