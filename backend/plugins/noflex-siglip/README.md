# noflex-siglip

The query side of searching Photos by meaning. [SigLIP 2](https://huggingface.co/google/siglip2-base-patch16-224) (base, patch 16, 224 px; Apache-2.0) places pictures and text in one space: Photos' analysis worker runs its image tower over every photo in the host, and this plugin embeds a search's words with its text tower, so the nearest pictures are the answer. The model is multilingual.

The guest holds the tokenizer and the model's conventions (text lowercased, padded to its 64 tokens, since the text tower reads no attention mask); the graph runs natively through `host-inference`. `[embedding] purpose = "photos"` keeps it apart from the works index's embedder, and its `namespace` is the image tower's pinned dir, so a query is only ever compared with pictures embedded by the same model.

## Model files

`cargo xtask model-fetch <dir>` fetches them with every other pinned model, checking the hashes in `packaging/photo-models.toml`; point `[plugin] assets_dir` at the same directory. Without them a photo search ranks by text, places, people and dates alone.

The text tower is the int8 export from `onnx-community/siglip2-base-patch16-224-ONNX`: on a set of test photos it ranks exactly as the fp32 one does, at 283 MB instead of 1.1 GB. The image tower stays fp32, as its int8 export loses the ranking.
