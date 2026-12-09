# noflex-clap-text

The query side of searching music by how it sounds, and the words its moods and styles are tagged with. [CLAP](https://huggingface.co/laion/larger_clap_music_and_speech) (LAION's larger model trained on music, speech and AudioSet; Apache-2.0) places sound and text in one space: music's sonic analysis runs its audio tower in the host over every track, and this plugin embeds a search's words, and the server's mood and style prompts, with its text tower, so the nearest tracks are the answer.

The guest holds the RoBERTa tokenizer and the model's conventions (captions of at most 77 tokens, each text run alone, since the text tower reads no attention mask); the graph runs natively through `host-inference`, as the `music.search` workload. `[embedding] purpose = "music"` keeps it apart from the works index's and Photos' embedders, and its `namespace` is the audio tower's pinned dir, so a query is only ever compared with tracks embedded by the same model.

## Model files

The server downloads them with the audio tower, checking the hashes in `packaging/music-models.toml`, the first time a music library exists; a call before then answers `unavailable` and starts the download. `cargo xtask model-fetch <dir>` fetches them for a server that can't, with `[plugin] assets_dir` pointed at the same directory. Without them music has no sonic search, similarity or mood and style tags.
