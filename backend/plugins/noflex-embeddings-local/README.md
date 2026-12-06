# noflex-embeddings-local

The first-party local embedding provider, plugin id `local-embeddings`. It embeds with an ONNX model on this server: [EmbeddingGemma 2](https://huggingface.co/google/embeddinggemma-2), truncated to 512 dimensions, unless an administrator picks another. The guest holds the model's prompts and tokenizer; the graph runs natively in the host through the `host-inference` import, as WASM can't reach the vector instructions or accelerators it needs.

## Provisioning the built-in model

A release bundle includes it. Without one, the server downloads it into `pinned/` in the models directory (`plugin.models_dir`) the first time the plugin reads it, checking each file against the hashes pinned in `packaging/model.toml`; until it's there every `embed` call fails with an `unavailable` plugin error and search stays lexical. For a server that can't download it:

```sh
cargo xtask model-fetch <assets_dir>
```

Set `[plugin] assets_dir` to the same directory; dropping the files in takes effect on the next call. The model unloads after 15 idle minutes and reloads in about a second.

## Your own model

Administration → Indexing → Search index can switch to another ONNX embedding model, and choose where it runs (CPU, GPU, NPU or automatic, over `search.device`):

- **From Hugging Face**: name a public repository, such as `BAAI/bge-small-en-v1.5`, and pick one of its `.onnx` graphs. The server downloads it with the repository's `tokenizer.json` and the weight files the graph names into `plugin.models_dir` (`models/` under `data_dir`), one folder per repository and commit.
- **By hand**: copy a folder holding an `.onnx` graph and a Hugging Face `tokenizer.json` into the models directory.

Then set its pooling (`auto` uses the graph's own `sentence_embedding` output, else the mean of its tokens; `cls` takes the first token, as BGE models want), the query and document templates it was trained with, and optionally how many leading dimensions to keep. Saving tests the model on a search and two titles and refuses one that ranks them wrongly, then reindexes the library. The host hands the model to this plugin as `[embedding_model]` in its config; see [Custom embedding models](../../../docs/PLUGINS.md#custom-embedding-models).

## Build

```sh
cargo xtask plugin-build noflex-embeddings-local
```

## Why this export for the built-in model

Use [`arankays/embeddinggemma-2-text-int8-cw-onnx`](https://huggingface.co/arankays/embeddinggemma-2-text-int8-cw-onnx), a community export. The stock onnx-community export gives wrong vectors under OpenVINO without any error; this one rewrites the offending `RotaryEmbedding` nodes and stays correct on every runtime. ONNX Runtime is the runtime because it keeps one graph and one Rust API across CUDA, OpenVINO, QNN and CoreML: llama.cpp uses about half the memory but has no NPU path and needs a C++ build, and OpenVINO reaches only Intel accelerators.

Measured on BEIR SciFact (documents around 230 tokens) on an AVX2 CPU, at 4 and 16 threads:

| Runtime and weights               | Size    | Docs/s at 4 / 16 | Query at 4 / 16 | Cosine to fp32, min |
| --------------------------------- | ------- | ---------------- | --------------- | ------------------- |
| ONNX Runtime, this export         | 274 MB  | 5.5 / 13.5       | 29 / 23 ms      | 0.9993              |
| OpenVINO, this export             | 274 MB  | 5.2 / 12.8       | 27 / 19 ms      | 0.9993              |
| llama.cpp, GGUF Q8                | 310 MB  | 3.9 / 10.1       | 29 / 15 ms      | 0.9991              |
| ONNX Runtime, onnx-community fp32 | 1084 MB | 5.6 / 14.0       | 30 / 22 ms      | reference           |
| ONNX Runtime, onnx-community `q4` | 174 MB  | 5.5 / —          | 30 / — ms       | 0.949               |
| OpenVINO, onnx-community fp32     | 1084 MB | 5.9 / —          | 33 / — ms       | 0.686               |

- nDCG@10 is 0.841 at 768 dimensions, the same as fp32, 0.842 at the 512 stored here, and 0.828 at 256.
- The host sets ONNX Runtime's `session.disable_quant_qdq`. Unset, this export takes 227 ms per query rather than 29.
- `packaging/bench/embeddings.py` repeats the ONNX Runtime measurements; run it before changing `packaging/model.toml`.
